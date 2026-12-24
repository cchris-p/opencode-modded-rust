use anyhow::Result;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePool, SqlitePoolOptions,
    SqliteSynchronous,
};
use sqlx::{Sqlite, Transaction};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;
use tracing::info;

/// How long a writer waits for the database lock before giving up.
///
/// Several local servers can share one `opencode.db`; a generous timeout lets
/// a short-lived writer (for example another server syncing sessions) release
/// the lock instead of surfacing `SQLITE_BUSY` (`database is locked`).
const CONCURRENT_WRITER_BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// How many times a transient SQLite lock/snapshot conflict is retried before
/// the error is surfaced.
pub(crate) const WRITE_RETRY_ATTEMPTS: usize = 5;

/// Base backoff between write retries, multiplied by the attempt number.
pub(crate) const WRITE_RETRY_BASE_DELAY: Duration = Duration::from_millis(10);

/// True for transient SQLite contention that should be retried:
/// `SQLITE_BUSY` (5) and `SQLITE_BUSY_SNAPSHOT` (517).
pub(crate) fn is_retryable_busy_error(err: &sqlx::Error) -> bool {
    matches!(
        err,
        sqlx::Error::Database(db)
            if matches!(db.code().as_deref(), Some("5") | Some("517"))
    )
}

#[derive(Debug, Error)]
pub enum DatabaseError {
    #[error("Database connection error: {0}")]
    ConnectionError(String),

    #[error("Migration error: {0}")]
    MigrationError(String),

    #[error("Query error: {0}")]
    QueryError(String),

    #[error("Transaction error: {0}")]
    TransactionError(String),
}

pub struct Database {
    pool: SqlitePool,
}

pub type SqliteTransaction<'a> = Transaction<'a, Sqlite>;

/// True when a SQLite failure means the on-disk store is unusable rather than
/// transient contention or a permission problem. Matches the SQLite result
/// codes for corruption (`11`), not-a-database (`26`), and encrypted files.
fn is_corrupt_database_error(err: &DatabaseError) -> bool {
    let message = err.to_string().to_ascii_lowercase();
    message.contains("malformed")
        || message.contains("not a database")
        || message.contains("file is encrypted")
        || message.contains("(code: 11)")
        || message.contains("(code: 26)")
}

/// Move a malformed database and its WAL/SHM sidecars aside so a fresh store
/// can be created in place. The original bytes are preserved under a
/// timestamped `.corrupt-*` name for later recovery or migration.
fn quarantine_database_files(db_path: &Path) -> Result<PathBuf, DatabaseError> {
    let timestamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut destination_os = db_path.as_os_str().to_os_string();
    destination_os.push(format!(".corrupt-{}", timestamp));
    let mut destination = PathBuf::from(destination_os);
    let mut counter = 1u32;
    while destination.exists() {
        let mut candidate_os = db_path.as_os_str().to_os_string();
        candidate_os.push(format!(".corrupt-{}-{}", timestamp, counter));
        destination = PathBuf::from(candidate_os);
        counter += 1;
    }

    std::fs::rename(db_path, &destination).map_err(|e| {
        DatabaseError::ConnectionError(format!(
            "failed to quarantine malformed database {}: {}",
            db_path.display(),
            e
        ))
    })?;

    for suffix in ["-wal", "-shm"] {
        let mut sidecar_os = db_path.as_os_str().to_os_string();
        sidecar_os.push(suffix);
        let sidecar = PathBuf::from(sidecar_os);
        if !sidecar.exists() {
            continue;
        }
        let mut moved_os = destination.as_os_str().to_os_string();
        moved_os.push(suffix);
        let _ = std::fs::rename(&sidecar, PathBuf::from(moved_os));
    }

    Ok(destination)
}

impl Database {
    pub async fn new() -> Result<Self, DatabaseError> {
        let db_path = Self::get_database_path()?;

        Self::open(db_path).await
    }

