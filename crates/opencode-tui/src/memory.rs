//! Advisory system-memory pressure monitor for the TUI.
//!
//! This is a "fuel light": it samples available memory on a bounded interval and
//! surfaces a warning while there is still headroom to wrap up, then a critical
//! state when the machine is close enough to exhaustion that the local server is
//! at risk of being OOM-killed. It never terminates or limits a session; it only
//! informs the user.
//!
//! Thresholds are bound to *available* memory (not usage), because
//! `MemAvailable` already accounts for reclaimable page cache. Defaults are
//! 2 GiB for warning and 512 MiB for critical; both are overridable with
//! `OPENCODE_MEMORY_WARNING_MB` / `OPENCODE_MEMORY_CRITICAL_MB`, and the whole
//! monitor is disabled with `OPENCODE_MEMORY_WATCH=0`.

use std::time::{Duration, Instant};

const BYTES_PER_MB: u64 = 1024 * 1024;
const BYTES_PER_GIB: u64 = 1024 * 1024 * 1024;

/// Default available-memory bound (in MiB) below which the warning is shown.
pub const DEFAULT_WARNING_MB: u64 = 2048;
/// Default available-memory bound (in MiB) below which the critical state is shown.
pub const DEFAULT_CRITICAL_MB: u64 = 512;

/// Hysteresis in bytes so the level does not flap around a threshold.
const RECOVERY_HYSTERESIS_BYTES: u64 = 256 * BYTES_PER_MB;
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryLevel {
    Normal,
    Warning,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryBanner {
    pub level: MemoryLevel,
    pub text: String,
}

pub struct MemoryMonitor {
    enabled: bool,
    warning_bytes: u64,
    critical_bytes: u64,
    poll_interval: Duration,
    last_sample: Option<Instant>,
    level: MemoryLevel,
    snapshot: Option<MemorySnapshot>,
}

impl Default for MemoryMonitor {
    fn default() -> Self {
        Self::from_env()
    }
}

impl MemoryMonitor {
    pub fn from_env() -> Self {
        let enabled = std::env::var("OPENCODE_MEMORY_WATCH")
            .map(|value| {
                !matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "0" | "false" | "off" | "no" | ""
                )
            })
            .unwrap_or(true);
        let critical_mb = env_u64("OPENCODE_MEMORY_CRITICAL_MB").unwrap_or(DEFAULT_CRITICAL_MB);
        let warning_mb = env_u64("OPENCODE_MEMORY_WARNING_MB")
            .unwrap_or(DEFAULT_WARNING_MB)
            .max(critical_mb);
        Self {
            enabled,
            warning_bytes: warning_mb.saturating_mul(BYTES_PER_MB),
            critical_bytes: critical_mb.saturating_mul(BYTES_PER_MB),
            poll_interval: SAMPLE_INTERVAL,
            last_sample: None,
            level: MemoryLevel::Normal,
            snapshot: None,
        }
    }

    pub fn level(&self) -> MemoryLevel {
        self.level
    }

    pub fn snapshot(&self) -> Option<MemorySnapshot> {
        self.snapshot
    }

    /// Sample at most once per poll interval. Returns `Some(level)` only when the
    /// level changed since the previous sample, so callers can react to edges
    /// without spamming on every tick.
    pub fn maybe_sample(&mut self, now: Instant) -> Option<MemoryLevel> {
        if !self.enabled {
            return None;
        }
        if let Some(last) = self.last_sample {
            if now.saturating_duration_since(last) < self.poll_interval {
                return None;
            }
        }
        self.last_sample = Some(now);

        let snapshot = read_system_memory()?;
        self.snapshot = Some(snapshot);
        let level = classify(
            snapshot.available_bytes,
            self.warning_bytes,
            self.critical_bytes,
            self.level,
        );
        if level != self.level {
            self.level = level;
            Some(level)
        } else {
            None
        }
    }

    /// Banner text for the current level, or `None` when pressure is normal.
    pub fn banner(&self) -> Option<MemoryBanner> {
        let snapshot = self.snapshot?;
        match self.level {
            MemoryLevel::Normal => None,
            MemoryLevel::Warning => {
                let free = format_available(snapshot.available_bytes);
                Some(MemoryBanner {
                    level: self.level,
                    text: format!(
                        "Low memory: {free} free — wrap up soon; the session may be killed if memory runs out."
                    ),
                })
            }
            MemoryLevel::Critical => {
                let free = format_available(snapshot.available_bytes);
                Some(MemoryBanner {
                    level: self.level,
                    text: format!(
                        "CRITICAL memory: only {free} free — finish now; this session may be killed. Your work is saved; resume with the printed session command."
                    ),
                })
            }
        }
    }
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// Classify available memory into a level, applying hysteresis against the
/// previous level so the banner does not flicker at a boundary.
pub fn classify(available: u64, warning: u64, critical: u64, previous: MemoryLevel) -> MemoryLevel {
    if available <= critical {
        return MemoryLevel::Critical;
    }
    if previous == MemoryLevel::Critical
        && available < critical.saturating_add(RECOVERY_HYSTERESIS_BYTES)
    {
        return MemoryLevel::Critical;
    }
    if available <= warning {
        return MemoryLevel::Warning;
    }
    if previous >= MemoryLevel::Warning
        && available < warning.saturating_add(RECOVERY_HYSTERESIS_BYTES)
    {
        return MemoryLevel::Warning;
    }
    MemoryLevel::Normal
}

/// Human-friendly available-memory size: `2.1 GiB`, `640 MiB`.
pub fn format_available(bytes: u64) -> String {
    if bytes >= BYTES_PER_GIB {
        format!("{:.1} GiB", bytes as f64 / BYTES_PER_GIB as f64)
    } else {
        format!("{} MiB", bytes / BYTES_PER_MB)
    }
}

#[cfg(target_os = "linux")]
fn read_system_memory() -> Option<MemorySnapshot> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_meminfo(&text)
}

