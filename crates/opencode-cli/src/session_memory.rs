//! Per-session memory bound wiring for the local server spawn (BUG-103).
//!
//! `OPENCODE_SESSION_MEMORY_MAX_MB` (0/unset = disabled) bounds one ORT
//! session. On Linux the primary mechanism is a transient `systemd-run --user
//! --scope` that carries `MemoryMax`/`MemorySwapMax=0` for the whole server
//! tree. When that is unavailable (or on macOS) the server and its plugin
//! children fall back to a per-process `RLIMIT_AS`, which is not aggregate.

use std::path::Path;

pub use opencode_plugin::memory::session_memory_max_mb;

/// Name of the transient user-scope unit that bounds the server tree.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn scope_unit_name(port: u16) -> String {
    format!("ort-session-{port}.scope")
}

/// True when the host can run `systemd-run --user --scope` against a live user
/// manager. A missing `systemd-run`/`systemctl` or an unreachable user manager
/// makes the caller fall back to `RLIMIT_AS`.
#[cfg(target_os = "linux")]
pub fn systemd_user_scope_available() -> bool {
    if which::which("systemd-run").is_err() || which::which("systemctl").is_err() {
        return false;
    }
    match std::process::Command::new("systemctl")
        .args(["--user", "is-system-running"])
        .output()
    {
        Ok(output) => {
            let state = String::from_utf8_lossy(&output.stdout);
            matches!(
                state.trim(),
                "running" | "degraded" | "starting" | "initializing" | "maintenance" | "stopping"
            )
        }
        Err(_) => false,
    }
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn systemd_user_scope_available() -> bool {
    false
}

/// Build argv for `systemd-run --user --scope ... -- <program> <args>`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn systemd_scope_args(
    unit: &str,
    limit_mb: u64,
    program: &Path,
    program_args: &[String],
) -> Vec<String> {
    let mut args = vec![
        "--user".to_string(),
        "--scope".to_string(),
        "--quiet".to_string(),
        format!("--unit={unit}"),
        "-p".to_string(),
        format!("MemoryMax={limit_mb}M"),
        "-p".to_string(),
        "MemorySwapMax=0".to_string(),
        "--".to_string(),
        program.display().to_string(),
    ];
    args.extend(program_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn scope_unit_name_carries_port_and_scope_suffix() {
        assert_eq!(scope_unit_name(3187), "ort-session-3187.scope");
    }

    #[test]
    fn scope_args_bound_memory_and_disable_swap() {
        let args = systemd_scope_args(
            "ort-session-3187.scope",
            2048,
            &PathBuf::from("/opt/opencode-modded-rust"),
            &[
                "serve".to_string(),
                "--port".to_string(),
                "3187".to_string(),
            ],
        );
        assert!(args.contains(&"--user".to_string()));
        assert!(args.contains(&"--scope".to_string()));
        assert!(args.contains(&"--unit=ort-session-3187.scope".to_string()));
        assert!(args.contains(&"MemoryMax=2048M".to_string()));
        assert!(args.contains(&"MemorySwapMax=0".to_string()));
        // The `--` separator precedes the program and its args.
        let sep = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[sep + 1], "/opt/opencode-modded-rust");
        assert_eq!(args[sep + 2], "serve");
    }

    #[test]
    fn parses_zero_and_invalid_as_disabled() {
        use opencode_plugin::memory::parse_session_memory_max_mb;
        assert_eq!(parse_session_memory_max_mb(Some("0")), None);
        assert_eq!(parse_session_memory_max_mb(Some("")), None);
        assert_eq!(parse_session_memory_max_mb(Some("2048")), Some(2048));
    }
}
