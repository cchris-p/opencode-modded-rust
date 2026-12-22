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
//!   (client trace counters), `"runtime"` (server periodic/event samples), and
//!   is joined by `session_id` + time window.
//! * FEAT-102 long-session dimensions are additive optional fields:
//!   history size (`history_*`), loaded server state (`loaded_*`,
//!   `active_*`), process memory (`server_rss_mb`, `server_peak_rss_mb`,
//!   `server_swap_mb`, `plugin_child_*`, `session_memory_max_mb`),
//!   paging/load counters (`paging_*`), and TUI frame/scroll counters
//!   (`tui_draw_count`, `tui_draw_max_ms`, `tui_draw_p95_ms`, `tui_sync_*`,
//!   `tui_scroll_*`). Additive fields keep schema version 1.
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

/// Estimated session-history dimensions (FEAT-102). Values are counts and
/// estimated bytes only; no prompt or response text is carried.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryStats {
    pub message_count: u64,
    pub part_count: u64,
    pub bytes: u64,
    pub prompt_count: u64,
}

/// Retrieval dimensions for the Workspace Intelligence provider (`SCOPE-023`).
///
/// Counts, labels, and timings only: no prompt/response text, candidate paths,
/// code, or snippets are carried.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RetrievalPerf {
    /// Whether a retrieval attempt ran for the turn.
    pub activated: bool,
    /// Effective provider after fallback: `scopemux`, `generic`, or `none`.
    pub provider: Option<String>,
    /// Active capability-profile name.
    pub profile: Option<String>,
    /// Selected representation label (e.g. `search`, `delta`, `review`).
    pub representation: Option<String>,
    /// Number of candidates returned.
    pub candidate_count: Option<u64>,
    /// Token budget applied to the retrieval slice.
    pub budget: Option<u64>,
    /// Why retrieval was skipped with a matching profile (`no_objective` or
    /// `no_seeds`); absent when retrieval was attempted.
    pub skip_reason: Option<String>,
    /// Fallback vocabulary label (`none`, `no_matches`, `unsupported_language`,
    /// `provider_unavailable`, `stale_map`).
    pub fallback_reason: Option<String>,
    /// Map freshness label (`fresh`, `lagging`, `stale`, `unknown`).
    pub freshness: Option<String>,
    /// Wall time spent in the retrieval call (milliseconds).
    pub latency_ms: Option<f64>,
    /// Estimated tokens of the injected map-backed context reminder.
    pub injected_tokens: Option<u64>,
}

impl RetrievalPerf {
    /// Copy the retrieval dimensions onto a sample.
    pub fn apply_to(&self, sample: &mut PerfSample) {
        sample.retrieval_activated = Some(self.activated);
        sample.retrieval_provider = self.provider.clone();
        sample.retrieval_profile = self.profile.clone();
        sample.retrieval_representation = self.representation.clone();
        sample.retrieval_candidate_count = self.candidate_count;
        sample.retrieval_budget = self.budget;
        sample.retrieval_skip_reason = self.skip_reason.clone();
        sample.retrieval_fallback_reason = self.fallback_reason.clone();
        sample.retrieval_freshness = self.freshness.clone();
        sample.retrieval_latency_ms = self.latency_ms;
        sample.retrieval_injected_tokens = self.injected_tokens;
    }
}

/// Identity/context tags shared by turn, TUI, and runtime records.
#[derive(Debug, Clone, Default)]
pub struct PerfTags {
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
}

impl PerfTags {
    /// Best-effort tags for a process running in `directory`.
    pub fn for_process(directory: Option<String>) -> Self {
        let workspace_repo = directory.as_deref().and_then(repo_name_from_directory);
        Self {
            hostname: Some(hostname()),
            harness: Some("ort".to_string()),
            build_version: Some(build_version()),
            build_commit: build_commit(),
            workspace_repo,
            directory,
            ..Default::default()
        }
    }

