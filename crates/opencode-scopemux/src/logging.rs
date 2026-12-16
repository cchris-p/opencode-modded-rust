//! `scopemux-core` logging bridge.
//!
//! Core logging defaults to warnings/errors. The adapter installs a host
//! handler so any enabled core logs are routed through `tracing` instead of
//! being written directly to stderr. Verbose core logs stay off unless the
//! operator opts in with `OPENCODE_SCOPEMUX_LOG` (`debug`, `info`, `warning`,
//! `error`, or `off`).

use std::ffi::CStr;
use std::os::raw::{c_char, c_int};
use std::sync::OnceLock;

use crate::ffi;

const LOG_DEBUG: c_int = 0;
const LOG_INFO: c_int = 1;
const LOG_WARNING: c_int = 2;
const LOG_ERROR: c_int = 3;
const LOG_NONE: c_int = 4;

/// Environment variable controlling core log verbosity. Defaults to warnings.
pub const SCOPEMUX_LOG_ENV: &str = "OPENCODE_SCOPEMUX_LOG";

pub fn init() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        let level = level_from_env(std::env::var(SCOPEMUX_LOG_ENV).ok().as_deref());
        ffi::log_set_level(level);
        ffi::log_set_handler(Some(core_log_handler));
    });
}

fn level_from_env(value: Option<&str>) -> c_int {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("trace") | Some("debug") => LOG_DEBUG,
        Some("info") => LOG_INFO,
        Some("warn") | Some("warning") => LOG_WARNING,
        Some("error") => LOG_ERROR,
        Some("off") | Some("none") | Some("0") | Some("false") => LOG_NONE,
        _ => LOG_WARNING,
    }
}

extern "C" fn core_log_handler(level: c_int, message: *const c_char) {
    if message.is_null() {
        return;
    }
    let message = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    let message = message.trim_end_matches('\n');
    match level {
        LOG_DEBUG => tracing::debug!(target: "scopemux_core", "{message}"),
        LOG_INFO => tracing::info!(target: "scopemux_core", "{message}"),
        LOG_WARNING => tracing::warn!(target: "scopemux_core", "{message}"),
        LOG_ERROR => tracing::error!(target: "scopemux_core", "{message}"),
        _ => tracing::info!(target: "scopemux_core", "{message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_level_defaults_to_warning_and_accepts_scoped_overrides() {
        assert_eq!(level_from_env(None), LOG_WARNING);
        assert_eq!(level_from_env(Some("")), LOG_WARNING);
        assert_eq!(level_from_env(Some("debug")), LOG_DEBUG);
        assert_eq!(level_from_env(Some("INFO")), LOG_INFO);
        assert_eq!(level_from_env(Some("warn")), LOG_WARNING);
        assert_eq!(level_from_env(Some("error")), LOG_ERROR);
        assert_eq!(level_from_env(Some("off")), LOG_NONE);
    }
}
