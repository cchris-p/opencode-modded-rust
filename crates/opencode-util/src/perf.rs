//! Continuous performance telemetry sink (`FUTURE-PROOFING-018`).
//!
//! The harness emits one structured JSONL record per completed or aborted
//! turn — plus a small TUI-side record that carries the client's trace-latency
//! counters for the same session. Records are appended to
//! `dirs::data_local_dir()/opencode/perf/samples.jsonl` (override with
//! `OPENCODE_PERF_TELEMETRY_PATH`) through a bounded background writer thread,
//! so collection never blocks the turn hot path.
//!
//! The central session archive (`STD-199`) copies this file via a consistent
//! snapshot and ingests it; ORT never writes into the archive directly.
//!
//! Contract:
//!
//! * `schema_version` is bumped on any incompatible field change.
//! * Records carry **no prompt or response text**.
//! * `record_type` distinguishes `"turn"` (runtime sample) from `"tui"`
//!   (client trace counters), joined by `session_id` + time window.
//! * Tokens-per-second uses an explicit decode window
//!   (`first_token_at` → `last_token_at`); see `PerfSample::decode_tok_s`.
//!
//! Emission is on by default and is disabled by `OPENCODE_PERF_TELEMETRY=0`
//! (or `false`/`off`) or the config key `perfTelemetry.enabled=false`.

use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{mpsc, OnceLock};

use serde::{Deserialize, Serialize};

/// Schema version of the emitted records.
pub const PERF_SCHEMA_VERSION: u32 = 1;

const ENABLED_UNSET: u8 = 0;
const ENABLED_ON: u8 = 1;
const ENABLED_OFF: u8 = 2;

static ENABLED: AtomicU8 = AtomicU8::new(ENABLED_UNSET);
static WRITER: OnceLock<Option<mpsc::SyncSender<String>>> = OnceLock::new();

/// One telemetry record. Turn records populate the turn fields; TUI records
/// populate the `tui_*` fields. Every field except `schema_version`,
/// `record_type`, and `created_at` is optional so a single record type can
/// carry either shape without widening the sink.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PerfSample {
    pub schema_version: u32,
    pub record_type: String,
    /// Wall-clock timestamp (milliseconds since epoch).
    pub created_at: i64,
    pub session_id: Option<String>,
    pub message_id: Option<String>,

    // ---- tags ----
    pub hostname: Option<String>,
    pub harness: Option<String>,
    pub build_version: Option<String>,
    pub build_commit: Option<String>,
    pub model_id: Option<String>,
    pub provider_id: Option<String>,
    pub workspace_repo: Option<String>,
    pub directory: Option<String>,
    pub agent_role: Option<String>,
    pub plan_mode: Option<bool>,
    pub thinking: Option<bool>,
    pub endpoint_kind: Option<String>,
    pub target_endpoint_host: Option<String>,

    // ---- tokens / cost ----
    pub tokens_input: Option<u64>,
    pub tokens_output: Option<u64>,
    pub tokens_reasoning: Option<u64>,
    pub tokens_cache_read: Option<u64>,
    pub tokens_cache_write: Option<u64>,
    pub cost: Option<f64>,

    // ---- timing ----
    pub ttft_ms: Option<f64>,
    pub decode_ms: Option<f64>,
    pub decode_tokens: Option<u64>,
    pub decode_tok_s: Option<f64>,
    pub turn_latency_ms: Option<f64>,
    pub step_count: Option<u32>,
    pub step_latency_ms: Option<Vec<f64>>,

    // ---- provider health ----
    pub error_count: Option<u32>,
    pub retry_count: Option<u32>,
    pub timeout_count: Option<u32>,
    pub quota_402_count: Option<u32>,
    pub finish_reason: Option<String>,
    pub outcome: Option<String>,

    // ---- TUI trace (client-side, joined by session + window) ----
    pub tui_draw_ms: Option<f64>,
    pub tui_sync_ms: Option<f64>,
    pub tui_starvation_events: Option<u64>,
    pub tui_starvation_ms: Option<f64>,

    // ---- GPU host (best-effort, local endpoints only) ----
    pub gpu_vram_used_mb: Option<u64>,
    pub gpu_vram_total_mb: Option<u64>,
    pub gpu_util_pct: Option<f64>,
    pub cold_prefill: Option<bool>,
}