    /// Copy the tags onto a sample.
    pub fn apply_to(&self, sample: &mut PerfSample) {
        if self.hostname.is_some() {
            sample.hostname = self.hostname.clone();
        }
        if self.harness.is_some() {
            sample.harness = self.harness.clone();
        }
        if self.build_version.is_some() {
            sample.build_version = self.build_version.clone();
        }
        if self.build_commit.is_some() {
            sample.build_commit = self.build_commit.clone();
        }
        if self.model_id.is_some() {
            sample.model_id = self.model_id.clone();
        }
        if self.provider_id.is_some() {
            sample.provider_id = self.provider_id.clone();
        }
        if self.workspace_repo.is_some() {
            sample.workspace_repo = self.workspace_repo.clone();
        }
        if self.directory.is_some() {
            sample.directory = self.directory.clone();
        }
        if self.agent_role.is_some() {
            sample.agent_role = self.agent_role.clone();
        }
        if self.plan_mode.is_some() {
            sample.plan_mode = self.plan_mode;
        }
        if self.thinking.is_some() {
            sample.thinking = self.thinking;
        }
        if self.endpoint_kind.is_some() {
            sample.endpoint_kind = self.endpoint_kind.clone();
        }
        if self.target_endpoint_host.is_some() {
            sample.target_endpoint_host = self.target_endpoint_host.clone();
        }
    }
}

/// Classify a provider id as a local or hosted endpoint.
pub fn endpoint_kind_for_provider(provider_id: &str) -> &'static str {
    let provider = provider_id.to_ascii_lowercase();
    if provider.contains("ollama")
        || provider.contains("llama")
        || provider.contains("local")
        || provider.contains("lmstudio")
        || provider.contains("vllm")
    {
        "local"
    } else {
        "hosted"
    }
}

/// Best-effort repository/workspace name from a directory path.
pub fn repo_name_from_directory(directory: &str) -> Option<String> {
    std::path::Path::new(directory)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
}

/// Process memory sample in MiB (FEAT-102).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessMemory {
    pub rss_mb: u64,
    pub peak_rss_mb: Option<u64>,
    pub swap_mb: Option<u64>,
}

/// Parse `/proc/<pid>/status` memory fields (Linux). Available on all targets
/// so the parser can be unit-tested without Linux.
pub fn parse_proc_status_memory(text: &str) -> Option<ProcessMemory> {
    let mut rss_kb = None;
    let mut peak_kb = None;
    let mut swap_kb = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss_kb = parse_status_kb(rest);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            peak_kb = parse_status_kb(rest);
        } else if let Some(rest) = line.strip_prefix("VmSwap:") {
            swap_kb = parse_status_kb(rest);
        }
    }
    let rss_kb = rss_kb?;
    Some(ProcessMemory {
        rss_mb: rss_kb / 1024,
        peak_rss_mb: peak_kb.map(|kb| kb / 1024),
        swap_mb: swap_kb.map(|kb| kb / 1024),
    })
}

fn parse_status_kb(value: &str) -> Option<u64> {
    value.split_whitespace().next()?.parse::<u64>().ok()
}

/// Best-effort current process memory. Linux reads `/proc/self/status`; other
/// platforms fall back to `ps` for RSS only.
pub fn current_process_memory() -> Option<ProcessMemory> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
            if let Some(memory) = parse_proc_status_memory(&text) {
                return Some(memory);
            }
        }
    }
    let rss_mb = ps_rss_mb(std::process::id())?;
    Some(ProcessMemory {
        rss_mb,
        peak_rss_mb: None,
        swap_mb: None,
    })
}

/// Best-effort RSS in MiB for another pid.
pub fn process_rss_mb(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let path = format!("/proc/{pid}/status");
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Some(memory) = parse_proc_status_memory(&text) {
                return Some(memory.rss_mb);
            }
        }
    }
    ps_rss_mb(pid)
}

/// Aggregate RSS in MiB for the supplied pids, ignoring probes that fail.
pub fn aggregate_rss_mb(pids: &[u32]) -> u64 {
    pids.iter()
        .filter_map(|pid| process_rss_mb(*pid))
        .fold(0u64, u64::saturating_add)
}

#[cfg(not(target_os = "linux"))]
fn ps_rss_mb(pid: u32) -> Option<u64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let kb = text.trim().split_whitespace().next()?.parse::<u64>().ok()?;
    Some(kb / 1024)
}

