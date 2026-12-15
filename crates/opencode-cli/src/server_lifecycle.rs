//! Lifecycle management for the local `serve` process a TUI launch spawns.
//!
//! BUG-082: `ort` starts a fresh local server for every TUI launch. If the TUI
//! exits through the normal drop path the child is killed, but a signal-killed
//! TUI (for example via `close-current-session`) or a crash bypasses that path
//! and leaves the `serve` process reparented to init as an orphan.
//!
//! This module provides three cooperating pieces:
//!
//! 1. [`install_parent_liveness_watchdog`] runs inside the spawned `serve`
//!    process. When the TUI declares itself as the owner (via
//!    [`PARENT_PID_ENV`]), a watchdog thread terminates the server once the TUI
//!    process disappears.
//! 2. [`request_detach`] lets an explicit `/detach` tell that watchdog to stop
//!    enforcing parent liveness, so a deliberately detached server survives.
//! 3. [`reap_orphaned_servers`] is a best-effort startup sweep that terminates
//!    pre-existing orphaned servers for the current workspace. It enumerates
//!    processes with `/proc` on Linux and with `ps`/`lsof` on other Unix hosts
//!    (macOS has no procfs), so the sweep works on both.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Environment variable the TUI sets on the spawned server so the child knows
/// which process owns it. Absent for direct `serve`/`web`/`acp` launches.
pub const PARENT_PID_ENV: &str = "OPENCODE_TUI_PARENT_PID";

/// Watchdog poll interval. Small enough to clean up a killed TUI promptly and
/// large enough to avoid a busy loop.
const WATCHDOG_INTERVAL: Duration = Duration::from_secs(2);

/// Set by the detach handoff signal so the watchdog stops enforcing liveness.
#[cfg(unix)]
static DETACH_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A `serve` process discovered on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeProcess {
    pub pid: u32,
    pub ppid: u32,
    pub exe: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<String>,
}

/// A `plugin-host.ts` subprocess discovered on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHostProcess {
    pub pid: u32,
    pub ppid: u32,
    pub args: Vec<String>,
}