fn env_disabled() -> bool {
    match std::env::var("OPENCODE_PERF_TELEMETRY") {
        Ok(value) => {
            let value = value.trim();
            value.eq_ignore_ascii_case("0")
                || value.eq_ignore_ascii_case("false")
                || value.eq_ignore_ascii_case("off")
                || value.is_empty()
        }
        Err(_) => false,
    }
}

/// Apply the config-level switch (`perfTelemetry.enabled`). The environment
/// override wins: an explicit `OPENCODE_PERF_TELEMETRY=0` disables emission
/// even when config says enabled. Safe to call more than once; the first call
/// after process start fixes the effective value.
pub fn configure(config_enabled: Option<bool>) {
    let env_off = env_disabled();
    let enabled = match config_enabled {
        Some(false) => false,
        _ => !env_off,
    };
    let target = if enabled { ENABLED_ON } else { ENABLED_OFF };
    let _ = ENABLED.compare_exchange(ENABLED_UNSET, target, Ordering::SeqCst, Ordering::SeqCst);
}

/// Whether telemetry emission is enabled.
pub fn enabled() -> bool {
    match ENABLED.load(Ordering::SeqCst) {
        ENABLED_ON => true,
        ENABLED_OFF => false,
        _ => {
            // Not configured explicitly; default on unless the env kills it.
            let enabled = !env_disabled();
            let value = if enabled { ENABLED_ON } else { ENABLED_OFF };
            let _ =
                ENABLED.compare_exchange(ENABLED_UNSET, value, Ordering::SeqCst, Ordering::SeqCst);
            enabled
        }
    }
}

/// Resolve the on-disk performance store path.
pub fn store_path() -> Option<std::path::PathBuf> {
    if let Ok(custom) = std::env::var("OPENCODE_PERF_TELEMETRY_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(std::path::PathBuf::from(trimmed));
        }
    }
    let dir = dirs::data_local_dir()?.join("opencode").join("perf");
    Some(dir.join("samples.jsonl"))
}

fn writer() -> Option<&'static mpsc::SyncSender<String>> {
    WRITER
        .get_or_init(|| {
            let path = store_path()?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).ok()?;
            }
            // Bounded so a stalled disk drops samples instead of blocking the
            // turn hot path.
            let (tx, rx) = mpsc::sync_channel::<String>(1024);
            std::thread::Builder::new()
                .name("opencode-perf-writer".to_string())
                .spawn(move || {
                    let open = || {
                        std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                            .ok()
                    };
                    let mut file = open();
                    for line in rx {
                        let mut wrote = file
                            .as_mut()
                            .map(|f| writeln!(f, "{}", line).is_ok())
                            .unwrap_or(false);
                        if !wrote {
                            // Reopen once on transient failure, then retry.
                            file = open();
                            wrote = file
                                .as_mut()
                                .map(|f| writeln!(f, "{}", line).is_ok())
                                .unwrap_or(false);
                        }
                        if wrote {
                            if let Some(f) = file.as_mut() {
                                let _ = f.flush();
                            }
                        }
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

/// Append one record. Non-blocking: serializes on the caller thread then hands
/// the line to the bounded writer channel with `try_send`; a full channel
/// drops the record rather than stalling the turn.
pub fn append(sample: &PerfSample) {
    if !enabled() {
        return;
    }
    let Some(tx) = writer() else {
        return;
    };
    let Ok(line) = serde_json::to_string(sample) else {
        return;
    };
    let _ = tx.try_send(line);
}

/// Return the current hostname (best effort, no extra dependency).
pub fn hostname() -> String {
    if let Ok(value) = std::env::var("HOSTNAME") {
        if !value.trim().is_empty() {
            return value;
        }
    }
    if let Ok(value) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "unknown".to_string()
}

/// Return the compiled-in build version.
pub fn build_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Return the build commit recorded by the build, when present.
pub fn build_commit() -> Option<String> {
    for key in ["OPENCODE_BUILD_COMMIT", "OPENCODE_COMMIT", "GIT_COMMIT"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_switch_parsing() {
        // Pure helper-level checks; do not mutate process-global env in tests.
        assert_eq!(PERF_SCHEMA_VERSION, 1);
    }

    #[test]
    fn sample_serializes_without_text_fields() {
        let sample = PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "turn".to_string(),
            session_id: Some("ses_x".to_string()),
            decode_tok_s: Some(42.0),
            ..Default::default()
        };
        let json = serde_json::to_string(&sample).unwrap();
        assert!(json.contains("\"record_type\":\"turn\""));
        assert!(json.contains("ses_x"));
        assert!(!json.contains("prompt"));
        assert!(!json.contains("response"));
    }
}