    /// Open a database at an explicit path.
    ///
    /// Shared by [`Database::new`] and tests that need to exercise multiple
    /// connections against the same file.
    ///
    /// BUG-130: a malformed or unreadable local store must never brick the
    /// product. The bad file (and any `-wal`/`-shm` sidecars) is quarantined
    /// aside under a timestamped `.corrupt-*` name and a fresh empty store is
    /// created in its place. The quarantined file is preserved for off-product
    /// recovery/migration instead of being silently dropped.
    pub async fn open(db_path: impl Into<PathBuf>) -> Result<Self, DatabaseError> {
        let db_path = db_path.into();

        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| DatabaseError::ConnectionError(e.to_string()))?;
        }

        info!("Connecting to database at {}", db_path.display());

        match Self::connect_and_migrate(&db_path).await {
            Ok(db) => Ok(db),
            Err(err) if is_corrupt_database_error(&err) && db_path.exists() => {
                let quarantined = quarantine_database_files(&db_path)?;
                eprintln!(
                    "Local database {} was unusable ({}); moved it to {} and starting with a fresh database",
                    db_path.display(),
                    err,
                    quarantined.display()
                );
                Self::connect_and_migrate(&db_path).await
            }
            Err(err) => Err(err),
        }
    }

    async fn connect_and_migrate(db_path: &Path) -> Result<Self, DatabaseError> {
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(Self::connect_options(db_path))
            .await
            .map_err(|e| DatabaseError::ConnectionError(e.to_string()))?;

        let db = Self { pool };
        db.run_migrations().await?;

        Ok(db)
    }

    /// Baseline SQLite connection options for the shared `opencode.db`.
    ///
    /// WAL mode lets readers proceed while one writer holds the write lock,
    /// and the busy timeout makes a second writer wait for the lock to clear
    /// instead of failing immediately with `SQLITE_BUSY` (`database is
    /// locked`). A deferred read-then-write transaction can still fail with
    /// `SQLITE_BUSY_SNAPSHOT` (517), which the timeout cannot fix; write paths
    /// therefore use `BEGIN IMMEDIATE` and retry transient busy errors
    /// (BUG-110).
    fn connect_options(db_path: &Path) -> SqliteConnectOptions {
        SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(CONCURRENT_WRITER_BUSY_TIMEOUT)
            // BUG-092: keep the WAL bounded. SQLite's default autocheckpoint
            // threshold is fine, but its default journal_size_limit is
            // unlimited, so a WAL that grew while a reader held a snapshot
            // stays at its high-water mark forever (a 279 GB `-wal` was found
            // on matrillobase1). Truncating back to 64 MiB after a checkpoint
            // keeps recovery and disk use bounded.
            .pragma("wal_autocheckpoint", "1000")
            .pragma("journal_size_limit", "67108864")
    }

    pub async fn in_memory() -> Result<Self, DatabaseError> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .map_err(|e| DatabaseError::ConnectionError(e.to_string()))?;

        let db = Self { pool };
        db.run_migrations().await?;

        Ok(db)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn begin(&self) -> Result<SqliteTransaction<'_>, DatabaseError> {
        self.pool
            .begin()
            .await
            .map_err(|e| DatabaseError::TransactionError(e.to_string()))
    }

    pub async fn transaction<F, T, Fut>(&self, f: F) -> Result<T, DatabaseError>
    where
        F: FnOnce(&mut SqliteTransaction<'_>) -> Fut,
        Fut: Future<Output = Result<T, DatabaseError>>,
    {
        let mut tx = self.begin().await?;
        let result = f(&mut tx).await?;
        tx.commit()
            .await
            .map_err(|e| DatabaseError::TransactionError(e.to_string()))?;
        Ok(result)
    }

    pub async fn get_connection(&self) -> Result<SqliteConnection, DatabaseError> {
        self.pool
            .acquire()
            .await
            .map(|conn| conn.detach())
            .map_err(|e| DatabaseError::ConnectionError(e.to_string()))
    }

    async fn run_migrations(&self) -> Result<(), DatabaseError> {
        info!("Running database migrations");

        for migration in crate::schema::ALL_MIGRATIONS {
            sqlx::query(migration)
                .execute(&self.pool)
                .await
                .map_err(|e| DatabaseError::MigrationError(e.to_string()))?;
        }

        self.ensure_sessions_workspace_identity_column().await?;

        Ok(())
    }

    async fn ensure_sessions_workspace_identity_column(&self) -> Result<(), DatabaseError> {
        let rows = sqlx::query_as::<_, (String,)>("SELECT name FROM pragma_table_info('sessions')")
            .fetch_all(&self.pool)
            .await
            .map_err(|e| DatabaseError::MigrationError(e.to_string()))?;

        if !rows.iter().any(|(name,)| name == "workspace_identity") {
            sqlx::query("ALTER TABLE sessions ADD COLUMN workspace_identity TEXT")
                .execute(&self.pool)
                .await
                .map_err(|e| DatabaseError::MigrationError(e.to_string()))?;
        }

        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_sessions_workspace_identity ON sessions(workspace_identity)",
        )
            .execute(&self.pool)
            .await
            .map_err(|e| DatabaseError::MigrationError(e.to_string()))?;

        Ok(())
    }

    /// Resolve the path of the shared `opencode.db`.
    ///
    /// `OPENCODE_DATA_DIR`, when set to a non-empty value, names the directory
    /// that holds the database file. Honoring it keeps ORT's session store
    /// separate from vanilla `opencode`'s on hosts that run both harnesses.
    /// When the variable is unset (or blank) the historical default,
    /// `dirs::data_local_dir()/opencode/opencode.db`, is preserved.
    pub fn get_database_path() -> Result<PathBuf, DatabaseError> {
        if let Ok(value) = std::env::var("OPENCODE_DATA_DIR") {
            let value = value.trim();
            if !value.is_empty() {
                return Ok(PathBuf::from(value).join("opencode.db"));
            }
        }

        let data_dir = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("opencode");

        Ok(data_dir.join("opencode.db"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path(label: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "opencode-bug052-{}-{}-{:?}.db",
            label,
            std::process::id(),
            std::thread::current().id()
        ));
        remove_db_files(&path);
        path
    }

    fn remove_db_files(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let candidate = PathBuf::from(format!("{}{}", path.display(), suffix));
            let _ = std::fs::remove_file(candidate);
        }
    }

    #[tokio::test]
    async fn shared_database_uses_wal_and_busy_timeout() {
        let path = temp_db_path("pragmas");
        let db = Database::open(&path).await.expect("open database");

        let (journal_mode,): (String,) = sqlx::query_as("PRAGMA journal_mode")
            .fetch_one(db.pool())
            .await
            .expect("read journal_mode");
        assert_eq!(journal_mode.to_lowercase(), "wal");

        let (busy_timeout,): (i64,) = sqlx::query_as("PRAGMA busy_timeout")
            .fetch_one(db.pool())
            .await
            .expect("read busy_timeout");
        assert_eq!(
            busy_timeout,
            CONCURRENT_WRITER_BUSY_TIMEOUT.as_millis() as i64
        );

        let (journal_size_limit,): (i64,) = sqlx::query_as("PRAGMA journal_size_limit")
            .fetch_one(db.pool())
            .await
            .expect("read journal_size_limit");
        assert_eq!(journal_size_limit, 64 * 1024 * 1024);

        let (wal_autocheckpoint,): (i64,) = sqlx::query_as("PRAGMA wal_autocheckpoint")
            .fetch_one(db.pool())
            .await
            .expect("read wal_autocheckpoint");
        assert_eq!(wal_autocheckpoint, 1000);

        drop(db);
        remove_db_files(&path);
    }

    /// Two servers sharing one file must not lose a write to `SQLITE_BUSY`.
    ///
    /// One connection holds a write transaction while a second connection
    /// attempts an insert. With WAL mode plus a busy timeout the second writer
    /// waits for the lock and succeeds instead of returning `database is
    /// locked`.
    #[tokio::test]
    async fn concurrent_writer_waits_for_lock_instead_of_failing() {
        let path = temp_db_path("concurrent");
        let db_a = Database::open(&path).await.expect("open first database");
        let db_b = Database::open(&path).await.expect("open second database");

        sqlx::query("CREATE TABLE IF NOT EXISTS busy_probe (id INTEGER PRIMARY KEY)")
            .execute(db_a.pool())
            .await
            .expect("create probe table");

        let mut tx = db_a.begin().await.expect("begin write transaction");
        sqlx::query("INSERT INTO busy_probe (id) VALUES (1)")
            .execute(&mut *tx)
            .await
            .expect("hold write lock");

        let second_writer = tokio::spawn(async move {
            let result = sqlx::query("INSERT INTO busy_probe (id) VALUES (2)")
                .execute(db_b.pool())
                .await;
            (result.is_ok(), db_b)
        });

        // Keep the lock held long enough that an immediate busy failure would
        // be observable before the transaction is released.
        tokio::time::sleep(Duration::from_millis(300)).await;
        tx.commit().await.expect("release write lock");

        let (succeeded, db_b) = second_writer.await.expect("join second writer");
        assert!(
            succeeded,
            "second writer should wait for the lock instead of failing with SQLITE_BUSY"
        );

        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM busy_probe")
            .fetch_one(db_b.pool())
            .await
            .expect("count rows");
        assert_eq!(count, 2);

        drop(db_a);
        drop(db_b);
        remove_db_files(&path);
    }

    #[tokio::test]
    async fn malformed_database_is_quarantined_and_starts_fresh() {
        let path = temp_db_path("malformed");
        let garbage = b"this is not a sqlite database, just garbage bytes".repeat(64);
        std::fs::write(&path, &garbage).expect("write malformed database");

        let db = Database::open(&path)
            .await
            .expect("malformed database should start fresh");

        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM sessions")
            .fetch_one(db.pool())
            .await
            .expect("fresh store has migrated sessions table");
        assert_eq!(count, 0);

        let mut quarantined = None;
        let prefix = format!("{}.", path.file_name().unwrap().to_string_lossy());
        for entry in std::fs::read_dir(path.parent().unwrap()).expect("read temp dir") {
            let entry = entry.expect("dir entry");
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) && name.contains(".corrupt-") {
                quarantined = Some(entry.path());
                break;
            }
        }
        let quarantined = quarantined.expect("malformed database is preserved aside");
        assert_eq!(
            std::fs::read(&quarantined).expect("read quarantined database"),
            garbage
        );
        assert!(
            path.exists(),
            "fresh database replaces the quarantined path"
        );

        drop(db);
        let _ = std::fs::remove_file(quarantined);
        remove_db_files(&path);
    }

    #[tokio::test]
    async fn absent_and_cleared_store_starts_fresh_and_reopens_cleanly() {
        let path = temp_db_path("cleared");
        assert!(!path.exists());

        let db = Database::open(&path)
            .await
            .expect("absent store starts fresh");
        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM sessions")
            .fetch_one(db.pool())
            .await
            .expect("migrated store");
        assert_eq!(count, 0);
        drop(db);

        // Simulate the whole-file archive-reset swap: remove the store and its
        // sidecars, then open again as a clean slate.
        remove_db_files(&path);
        let db = Database::open(&path)
            .await
            .expect("cleared store reopens cleanly");
        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM sessions")
            .fetch_one(db.pool())
            .await
            .expect("cleared store migrated");
        assert_eq!(count, 0);

        drop(db);
        remove_db_files(&path);
    }
}
