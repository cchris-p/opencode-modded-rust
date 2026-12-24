use std::path::PathBuf;
use std::sync::Mutex;

use opencode_storage::Database;

const ENV_KEY: &str = "OPENCODE_DATA_DIR";

/// `OPENCODE_DATA_DIR` is process-global, so the path tests must not overlap.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn with_env_lock<F: FnOnce()>(f: F) {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f();
}

fn temp_dir(label: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "opencode-data-dir-{}-{}",
        label,
        std::process::id()
    ));
    path
}

#[cfg(target_os = "macos")]
fn canonical_database_path() -> PathBuf {
    dirs::home_dir()
        .expect("home directory")
        .join("Library")
        .join("Application Support")
        .join("opencode-ort")
        .join("opencode.db")
}

#[cfg(target_os = "linux")]
fn canonical_database_path() -> PathBuf {
    dirs::home_dir()
        .expect("home directory")
        .join(".local")
        .join("share")
        .join("opencode-ort")
        .join("opencode.db")
}

#[test]
fn canonical_ort_database_path_is_hardcoded_per_platform() {
    with_env_lock(|| {
        std::env::remove_var(ENV_KEY);
        let path = Database::get_database_path().expect("resolve database path");
        assert_eq!(path, canonical_database_path());
        assert!(path.ends_with("opencode-ort/opencode.db"));
    });
}

#[test]
fn opencode_data_dir_override_is_ignored() {
    with_env_lock(|| {
        let data_dir = temp_dir("ignored-override");
        std::env::set_var(ENV_KEY, &data_dir);

        let path = Database::get_database_path().expect("resolve database path");
        assert_eq!(path, canonical_database_path());
        assert_ne!(path, data_dir.join("opencode.db"));

        std::env::set_var(ENV_KEY, "   ");
        let blank_path = Database::get_database_path().expect("resolve database path");
        assert_eq!(blank_path, canonical_database_path());

        std::env::remove_var(ENV_KEY);
    });
}