/// Install the parent-liveness watchdog in the current process.
///
/// Only active when the TUI launched this process and set [`PARENT_PID_ENV`].
/// Direct `serve`/`web`/`acp` launches have no owner and are left alone.
#[cfg(unix)]
pub fn install_parent_liveness_watchdog() {
    let Some(expected_parent) = std::env::var(PARENT_PID_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
    else {
        return;
    };

    // Only enforce liveness when we really are a child of the declared owner.
    if current_parent_pid() != expected_parent {
        return;
    }

    install_detach_handler();

    let spawn = std::thread::Builder::new()
        .name("server-parent-watchdog".to_string())
        .spawn(move || loop {
            std::thread::sleep(WATCHDOG_INTERVAL);
            if DETACH_REQUESTED.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            // A reparented process (PPID changed) has lost its owning TUI.
            if current_parent_pid() != expected_parent || !process_exists(expected_parent) {
                terminate_self();
                return;
            }
        });
    let _ = spawn;
}

#[cfg(not(unix))]
pub fn install_parent_liveness_watchdog() {}

/// Tell the spawned server that it is being deliberately detached and must not
/// follow its parent's death. Used by the `/detach` TUI exit path.
#[cfg(unix)]
pub fn request_detach(child_pid: u32) {
    // The handler flips an atomic before the TUI process exits; give it a
    // moment to be delivered so the following process exit cannot race it.
    unsafe {
        libc::kill(child_pid as libc::pid_t, libc::SIGUSR1);
    }
    std::thread::sleep(Duration::from_millis(100));
}

#[cfg(not(unix))]
pub fn request_detach(_child_pid: u32) {}

/// Reap orphaned `serve` processes for `workspace`.
///
/// An orphan is a `serve` process of this binary, in the current workspace,
/// whose owning TUI is gone (reparented to init or a live-but-unrelated parent
/// is impossible to distinguish, so only a dead/absent owner is reaped).
/// Returns the PIDs that were signalled.
pub fn reap_orphaned_servers(workspace: &Path) -> Vec<u32> {
    let current_exe = std::env::current_exe().unwrap_or_default();
    let workspace = canonical_or_raw(workspace);
    let mut reaped = Vec::new();
    for process in collect_serve_processes() {
        if is_orphaned_serve(&process, &workspace, &current_exe) {
            terminate_process(process.pid);
            reaped.push(process.pid);
        }
    }
    reaped
}

/// Reap orphaned `serve` processes of this binary in **any** workspace.
///
/// This is the explicit `debug servers --clean --all` path. The automatic
/// startup sweep is workspace-scoped so an intentionally detached server in
/// another project is not killed by an unrelated launch; `--all` is the
/// deliberate way to clear a machine-wide backlog of stale servers.
pub fn reap_all_orphaned_servers() -> Vec<u32> {
    let current_exe = std::env::current_exe().unwrap_or_default();
    let mut reaped = Vec::new();
    for process in collect_serve_processes() {
        if !is_serve_invocation(&process.args) || !same_exe(&process.exe, &current_exe) {
            continue;
        }
        if is_orphaned(&process) {
            terminate_process(process.pid);
            reaped.push(process.pid);
        }
    }
    reaped
}

/// Return every `serve` process of this binary visible on the host.
pub fn serve_processes() -> Vec<ServeProcess> {
    collect_serve_processes()
}

/// Reap orphaned `plugin-host.ts` children left behind by a dead server.
///
/// BUG-102: matches only processes whose arguments name the loader's own script
/// (`<cache>/opencode/plugin-host.ts`), so unrelated bun/node processes are
/// never touched. Works on Linux (`/proc`) and macOS (`ps`).
pub fn reap_orphaned_plugin_hosts() -> Vec<u32> {
    let mut reaped = Vec::new();
    for process in collect_plugin_host_processes() {
        if is_orphaned_ppid(process.ppid) {
            terminate_process(process.pid);
            reaped.push(process.pid);
        }
    }
    reaped
}

/// True when `process` is a `serve` process of `current_exe` running in
/// `workspace` whose owning parent is no longer alive.
pub fn is_orphaned_serve(process: &ServeProcess, workspace: &Path, current_exe: &Path) -> bool {
    if !is_serve_invocation(&process.args) {
        return false;
    }
    if !same_exe(&process.exe, current_exe) {
        return false;
    }
    if !same_dir(&process.cwd, workspace) {
        return false;
    }
    is_orphaned(process)
}

/// True when the process has no live owner (reparented or owner gone).
pub fn is_orphaned(process: &ServeProcess) -> bool {
    is_orphaned_ppid(process.ppid)
}

/// True when a process with parent `ppid` has no live owner.
pub fn is_orphaned_ppid(ppid: u32) -> bool {
    // PID 1 (or a subreaper) owns reparented processes.
    if ppid <= 1 {
        return true;
    }
    !process_exists(ppid)
}

/// Network endpoint parsed from a live `serve` process command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeEndpoint {
    pub bind_host: String,
    pub port: u16,
}

impl ServeEndpoint {
    pub fn client_base_url(&self) -> String {
        base_url_for(&self.bind_host, self.port)
    }
}

/// Return ORT `serve` processes only (never vanilla `opencode` server processes).
pub fn ort_serve_processes() -> Vec<ServeProcess> {
    let current_exe = std::env::current_exe().unwrap_or_default();
    serve_processes()
        .into_iter()
        .filter(|process| same_exe(&process.exe, &current_exe))
        .collect()
}

/// Parse the bind host/port a `serve` invocation actually uses.
///
/// Mirrors the CLI defaults: `--hostname 127.0.0.1`, port `0` resolves to the
/// default `3000`, and `--mdns` upgrades the default loopback host to `0.0.0.0`.
pub fn parse_serve_endpoint(args: &[String]) -> ServeEndpoint {
    let mut hostname = "127.0.0.1".to_string();
    let mut port: u16 = 0;
    let mut mdns = false;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--hostname" {
            if let Some(value) = iter.next() {
                hostname = value.clone();
            }
        } else if let Some(value) = arg.strip_prefix("--hostname=") {
            hostname = value.to_string();
        } else if arg == "--port" {
            if let Some(value) = iter.next() {
                if let Ok(parsed) = value.parse::<u16>() {
                    port = parsed;
                }
            }
        } else if let Some(value) = arg.strip_prefix("--port=") {
            if let Ok(parsed) = value.parse::<u16>() {
                port = parsed;
            }
        } else if arg == "--mdns" {
            mdns = true;
        }
    }
    let bind_host = if mdns && hostname == "127.0.0.1" {
        "0.0.0.0".to_string()
    } else {
        hostname
    };
    ServeEndpoint {
        bind_host,
        port: if port == 0 { 3000 } else { port },
    }
}