/// Parse the parts of `/proc/meminfo` we need. Split out for unit testing.
#[cfg(target_os = "linux")]
pub fn parse_meminfo(text: &str) -> Option<MemorySnapshot> {
    let mut total_kb = None;
    let mut available_kb = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available_kb = parse_kb(rest);
        }
    }
    let total_kb = total_kb?;
    let available_kb = available_kb?.min(total_kb);
    Some(MemorySnapshot {
        total_bytes: total_kb.saturating_mul(1024),
        available_bytes: available_kb.saturating_mul(1024),
    })
}

/// Parse a leading integer out of a `meminfo` value such as `"  32768 kB"`.
#[cfg(target_os = "linux")]
fn parse_kb(value: &str) -> Option<u64> {
    value.split_whitespace().next()?.parse::<u64>().ok()
}

#[cfg(target_os = "macos")]
fn read_system_memory() -> Option<MemorySnapshot> {
    let total_bytes = run_capture("sysctl", &["-n", "hw.memsize"])?
        .trim()
        .parse::<u64>()
        .ok()?;
    let vm_stat = run_capture("vm_stat", &[])?;
    let available_bytes = parse_vm_stat(&vm_stat)?.min(total_bytes);
    Some(MemorySnapshot {
        total_bytes,
        available_bytes,
    })
}

#[cfg(target_os = "macos")]
fn run_capture(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// Parse `vm_stat` output into an approximate available byte count
/// (free + inactive + speculative pages).
#[cfg(target_os = "macos")]
fn parse_vm_stat(text: &str) -> Option<u64> {
    let page_size = text
        .lines()
        .next()
        .and_then(|line| line.split("page size of ").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(4096);
    let mut pages = 0u64;
    for line in text.lines() {
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        if matches!(
            label.trim(),
            "Pages free" | "Pages inactive" | "Pages speculative"
        ) {
            if let Some(count) = value.trim().trim_end_matches('.').parse::<u64>().ok() {
                pages = pages.saturating_add(count);
            }
        }
    }
    Some(pages.saturating_mul(page_size))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_system_memory() -> Option<MemorySnapshot> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = BYTES_PER_MB;

    #[test]
    fn classifies_normal_warning_and_critical() {
        let warning = 2048 * MB;
        let critical = 512 * MB;
        assert_eq!(
            classify(8 * 1024 * MB, warning, critical, MemoryLevel::Normal),
            MemoryLevel::Normal
        );
        assert_eq!(
            classify(1024 * MB, warning, critical, MemoryLevel::Normal),
            MemoryLevel::Warning
        );
        assert_eq!(
            classify(256 * MB, warning, critical, MemoryLevel::Normal),
            MemoryLevel::Critical
        );
    }

    #[test]
    fn hysteresis_holds_level_until_recovery_margin() {
        let warning = 2048 * MB;
        let critical = 512 * MB;
        // Just above critical but inside the recovery margin: stays critical.
        assert_eq!(
            classify(600 * MB, warning, critical, MemoryLevel::Critical),
            MemoryLevel::Critical
        );
        // Above the recovery margin: drops to warning, then normal.
        assert_eq!(
            classify(1024 * MB, warning, critical, MemoryLevel::Critical),
            MemoryLevel::Warning
        );
        // Just above warning but inside its margin: stays warning.
        assert_eq!(
            classify(2100 * MB, warning, critical, MemoryLevel::Warning),
            MemoryLevel::Warning
        );
        assert_eq!(
            classify(4096 * MB, warning, critical, MemoryLevel::Warning),
            MemoryLevel::Normal
        );
    }

    #[test]
    fn formats_available_memory() {
        assert_eq!(format_available(3 * BYTES_PER_GIB), "3.0 GiB");
        assert_eq!(format_available(640 * MB), "640 MiB");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_meminfo_fields() {
        let text = "\
MemTotal:       16384000 kB
MemFree:         1000000 kB
MemAvailable:    8192000 kB
";
        let snapshot = parse_meminfo(text).expect("meminfo parses");
        assert_eq!(snapshot.total_bytes, 16384000 * 1024);
        assert_eq!(snapshot.available_bytes, 8192000 * 1024);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parse_meminfo_clamps_available_to_total() {
        let text = "\
MemTotal:       1000 kB
MemAvailable:   9999 kB
";
        let snapshot = parse_meminfo(text).expect("meminfo parses");
        assert_eq!(snapshot.available_bytes, 1000 * 1024);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parse_meminfo_requires_both_fields() {
        assert!(parse_meminfo("MemTotal: 1000 kB\n").is_none());
    }
}
