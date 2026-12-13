//! Per-session memory bound (BUG-103).
//!
//! `OPENCODE_SESSION_MEMORY_MAX_MB` bounds one ORT session (the local server
//! and its plugin children). It is disabled by default (`0`/unset) so the
//! launcher decides the per-host value; the standards `ort()` function reads
//! `opencode/host-limits.json` and passes it through.

/// Env var that caps one ORT session. `0` or unset disables the bound.
pub const SESSION_MEMORY_MAX_MB_ENV: &str = "OPENCODE_SESSION_MEMORY_MAX_MB";

/// Parse a raw env value into a positive MB limit. `0`, empty, or invalid values
/// disable the bound and return `None`.
pub fn parse_session_memory_max_mb(raw: Option<&str>) -> Option<u64> {
    let raw = raw?.trim();
    let mb = raw.parse::<u64>().ok()?;
    (mb > 0).then_some(mb)
}

/// Read the configured per-session memory bound in MB.
pub fn session_memory_max_mb() -> Option<u64> {
    parse_session_memory_max_mb(std::env::var(SESSION_MEMORY_MAX_MB_ENV).ok().as_deref())
}

/// Read the configured per-session memory bound in bytes.
pub fn session_memory_max_bytes() -> Option<u64> {
    session_memory_max_mb().and_then(|mb| mb.checked_mul(1024 * 1024))
}

/// Apply `RLIMIT_AS` inside a forked `pre_exec` child.
///
/// This is a per-process ceiling, not aggregate: each plugin host gets its own
/// limit. On Linux the primary bound is the transient systemd scope, so this is
/// defense-in-depth; on macOS it is the only mechanism.
#[cfg(unix)]
pub fn set_address_space_limit(bytes: u64) -> std::io::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: bytes as libc::rlim_t,
        rlim_max: bytes as libc::rlim_t,
    };
    // SAFETY: called from `pre_exec` in the forked child; `setrlimit` is
    // async-signal-safe.
    if unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_positive_limits_only() {
        assert_eq!(parse_session_memory_max_mb(Some("2048")), Some(2048));
        assert_eq!(parse_session_memory_max_mb(Some(" 512 ")), Some(512));
        assert_eq!(parse_session_memory_max_mb(Some("0")), None);
        assert_eq!(parse_session_memory_max_mb(Some("")), None);
        assert_eq!(parse_session_memory_max_mb(Some("abc")), None);
        assert_eq!(parse_session_memory_max_mb(None), None);
    }
}