/// Loopback-friendly base URL for probing a serve process from the host itself.
pub fn base_url_for(bind_host: &str, port: u16) -> String {
    let host = match bind_host {
        "0.0.0.0" => "127.0.0.1".to_string(),
        "::" | "[::]" => "[::1]".to_string(),
        value if value.contains(':') && !value.starts_with('[') => format!("[{}]", value),
        value => value.to_string(),
    };
    format!("http://{}:{}", host, port)
}

// --- purity helpers (unit tested) -----------------------------------------

fn is_serve_invocation(args: &[String]) -> bool {
    args.iter().skip(1).any(|arg| arg == "serve")
}

/// The script path the plugin loader writes and runs.
fn expected_plugin_host_script() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("opencode")
        .join("plugin-host.ts")
}

/// True when `arg` names the plugin-host script.
///
/// Matches the exact cache path the loader writes or any `file://`-prefixed
/// form of it, plus the same `opencode/plugin-host.ts` suffix under a different
/// cache root. Component-aware, so a bare `bun`/`node` process is never matched.
fn is_plugin_host_script(arg: &str, expected: &Path) -> bool {
    let raw = arg.strip_prefix("file://").unwrap_or(arg);
    let path = Path::new(raw);
    path == expected || path.ends_with("opencode/plugin-host.ts")
}

fn is_plugin_host_invocation(args: &[String]) -> bool {
    let expected = expected_plugin_host_script();
    args.iter().any(|arg| is_plugin_host_script(arg, &expected))
}

fn same_exe(candidate: &Path, current: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (
        std::fs::canonicalize(candidate),
        std::fs::canonicalize(current),
    ) {
        if a == b {
            return true;
        }
    }
    // Different revisions/install paths (for example an older `ort` bundle) are
    // still this product; match on the binary name, never on arbitrary servers.
    matches!(
        candidate.file_name().and_then(|name| name.to_str()),
        Some("opencode-modded-rust") | Some("scopemux-code")
    )
}

fn same_dir(candidate: &Path, workspace: &Path) -> bool {
    canonical_or_raw(candidate) == canonical_or_raw(workspace)
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn parse_cmdline(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect()
}

fn parse_ppid(status: &str) -> Option<u32> {
    status.lines().find_map(|line| {
        line.strip_prefix("PPid:")
            .and_then(|rest| rest.trim().parse::<u32>().ok())
    })
}

// --- platform process inspection ------------------------------------------

#[cfg(target_os = "linux")]
fn collect_serve_processes() -> Vec<ServeProcess> {
    use std::fs;

    let self_pid = std::process::id();
    let mut processes = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return processes;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let base = entry.path();
        let Ok(cmdline) = fs::read(base.join("cmdline")) else {
            continue;
        };
        let args = parse_cmdline(&cmdline);
        if !is_serve_invocation(&args) {
            continue;
        }
        let Ok(exe) = fs::read_link(base.join("exe")) else {
            continue;
        };
        let Ok(cwd) = fs::read_link(base.join("cwd")) else {
            continue;
        };
        let ppid = fs::read_to_string(base.join("status"))
            .ok()
            .and_then(|status| parse_ppid(&status))
            .unwrap_or(0);
        processes.push(ServeProcess {
            pid,
            ppid,
            exe,
            cwd,
            args,
        });
    }
    processes
}

#[cfg(not(target_os = "linux"))]
fn collect_serve_processes() -> Vec<ServeProcess> {
    // macOS has no procfs. Enumerate `serve` commands with `ps`, then resolve
    // their working directory with a single `lsof` call so the caller can still
    // scope reaping to the current workspace.
    let mut processes = collect_serve_processes_ps();
    enrich_cwds_with_lsof(&mut processes);
    processes
}

#[cfg(unix)]
#[allow(dead_code)]
fn collect_serve_processes_ps() -> Vec<ServeProcess> {
    let output = std::process::Command::new("ps")
        // `-ww` disables the terminal-width truncation BSD `ps` otherwise
        // applies to the command column.
        .args(["-ww", "-Ao", "pid=,ppid=,command="])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    parse_ps_serve_output(&String::from_utf8_lossy(&output.stdout), std::process::id())
}