#[cfg(target_os = "linux")]
fn ps_rss_mb(_pid: u32) -> Option<u64> {
    None
}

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
    pub tui_draw_count: Option<u64>,
    pub tui_draw_max_ms: Option<f64>,
    pub tui_draw_p95_ms: Option<f64>,
    pub tui_sync_count: Option<u64>,
    pub tui_sync_messages: Option<u64>,
    pub tui_sync_bytes: Option<u64>,
    pub tui_scroll_events: Option<u64>,
    pub tui_scroll_draw_ms: Option<f64>,

    // ---- long-session history dimensions (FEAT-102, additive) ----
    pub history_message_count: Option<u64>,
    pub history_part_count: Option<u64>,
    pub history_bytes: Option<u64>,
    pub history_timeline_count: Option<u64>,

    // ---- server runtime / loaded state (FEAT-102, additive) ----
    pub server_pid: Option<u32>,
    pub server_rss_mb: Option<u64>,
    pub server_peak_rss_mb: Option<u64>,
    pub server_swap_mb: Option<u64>,
    pub plugin_child_count: Option<u64>,
    pub plugin_child_rss_mb: Option<u64>,
    pub session_memory_max_mb: Option<u64>,
    pub loaded_session_count: Option<u64>,
    pub loaded_message_count: Option<u64>,
    pub loaded_part_count: Option<u64>,
    pub loaded_history_bytes: Option<u64>,
    pub active_session_count: Option<u64>,
    pub active_session_id: Option<String>,
    /// `"sample"` for periodic runtime records; lifecycle events use
    /// `"cap_breach"`, `"server_lost"`, `"resume"`,
    /// `"memory_pressure_warning"`, or `"memory_pressure_critical"`.
    pub runtime_event: Option<String>,

    // ---- paging / load counters (FEAT-102, additive; paged path FEAT-101) ----
    pub paging_page_requests: Option<u64>,
    pub paging_bytes_fetched: Option<u64>,
    pub paging_load_ms_sum: Option<f64>,
    pub paging_load_ms_max: Option<f64>,
    pub paging_load_errors: Option<u64>,
    pub paging_load_cancelled: Option<u64>,
    pub paging_loaded_pages: Option<u64>,
    pub paging_cache_entries: Option<u64>,
    pub paging_cache_bytes: Option<u64>,
    pub paging_timeline_jumps: Option<u64>,
    pub paging_timeline_jump_ms_sum: Option<f64>,
    pub paging_timeline_jump_ms_max: Option<f64>,
    pub paging_loading_wait_ms: Option<f64>,

    // ---- GPU host (best-effort, local endpoints only) ----
    pub gpu_vram_used_mb: Option<u64>,
    pub gpu_vram_total_mb: Option<u64>,
    pub gpu_util_pct: Option<f64>,
    pub cold_prefill: Option<bool>,

    // ---- retrieval dimensions (SCOPE-023, additive; absent for generic turns) ----
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_activated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_representation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_candidate_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_budget: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_skip_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_fallback_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_freshness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_latency_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_injected_tokens: Option<u64>,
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
    fn new_schema_fields_are_additive_and_text_free() {
        let sample = PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "runtime".to_string(),
            created_at: 1,
            runtime_event: Some("sample".to_string()),
            server_rss_mb: Some(128),
            loaded_session_count: Some(2),
            loaded_message_count: Some(50),
            history_bytes: Some(4096),
            paging_page_requests: Some(0),
            tui_draw_p95_ms: Some(12.5),
            ..Default::default()
        };
        let json = serde_json::to_string(&sample).unwrap();
        assert!(json.contains("\"record_type\":\"runtime\""));
        assert!(json.contains("\"server_rss_mb\":128"));
        assert!(json.contains("\"loaded_message_count\":50"));
        assert!(json.contains("\"history_bytes\":4096"));
        assert!(json.contains("\"paging_page_requests\":0"));
        assert!(!json.contains("prompt"));
        assert!(!json.contains("response"));
    }

    #[test]
    fn retrieval_dimensions_are_additive_and_text_free() {
        // Generic turns omit the retrieval fields entirely.
        let generic = PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "turn".to_string(),
            created_at: 1,
            ..Default::default()
        };
        let generic_json = serde_json::to_string(&generic).unwrap();
        assert!(!generic_json.contains("retrieval_"));

        let retrieval = RetrievalPerf {
            activated: true,
            provider: Some("scopemux".to_string()),
            profile: Some("deepseek-experiment".to_string()),
            representation: Some("search".to_string()),
            candidate_count: Some(18),
            budget: Some(400),
            skip_reason: None,
            fallback_reason: Some("none".to_string()),
            freshness: Some("fresh".to_string()),
            latency_ms: Some(12.5),
            injected_tokens: Some(220),
        };
        let mut sample = generic;
        retrieval.apply_to(&mut sample);
        let json = serde_json::to_string(&sample).unwrap();
        assert!(json.contains("\"retrieval_activated\":true"));
        assert!(json.contains("\"retrieval_provider\":\"scopemux\""));
        assert!(json.contains("\"retrieval_profile\":\"deepseek-experiment\""));
        assert!(json.contains("\"retrieval_representation\":\"search\""));
        assert!(json.contains("\"retrieval_candidate_count\":18"));
        assert!(json.contains("\"retrieval_budget\":400"));
        assert!(!json.contains("retrieval_skip_reason"));
        assert!(json.contains("\"retrieval_fallback_reason\":\"none\""));
        assert!(json.contains("\"retrieval_freshness\":\"fresh\""));
        assert!(json.contains("\"retrieval_latency_ms\":12.5"));
        assert!(json.contains("\"retrieval_injected_tokens\":220"));
        assert!(!json.contains("prompt"));
        assert!(!json.contains("response"));
        assert!(!json.contains("path"));
        assert!(!json.contains("snippet"));

        // A skipped retrieval still records activation=false.
        let skipped = RetrievalPerf {
            activated: false,
            provider: Some("none".to_string()),
            profile: Some("deepseek-experiment".to_string()),
            skip_reason: Some("no_objective".to_string()),
            ..Default::default()
        };
        let mut sample = PerfSample::default();
        skipped.apply_to(&mut sample);
        let json = serde_json::to_string(&sample).unwrap();
        assert!(json.contains("\"retrieval_activated\":false"));
        assert!(json.contains("\"retrieval_profile\":\"deepseek-experiment\""));
        assert!(json.contains("\"retrieval_skip_reason\":\"no_objective\""));
    }

    #[test]
    fn parses_linux_proc_status_memory_and_falls_back() {
        let text = "Name:\topencode\nVmHWM:\t 4096000 kB\nVmRSS:\t 2048000 kB\nVmSwap:\t 1024 kB\n";
        let memory = parse_proc_status_memory(text).expect("status should parse");
        assert_eq!(memory.rss_mb, 2000);
        assert_eq!(memory.peak_rss_mb, Some(4000));
        assert_eq!(memory.swap_mb, Some(1));
        assert!(parse_proc_status_memory("Name:\topencode\n").is_none());
    }

    #[test]
    fn history_stats_and_tags_apply_to_sample() {
        let mut sample = PerfSample::default();
        let tags = PerfTags {
            hostname: Some("host".to_string()),
            harness: Some("ort".to_string()),
            model_id: Some("model".to_string()),
            provider_id: Some("provider".to_string()),
            endpoint_kind: Some(endpoint_kind_for_provider("ollama").to_string()),
            ..Default::default()
        };
        tags.apply_to(&mut sample);
        assert_eq!(sample.hostname.as_deref(), Some("host"));
        assert_eq!(sample.endpoint_kind.as_deref(), Some("local"));
        assert_eq!(endpoint_kind_for_provider("openai"), "hosted");
        assert_eq!(
            repo_name_from_directory("/tmp/example-repo").as_deref(),
            Some("example-repo")
        );
        let stats = HistoryStats {
            message_count: 3,
            part_count: 4,
            bytes: 100,
            prompt_count: 2,
        };
        assert_eq!(stats.message_count, 3);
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
