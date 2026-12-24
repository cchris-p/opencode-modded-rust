pub mod database;
pub mod repository;
pub mod schema;

pub use database::{canonical_ort_data_dir, Database, DatabaseError};
pub use repository::{
    MessageCursor, MessagePage, MessageRepository, PromptIndexEntry, SessionRepository, SessionRun,
    SessionRunRepository, TodoItem, TodoRepository,
};

/// Whether `pid` names a live process on this host.
///
/// Used to ignore durable session-run markers left behind by a crashed or
/// killed server process.
pub fn process_exists(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if pid == 0 {
            return false;
        }
        let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
        result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        // Without a process-liveness primitive, trust rows that were not
        // cleanly removed; they are removed on normal idle transitions.
        pid != 0
    }
}