/// Resolve each process's cwd with one `lsof` call. When `lsof` is unavailable
/// (or cannot map a pid) the cwd stays empty, so the process is never reaped.
#[cfg(unix)]
#[allow(dead_code)]
fn enrich_cwds_with_lsof(processes: &mut [ServeProcess]) {
    if processes.is_empty() {
        return;
    }
    let pids: Vec<String> = processes.iter().map(|p| p.pid.to_string()).collect();
    let output = std::process::Command::new("lsof")
        .args(["-nP", "-a", "-d", "cwd", "-p", &pids.join(","), "-Fn"])
        .output();
    let Ok(output) = output else {
        return;
    };
    let cwds = parse_lsof_cwd_output(&String::from_utf8_lossy(&output.stdout));
    for process in processes {
        if let Some(cwd) = cwds.get(&process.pid) {
            process.cwd = cwd.clone();
        }
    }
}

/// Parse `ps -Ao pid=,ppid=,command=` output into `serve` processes.
///
/// Kept platform-independent so it can be unit tested on Linux CI even though
/// only the non-Linux collector calls it.
#[allow(dead_code)]
fn parse_ps_serve_output(text: &str, self_pid: u32) -> Vec<ServeProcess> {
    let mut processes = Vec::new();
    for line in text.lines() {
        let Some((pid, ppid, command)) = split_ps_line(line) else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let args: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        if !is_serve_invocation(&args) {
            continue;
        }
        let Some(exe) = args.first() else {
            continue;
        };
        processes.push(ServeProcess {
            pid,
            ppid,
            exe: PathBuf::from(exe),
            // Filled in by the caller from `lsof`; an empty cwd never matches a
            // workspace, so an unmapped process is not reaped.
            cwd: PathBuf::new(),
            args,
        });
    }
    processes
}

#[allow(dead_code)]
fn split_ps_line(line: &str) -> Option<(u32, u32, &str)> {
    let line = line.trim_start();
    let pid_end = line.find(char::is_whitespace)?;
    let pid = line[..pid_end].parse::<u32>().ok()?;
    let rest = line[pid_end..].trim_start();
    let ppid_end = rest.find(char::is_whitespace)?;
    let ppid = rest[..ppid_end].parse::<u32>().ok()?;
    let command = rest[ppid_end..].trim_start();
    if command.is_empty() {
        return None;
    }
    Some((pid, ppid, command))
}

/// Parse `lsof -a -d cwd -p <pids> -Fn` output into `pid -> cwd`.
#[allow(dead_code)]
fn parse_lsof_cwd_output(text: &str) -> std::collections::HashMap<u32, PathBuf> {
    let mut cwds = std::collections::HashMap::new();
    let mut current_pid: Option<u32> = None;
    for line in text.lines() {
        if let Some(raw_pid) = line.strip_prefix('p') {
            current_pid = raw_pid.trim().parse::<u32>().ok();
        } else if let Some(path) = line.strip_prefix('n') {
            if let Some(pid) = current_pid {
                cwds.insert(pid, PathBuf::from(path));
            }
        }
    }
    cwds
}

// --- plugin-host process inspection ---------------------------------------

#[cfg(target_os = "linux")]
fn collect_plugin_host_processes() -> Vec<PluginHostProcess> {
    use std::fs;

    let self_pid = std::process::id();
    let mut processes = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return processes;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let base = entry.path();
        let Ok(cmdline) = fs::read(base.join("cmdline")) else {
            continue;
        };
        let args = parse_cmdline(&cmdline);
        if !is_plugin_host_invocation(&args) {
            continue;
        }
        let ppid = fs::read_to_string(base.join("status"))
            .ok()
            .and_then(|status| parse_ppid(&status))
            .unwrap_or(0);
        processes.push(PluginHostProcess { pid, ppid, args });
    }
    processes
}

/// macOS has no procfs; enumerate plugin-host commands with `ps`. The script
/// path is matched from the command line, so an empty cwd is not a problem.
#[cfg(not(target_os = "linux"))]
fn collect_plugin_host_processes() -> Vec<PluginHostProcess> {
    let output = std::process::Command::new("ps")
        .args(["-ww", "-Ao", "pid=,ppid=,command="])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    parse_ps_plugin_host_output(&String::from_utf8_lossy(&output.stdout), std::process::id())
}

/// Parse `ps -Ao pid=,ppid=,command=` output into plugin-host processes.
///
/// Kept platform-independent so it can be unit tested on Linux CI even though
/// only the non-Linux collector calls it.
#[allow(dead_code)]
fn parse_ps_plugin_host_output(text: &str, self_pid: u32) -> Vec<PluginHostProcess> {
    let mut processes = Vec::new();
    for line in text.lines() {
        let Some((pid, ppid, command)) = split_ps_line(line) else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let args: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        if !is_plugin_host_invocation(&args) {
            continue;
        }
        processes.push(PluginHostProcess { pid, ppid, args });
    }
    processes
}

#[cfg(unix)]
fn current_parent_pid() -> u32 {
    unsafe { libc::getppid() as u32 }
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn process_exists(_pid: u32) -> bool {
    false
}

#[cfg(unix)]
fn terminate_process(pid: u32) {
    if pid <= 1 {
        return;
    }
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGTERM);
    }
    for _ in 0..20 {
        if !process_exists(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn terminate_process(_pid: u32) {}

#[cfg(unix)]
fn terminate_self() {
    // SIGTERM matches the default terminate path; fall back to a hard exit if a
    // future handler swallows it.
    unsafe {
        libc::raise(libc::SIGTERM);
    }
    std::process::exit(0);
}

#[cfg(unix)]
extern "C" fn handle_detach_signal(_signal: libc::c_int) {
    DETACH_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(unix)]
fn install_detach_handler() {
    unsafe {
        libc::signal(
            libc::SIGUSR1,
            handle_detach_signal as *const () as libc::sighandler_t,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, ppid: u32, cwd: &str, exe: &str, args: &[&str]) -> ServeProcess {
        ServeProcess {
            pid,
            ppid,
            exe: PathBuf::from(exe),
            cwd: PathBuf::from(cwd),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    #[test]
    fn parse_serve_endpoint_handles_flags_and_defaults() {
        let args: Vec<String> = [
            "opencode-modded-rust",
            "serve",
            "--port",
            "3188",
            "--hostname",
            "127.0.0.1",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let endpoint = parse_serve_endpoint(&args);
        assert_eq!(endpoint.bind_host, "127.0.0.1");
        assert_eq!(endpoint.port, 3188);
        assert_eq!(endpoint.client_base_url(), "http://127.0.0.1:3188");

        let defaults: Vec<String> = ["opencode-modded-rust", "serve", "--port", "0"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let endpoint = parse_serve_endpoint(&defaults);
        assert_eq!(endpoint.bind_host, "127.0.0.1");
        assert_eq!(endpoint.port, 3000);

        let equals: Vec<String> = [
            "scopemux-code",
            "serve",
            "--port=3199",
            "--hostname=0.0.0.0",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let endpoint = parse_serve_endpoint(&equals);
        assert_eq!(endpoint.bind_host, "0.0.0.0");
        assert_eq!(endpoint.port, 3199);

        let mdns: Vec<String> = ["opencode-modded-rust", "serve", "--mdns"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let endpoint = parse_serve_endpoint(&mdns);
        assert_eq!(endpoint.bind_host, "0.0.0.0");
        assert_eq!(endpoint.port, 3000);
    }

    #[test]
    fn base_url_maps_wildcard_bind_to_loopback_and_brackets_ipv6() {
        assert_eq!(base_url_for("0.0.0.0", 3187), "http://127.0.0.1:3187");
        assert_eq!(base_url_for("::", 3187), "http://[::1]:3187");
        assert_eq!(base_url_for("127.0.0.1", 3187), "http://127.0.0.1:3187");
    }

    #[test]
    fn vanilla_opencode_is_not_an_ort_serve_process() {
        let ort = Path::new("/opt/ort/opencode-modded-rust");
        assert!(same_exe(Path::new("/opt/ort/opencode-modded-rust"), ort));
        assert!(same_exe(Path::new("/opt/other/scopemux-code"), ort));
        assert!(!same_exe(Path::new("/usr/local/bin/opencode"), ort));
    }

    #[test]
    fn parse_cmdline_splits_nul_terminated_args() {
        let args = parse_cmdline(b"/opt/open\0serve\0--port\0\0");
        assert_eq!(args, vec!["/opt/open", "serve", "--port"]);
    }

    #[test]
    fn parse_ppid_reads_status_line() {
        let status = "Name:\tserve\nState:\tS\nPPid:\t4242\nThreads:\t3\n";
        assert_eq!(parse_ppid(status), Some(4242));
    }

    #[test]
    fn parse_ppid_returns_none_without_a_ppid_line() {
        assert_eq!(parse_ppid("Name:\tserve\n"), None);
    }

    #[test]
    fn serve_invocation_requires_serve_subcommand() {
        assert!(is_serve_invocation(&[
            "/bin/opencode-modded-rust".to_string(),
            "serve".to_string(),
            "--port".to_string(),
        ]));
        assert!(!is_serve_invocation(&[
            "/bin/opencode-modded-rust".to_string(),
            "tui".to_string(),
        ]));
    }

    #[test]
    fn orphaned_serve_matches_workspace_exe_and_dead_owner() {
        let workspace = PathBuf::from("/home/u/project");
        let exe = PathBuf::from("/home/u/.local/bin/opencode-modded-rust");
        let candidate = process(
            500,
            1,
            "/home/u/project",
            "/home/u/.local/bin/opencode-modded-rust",
            &["opencode-modded-rust", "serve", "--port", "3190"],
        );
        assert!(is_orphaned_serve(&candidate, &workspace, &exe));
    }

    #[test]
    fn orphaned_serve_ignores_other_workspace() {
        let workspace = PathBuf::from("/home/u/project");
        let exe = PathBuf::from("/home/u/.local/bin/opencode-modded-rust");
        let candidate = process(
            500,
            1,
            "/home/u/other",
            "/home/u/.local/bin/opencode-modded-rust",
            &["opencode-modded-rust", "serve"],
        );
        assert!(!is_orphaned_serve(&candidate, &workspace, &exe));
    }

    #[test]
    fn orphaned_serve_ignores_other_binary() {
        let workspace = PathBuf::from("/home/u/project");
        let exe = PathBuf::from("/home/u/.local/bin/opencode-modded-rust");
        let candidate = process(
            500,
            1,
            "/home/u/project",
            "/usr/local/bin/other-server",
            &["other-server", "serve"],
        );
        assert!(!is_orphaned_serve(&candidate, &workspace, &exe));
    }

    #[test]
    fn orphaned_serve_matches_older_install_path_of_same_binary() {
        let workspace = PathBuf::from("/home/u/project");
        let exe =
            PathBuf::from("/home/u/worktrees/project/.shared-target/debug/opencode-modded-rust");
        // A stale server from an older `ort` bundle still belongs to the product.
        let candidate = process(
            500,
            1,
            "/home/u/project",
            "/home/u/.local/share/ort/bin/88e0502/opencode-modded-rust",
            &["opencode-modded-rust", "serve", "--port", "3187"],
        );
        assert!(is_orphaned_serve(&candidate, &workspace, &exe));
    }

    #[test]
    fn orphaned_serve_ignores_non_serve_process() {
        let workspace = PathBuf::from("/home/u/project");
        let exe = PathBuf::from("/home/u/.local/bin/opencode-modded-rust");
        let candidate = process(
            500,
            1,
            "/home/u/project",
            "/home/u/.local/bin/opencode-modded-rust",
            &["opencode-modded-rust", "tui"],
        );
        assert!(!is_orphaned_serve(&candidate, &workspace, &exe));
    }

    #[test]
    fn live_owner_is_not_orphaned() {
        // The current process is alive, so a server parented by it is owned.
        let candidate = process(
            500,
            std::process::id(),
            "/home/u/project",
            "/home/u/.local/bin/opencode-modded-rust",
            &["opencode-modded-rust", "serve"],
        );
        assert!(!is_orphaned(&candidate));
    }

    #[test]
    fn reparented_process_is_orphaned() {
        let candidate = process(
            500,
            1,
            "/home/u/project",
            "/home/u/.local/bin/opencode-modded-rust",
            &["opencode-modded-rust", "serve"],
        );
        assert!(is_orphaned(&candidate));
    }

    #[test]
    fn ps_output_keeps_only_serve_invocations() {
        let text = "\
  100     1 /Users/u/.local/share/ort/bin/x/opencode-modded-rust serve --port 3187 --hostname 127.0.0.1
  200 100 /Users/u/.local/share/ort/bin/x/opencode-modded-rust tui --port 3187
  300     1 /usr/bin/other serve
";
        let processes = parse_ps_serve_output(text, 999);
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].pid, 100);
        assert_eq!(processes[0].ppid, 1);
        assert_eq!(processes[0].args[1], "serve");
        assert_eq!(processes[1].pid, 300);
    }

    #[test]
    fn ps_output_skips_self() {
        let text = "  42     1 /bin/opencode-modded-rust serve\n";
        assert!(parse_ps_serve_output(text, 42).is_empty());
    }

    #[test]
    fn ps_line_parses_pid_ppid_and_command() {
        assert_eq!(
            split_ps_line("  123    45 /bin/opencode-modded-rust serve --port 3187"),
            Some((123, 45, "/bin/opencode-modded-rust serve --port 3187"))
        );
        assert_eq!(split_ps_line("not a ps line"), None);
    }

    #[test]
    fn lsof_output_maps_cwd_per_pid() {
        let text = "\
p100
fcwd
n/Users/u/project
p300
fcwd
n/Users/u/other
";
        let cwds = parse_lsof_cwd_output(text);
        assert_eq!(cwds.get(&100), Some(&PathBuf::from("/Users/u/project")));
        assert_eq!(cwds.get(&300), Some(&PathBuf::from("/Users/u/other")));
    }

    /// Exercise the non-procfs collector's external commands on the host. The
    /// test runner is not a `serve` process, so it must be excluded.
    #[cfg(unix)]
    #[test]
    fn ps_collector_runs_and_skips_self() {
        let mut processes = collect_serve_processes_ps();
        enrich_cwds_with_lsof(&mut processes);
        assert!(!processes.iter().any(|p| p.pid == std::process::id()));
    }

    #[test]
    fn plugin_host_matcher_accepts_loader_script() {
        let script = expected_plugin_host_script();
        let args = vec![
            "/usr/bin/bun".to_string(),
            "run".to_string(),
            script.display().to_string(),
        ];
        assert!(is_plugin_host_invocation(&args));
    }

    #[test]
    fn plugin_host_matcher_accepts_file_url() {
        let script = expected_plugin_host_script();
        let args = vec![
            "/usr/bin/node".to_string(),
            format!("file://{}", script.display()),
        ];
        assert!(is_plugin_host_invocation(&args));
    }

    #[test]
    fn plugin_host_matcher_rejects_unrelated_runtimes() {
        assert!(!is_plugin_host_invocation(&[
            "/usr/bin/bun".to_string(),
            "run".to_string(),
            "/home/u/project/other.ts".to_string(),
        ]));
        assert!(!is_plugin_host_invocation(&[
            "/usr/bin/node".to_string(),
            "server.js".to_string(),
        ]));
        // Same script name outside an `opencode` directory is not the loader's.
        assert!(!is_plugin_host_invocation(&[
            "/usr/bin/bun".to_string(),
            "run".to_string(),
            "/tmp/plugin-host.ts".to_string(),
        ]));
    }

    #[test]
    fn ps_plugin_host_output_keeps_only_plugin_hosts() {
        let script = expected_plugin_host_script();
        let text = format!(
            "\
  100     1 /usr/bin/bun run {}
  200   100 /usr/bin/bun run /home/u/project/other.ts
  300     1 /usr/bin/node server.js
",
            script.display()
        );
        let processes = parse_ps_plugin_host_output(&text, 999);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].pid, 100);
        assert_eq!(processes[0].ppid, 1);
    }

    #[test]
    fn ps_plugin_host_output_skips_self() {
        let script = expected_plugin_host_script();
        let text = format!("  42     1 /usr/bin/bun run {}\n", script.display());
        assert!(parse_ps_plugin_host_output(&text, 42).is_empty());
    }

    #[test]
    fn orphaned_ppid_predicate_flags_init_and_dead_parents() {
        assert!(is_orphaned_ppid(0));
        assert!(is_orphaned_ppid(1));
        // The current process is alive, so its children are owned.
        assert!(!is_orphaned_ppid(std::process::id()));
    }
}
