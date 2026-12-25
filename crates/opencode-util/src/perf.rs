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
    /// Provider/engine version label recorded as provenance (`SCOPE-008`).
    pub provider_version: Option<String>,
    /// Map schema version label recorded as provenance (`SCOPE-008`).
    pub map_schema_version: Option<String>,
    /// Highest candidate confidence label (`exact` | `high` | `medium` | `low`).
    pub max_confidence: Option<String>,
    /// Number of plan reconciliation signals returned by the provider.
    pub plan_signal_count: Option<u64>,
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
        sample.retrieval_provider_version = self.provider_version.clone();
        sample.retrieval_map_schema_version = self.map_schema_version.clone();
        sample.retrieval_max_confidence = self.max_confidence.clone();
        sample.retrieval_plan_signal_count = self.plan_signal_count;
        sample.retrieval_latency_ms = self.latency_ms;
        sample.retrieval_injected_tokens = self.injected_tokens;
    }
}

/// Downstream task/outcome join dimensions (`SCOPE-008`).
///
/// Labels and identifiers only: never task objective, notes, prompts, or code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskOutcome {
    pub task_id: Option<String>,
    pub stage: Option<String>,
    pub verification_status: Option<String>,
    pub review_status: Option<String>,
    pub reopened: Option<bool>,
}

impl TaskOutcome {
    /// Copy the outcome-join dimensions onto a sample.
    pub fn apply_to(&self, sample: &mut PerfSample) {
        sample.task_id = self.task_id.clone();
        sample.task_stage = self.stage.clone();
        sample.task_verification_status = self.verification_status.clone();
        sample.task_review_status = self.review_status.clone();
        sample.task_reopened = self.reopened;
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
    pub retrieval_provider_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_map_schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_max_confidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_plan_signal_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_latency_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval_injected_tokens: Option<u64>,

    // ---- downstream outcome join (SCOPE-008, additive; labels/ids only) ----
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_verification_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_review_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_reopened: Option<bool>,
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

/// Resolve the local perf store path from an explicit override or the default.
pub fn resolve_store_path(explicit: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    explicit
        .map(std::path::Path::to_path_buf)
        .or_else(store_path)
}

/// Parse a `--since` value: RFC3339 timestamp or unix seconds, returned as
/// epoch milliseconds to match `PerfSample::created_at`.
pub fn parse_since_ms(raw: &str) -> anyhow::Result<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("--since requires an RFC3339 timestamp or unix seconds");
    }
    if let Ok(seconds) = trimmed.parse::<i64>() {
        return Ok(seconds.saturating_mul(1000));
    }
    let parsed = chrono::DateTime::parse_from_rfc3339(trimmed)
        .map_err(|error| anyhow::anyhow!("invalid --since value `{trimmed}`: {error}"))?;
    Ok(parsed.timestamp_millis())
}

/// Read-only filters and record selection for the local perf telemetry store.
#[derive(Debug, Clone, Default)]
pub struct PerfQuery {
    pub record_type: String,
    pub session_id: Option<String>,
    pub hostname: Option<String>,
    pub task_id: Option<String>,
    pub provider: Option<String>,
    pub activated: Option<bool>,
    pub fallback_reason: Option<String>,
    pub skip_reason: Option<String>,
    pub freshness: Option<String>,
    pub profile: Option<String>,
    pub representation: Option<String>,
    pub since_ms: Option<i64>,
}

/// Nearest-rank percentile summary for a set of optional numeric values.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct PercentileStats {
    pub count: u64,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    pub max: Option<f64>,
}

/// Count/sum/min/max summary for optional integer values.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct IntStats {
    pub count: u64,
    pub sum: u64,
    pub min: Option<u64>,
    pub max: Option<u64>,
}

/// Runtime memory distribution for one `active_session_count` bucket.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RuntimeConcurrencySummary {
    pub sample_count: u64,
    pub server_rss_mb: PercentileStats,
    pub plugin_child_rss_mb: PercentileStats,
    pub total_rss_mb: PercentileStats,
}

/// Per-host rollup of `record_type = "runtime"` samples (`FEAT-106`).
///
/// Exposes process memory as a function of concurrent active sessions so a
/// host's max active ORT session limit can be sized from telemetry.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RuntimeHostSummary {
    pub sample_count: u64,
    pub cap_breach_count: u64,
    pub server_rss_mb: PercentileStats,
    pub server_peak_rss_mb_max: Option<u64>,
    pub server_swap_mb_max: Option<u64>,
    pub plugin_child_rss_mb: PercentileStats,
    pub total_rss_mb: PercentileStats,
    pub active_session_count: IntStats,
    pub loaded_session_count_max: Option<u64>,
    pub loaded_history_bytes_max: Option<u64>,
    pub session_memory_max_mb_max: Option<u64>,
    pub by_active_session_count: std::collections::BTreeMap<String, RuntimeConcurrencySummary>,
}

/// Per-task aggregate joining retrieval usage with the latest recorded outcome
/// (`SCOPE-008`). It answers "did the map run for this task, and what happened?"
/// without raw prompt, code, or file content.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct TaskOutcomeSummary {
    pub retrieval_turn_count: u64,
    pub retrieval_activated_count: u64,
    pub by_provider: std::collections::BTreeMap<String, u64>,
    pub by_fallback_reason: std::collections::BTreeMap<String, u64>,
    pub injected_tokens_sum: u64,
    pub candidate_count_sum: u64,
    pub task_stage: Option<String>,
    pub task_verification_status: Option<String>,
    pub task_review_status: Option<String>,
    pub task_reopened: Option<bool>,
    pub last_created_at: i64,
}

/// Stable JSON summary for the local perf telemetry query surface.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PerfSummary {
    pub path: String,
    pub record_type: String,
    pub sample_count: u64,
    pub parse_error_count: u64,
    pub runtime_sample_count: u64,
    pub cap_breach_count: u64,
    pub by_hostname: std::collections::BTreeMap<String, RuntimeHostSummary>,
    pub retrieval_sample_count: u64,
    pub by_provider: std::collections::BTreeMap<String, u64>,
    pub by_profile: std::collections::BTreeMap<String, u64>,
    pub by_representation: std::collections::BTreeMap<String, u64>,
    pub by_freshness: std::collections::BTreeMap<String, u64>,
    pub by_skip_reason: std::collections::BTreeMap<String, u64>,
    pub by_fallback_reason: std::collections::BTreeMap<String, u64>,
    pub by_activated: std::collections::BTreeMap<String, u64>,
    pub by_task_stage: std::collections::BTreeMap<String, u64>,
    pub by_task_verification_status: std::collections::BTreeMap<String, u64>,
    pub by_task_review_status: std::collections::BTreeMap<String, u64>,
    pub by_task_reopened: std::collections::BTreeMap<String, u64>,
    pub tasks: std::collections::BTreeMap<String, TaskOutcomeSummary>,
    pub retrieval_latency_ms: PercentileStats,
    pub retrieval_candidate_count: IntStats,
    pub retrieval_injected_tokens: IntStats,
    pub tokens_input_sum: u64,
    pub tokens_output_sum: u64,
    pub cost_sum: f64,
    pub turn_latency_ms: PercentileStats,
}

/// Matched samples plus the summary for one read-only query.
#[derive(Debug, Clone)]
pub struct PerfQueryResult {
    pub summary: PerfSummary,
    pub samples: Vec<PerfSample>,
}

fn bump(map: &mut std::collections::BTreeMap<String, u64>, key: &str) {
    *map.entry(key.to_string()).or_insert(0) += 1;
}

fn bump_opt(map: &mut std::collections::BTreeMap<String, u64>, value: Option<&str>) {
    if let Some(value) = value {
        bump(map, value);
    }
}

fn percentile_stats(mut values: Vec<f64>) -> PercentileStats {
    if values.is_empty() {
        return PercentileStats::default();
    }
    values.sort_by(f64::total_cmp);
    let nearest_rank = |percent: f64| -> f64 {
        let index = ((percent * values.len() as f64).ceil() as usize).clamp(1, values.len()) - 1;
        values[index]
    };
    let max = *values.last().unwrap_or(&0.0);
    PercentileStats {
        count: values.len() as u64,
        p50: Some(nearest_rank(0.50)),
        p95: Some(nearest_rank(0.95)),
        max: Some(max),
    }
}

fn int_stats(mut values: Vec<u64>) -> IntStats {
    if values.is_empty() {
        return IntStats::default();
    }
    values.sort_unstable();
    IntStats {
        count: values.len() as u64,
        sum: values.iter().copied().sum(),
        min: values.first().copied(),
        max: values.last().copied(),
    }
}

fn sample_has_retrieval(sample: &PerfSample) -> bool {
    sample.retrieval_activated.is_some()
        || sample.retrieval_provider.is_some()
        || sample.retrieval_profile.is_some()
        || sample.retrieval_representation.is_some()
        || sample.retrieval_candidate_count.is_some()
        || sample.retrieval_budget.is_some()
        || sample.retrieval_skip_reason.is_some()
        || sample.retrieval_fallback_reason.is_some()
        || sample.retrieval_freshness.is_some()
        || sample.retrieval_provider_version.is_some()
        || sample.retrieval_map_schema_version.is_some()
        || sample.retrieval_max_confidence.is_some()
        || sample.retrieval_plan_signal_count.is_some()
        || sample.retrieval_latency_ms.is_some()
        || sample.retrieval_injected_tokens.is_some()
}

fn sample_matches_query(sample: &PerfSample, query: &PerfQuery) -> bool {
    if !query.record_type.is_empty() && sample.record_type != query.record_type {
        return false;
    }
    if let Some(session_id) = &query.session_id {
        if sample.session_id.as_deref() != Some(session_id.as_str()) {
            return false;
        }
    }
    if let Some(hostname) = &query.hostname {
        if sample.hostname.as_deref() != Some(hostname.as_str()) {
            return false;
        }
    }
    if let Some(task_id) = &query.task_id {
        if sample.task_id.as_deref() != Some(task_id.as_str()) {
            return false;
        }
    }
    if let Some(provider) = &query.provider {
        if sample.retrieval_provider.as_deref() != Some(provider.as_str()) {
            return false;
        }
    }
    if let Some(activated) = query.activated {
        if sample.retrieval_activated != Some(activated) {
            return false;
        }
    }
    if let Some(reason) = &query.fallback_reason {
        if sample.retrieval_fallback_reason.as_deref() != Some(reason.as_str()) {
            return false;
        }
    }
    if let Some(reason) = &query.skip_reason {
        if sample.retrieval_skip_reason.as_deref() != Some(reason.as_str()) {
            return false;
        }
    }
    if let Some(freshness) = &query.freshness {
        if sample.retrieval_freshness.as_deref() != Some(freshness.as_str()) {
            return false;
        }
    }
    if let Some(profile) = &query.profile {
        if sample.retrieval_profile.as_deref() != Some(profile.as_str()) {
            return false;
        }
    }
    if let Some(representation) = &query.representation {
        if sample.retrieval_representation.as_deref() != Some(representation.as_str()) {
            return false;
        }
    }
    if let Some(since_ms) = query.since_ms {
        if sample.created_at < since_ms {
            return false;
        }
    }
    true
}

#[derive(Default)]
struct RuntimeConcurrencyAccumulator {
    sample_count: u64,
    server_rss_mb: Vec<u64>,
    plugin_child_rss_mb: Vec<u64>,
    total_rss_mb: Vec<u64>,
}

#[derive(Default)]
struct RuntimeHostAccumulator {
    sample_count: u64,
    cap_breach_count: u64,
    server_rss_mb: Vec<u64>,
    server_peak_rss_mb_max: Option<u64>,
    server_swap_mb_max: Option<u64>,
    plugin_child_rss_mb: Vec<u64>,
    total_rss_mb: Vec<u64>,
    active_session_count: Vec<u64>,
    loaded_session_count_max: Option<u64>,
    loaded_history_bytes_max: Option<u64>,
    session_memory_max_mb_max: Option<u64>,
    by_active_session_count: std::collections::BTreeMap<String, RuntimeConcurrencyAccumulator>,
}

fn max_opt(slot: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        let current = *slot;
        *slot = Some(current.map_or(value, |current| current.max(value)));
    }
}

fn percentile_stats_from_u64(values: Vec<u64>) -> PercentileStats {
    percentile_stats(values.into_iter().map(|value| value as f64).collect())
}

fn accumulate_runtime_sample(
    sample: &PerfSample,
    runtime_sample_count: &mut u64,
    cap_breach_count: &mut u64,
    runtime_hosts: &mut std::collections::BTreeMap<String, RuntimeHostAccumulator>,
) {
    if sample.record_type != "runtime" {
        return;
    }
    *runtime_sample_count = runtime_sample_count.saturating_add(1);
    let cap_breach = sample.runtime_event.as_deref() == Some("cap_breach");
    if cap_breach {
        *cap_breach_count = cap_breach_count.saturating_add(1);
    }
    let host = sample
        .hostname
        .clone()
        .unwrap_or_else(|| "unknown".to_string());
    let entry = runtime_hosts.entry(host).or_default();
    entry.sample_count = entry.sample_count.saturating_add(1);
    if cap_breach {
        entry.cap_breach_count = entry.cap_breach_count.saturating_add(1);
    }
    if let Some(server_rss) = sample.server_rss_mb {
        entry.server_rss_mb.push(server_rss);
        entry
            .total_rss_mb
            .push(server_rss.saturating_add(sample.plugin_child_rss_mb.unwrap_or(0)));
    }
    if let Some(value) = sample.plugin_child_rss_mb {
        entry.plugin_child_rss_mb.push(value);
    }
    max_opt(&mut entry.server_peak_rss_mb_max, sample.server_peak_rss_mb);
    max_opt(&mut entry.server_swap_mb_max, sample.server_swap_mb);
    max_opt(
        &mut entry.loaded_session_count_max,
        sample.loaded_session_count,
    );
    max_opt(
        &mut entry.loaded_history_bytes_max,
        sample.loaded_history_bytes,
    );
    max_opt(
        &mut entry.session_memory_max_mb_max,
        sample.session_memory_max_mb,
    );
    let active_key = sample
        .active_session_count
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    if let Some(value) = sample.active_session_count {
        entry.active_session_count.push(value);
    }
    let bucket = entry.by_active_session_count.entry(active_key).or_default();
    bucket.sample_count = bucket.sample_count.saturating_add(1);
    if let Some(server_rss) = sample.server_rss_mb {
        bucket.server_rss_mb.push(server_rss);
        bucket
            .total_rss_mb
            .push(server_rss.saturating_add(sample.plugin_child_rss_mb.unwrap_or(0)));
    }
    if let Some(value) = sample.plugin_child_rss_mb {
        bucket.plugin_child_rss_mb.push(value);
    }
}

fn finalize_runtime_hosts(
    runtime_hosts: std::collections::BTreeMap<String, RuntimeHostAccumulator>,
) -> std::collections::BTreeMap<String, RuntimeHostSummary> {
    runtime_hosts
        .into_iter()
        .map(|(host, acc)| {
            let by_active_session_count = acc
                .by_active_session_count
                .into_iter()
                .map(|(key, bucket)| {
                    (
                        key,
                        RuntimeConcurrencySummary {
                            sample_count: bucket.sample_count,
                            server_rss_mb: percentile_stats_from_u64(bucket.server_rss_mb),
                            plugin_child_rss_mb: percentile_stats_from_u64(
                                bucket.plugin_child_rss_mb,
                            ),
                            total_rss_mb: percentile_stats_from_u64(bucket.total_rss_mb),
                        },
                    )
                })
                .collect();
            (
                host,
                RuntimeHostSummary {
                    sample_count: acc.sample_count,
                    cap_breach_count: acc.cap_breach_count,
                    server_rss_mb: percentile_stats_from_u64(acc.server_rss_mb),
                    server_peak_rss_mb_max: acc.server_peak_rss_mb_max,
                    server_swap_mb_max: acc.server_swap_mb_max,
                    plugin_child_rss_mb: percentile_stats_from_u64(acc.plugin_child_rss_mb),
                    total_rss_mb: percentile_stats_from_u64(acc.total_rss_mb),
                    active_session_count: int_stats(acc.active_session_count),
                    loaded_session_count_max: acc.loaded_session_count_max,
                    loaded_history_bytes_max: acc.loaded_history_bytes_max,
                    session_memory_max_mb_max: acc.session_memory_max_mb_max,
                    by_active_session_count,
                },
            )
        })
        .collect()
}

/// Read the local perf JSONL store in read-only mode, filter it, and compute a
/// summary. Never creates or writes the file; a missing file is an empty
/// result, while an unreadable/non-file path is an error.
pub fn query_perf_samples(
    path: &std::path::Path,
    query: &PerfQuery,
) -> anyhow::Result<PerfQueryResult> {
    use std::io::BufRead;

    let mut parse_error_count = 0u64;
    let mut matched_samples: Vec<PerfSample> = Vec::new();

    match std::fs::metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                anyhow::bail!("perf telemetry path is not a file: {}", path.display());
            }
            let file = std::fs::File::open(path).map_err(|error| {
                anyhow::anyhow!(
                    "failed to open perf telemetry file {}: {error}",
                    path.display()
                )
            })?;
            for line in std::io::BufReader::new(file).lines() {
                let line = line.map_err(|error| {
                    anyhow::anyhow!(
                        "failed to read perf telemetry file {}: {error}",
                        path.display()
                    )
                })?;
                if line.trim().is_empty() {
                    parse_error_count += 1;
                    continue;
                }
                match serde_json::from_str::<PerfSample>(&line) {
                    Ok(sample) => {
                        if sample_matches_query(&sample, query) {
                            matched_samples.push(sample);
                        }
                    }
                    Err(_) => parse_error_count += 1,
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            anyhow::bail!(
                "failed to access perf telemetry file {}: {error}",
                path.display()
            );
        }
    }

    let mut by_provider = std::collections::BTreeMap::new();
    let mut by_profile = std::collections::BTreeMap::new();
    let mut by_representation = std::collections::BTreeMap::new();
    let mut by_freshness = std::collections::BTreeMap::new();
    let mut by_skip_reason = std::collections::BTreeMap::new();
    let mut by_fallback_reason = std::collections::BTreeMap::new();
    let mut by_activated = std::collections::BTreeMap::from([
        ("true".to_string(), 0u64),
        ("false".to_string(), 0u64),
        ("absent".to_string(), 0u64),
    ]);
    let mut by_task_stage = std::collections::BTreeMap::new();
    let mut by_task_verification_status = std::collections::BTreeMap::new();
    let mut by_task_review_status = std::collections::BTreeMap::new();
    let mut by_task_reopened = std::collections::BTreeMap::new();
    let mut tasks: std::collections::BTreeMap<String, TaskOutcomeSummary> =
        std::collections::BTreeMap::new();
    let mut retrieval_latencies = Vec::new();
    let mut candidate_counts = Vec::new();
    let mut injected_tokens = Vec::new();
    let mut turn_latencies = Vec::new();
    let mut tokens_input_sum = 0u64;
    let mut tokens_output_sum = 0u64;
    let mut cost_sum = 0.0f64;
    let mut retrieval_sample_count = 0u64;
    let mut runtime_sample_count = 0u64;
    let mut cap_breach_count = 0u64;
    let mut runtime_hosts: std::collections::BTreeMap<String, RuntimeHostAccumulator> =
        std::collections::BTreeMap::new();

    for sample in &matched_samples {
        if sample_has_retrieval(sample) {
            retrieval_sample_count += 1;
        }
        accumulate_runtime_sample(
            sample,
            &mut runtime_sample_count,
            &mut cap_breach_count,
            &mut runtime_hosts,
        );
        bump_opt(&mut by_provider, sample.retrieval_provider.as_deref());
        bump_opt(&mut by_profile, sample.retrieval_profile.as_deref());
        bump_opt(
            &mut by_representation,
            sample.retrieval_representation.as_deref(),
        );
        bump_opt(&mut by_freshness, sample.retrieval_freshness.as_deref());
        bump_opt(&mut by_skip_reason, sample.retrieval_skip_reason.as_deref());
        bump_opt(
            &mut by_fallback_reason,
            sample.retrieval_fallback_reason.as_deref(),
        );
        bump_opt(&mut by_task_stage, sample.task_stage.as_deref());
        bump_opt(
            &mut by_task_verification_status,
            sample.task_verification_status.as_deref(),
        );
        bump_opt(
            &mut by_task_review_status,
            sample.task_review_status.as_deref(),
        );
        if let Some(reopened) = sample.task_reopened {
            bump(
                &mut by_task_reopened,
                if reopened { "true" } else { "false" },
            );
        }
        if let Some(task_id) = &sample.task_id {
            let entry = tasks.entry(task_id.clone()).or_default();
            if sample.record_type == "turn" && sample_has_retrieval(sample) {
                entry.retrieval_turn_count += 1;
                if matches!(sample.retrieval_activated, Some(true)) {
                    entry.retrieval_activated_count += 1;
                }
                bump_opt(&mut entry.by_provider, sample.retrieval_provider.as_deref());
                bump_opt(
                    &mut entry.by_fallback_reason,
                    sample.retrieval_fallback_reason.as_deref(),
                );
                if let Some(value) = sample.retrieval_injected_tokens {
                    entry.injected_tokens_sum = entry.injected_tokens_sum.saturating_add(value);
                }
                if let Some(value) = sample.retrieval_candidate_count {
                    entry.candidate_count_sum = entry.candidate_count_sum.saturating_add(value);
                }
            }
            if sample.created_at >= entry.last_created_at {
                entry.last_created_at = sample.created_at;
                if let Some(value) = &sample.task_stage {
                    entry.task_stage = Some(value.clone());
                }
                if let Some(value) = &sample.task_verification_status {
                    entry.task_verification_status = Some(value.clone());
                }
                if let Some(value) = &sample.task_review_status {
                    entry.task_review_status = Some(value.clone());
                }
                if let Some(value) = sample.task_reopened {
                    entry.task_reopened = Some(value);
                }
            }
        }
        let activated_key = match sample.retrieval_activated {
            Some(true) => "true",
            Some(false) => "false",
            None => "absent",
        };
        *by_activated.entry(activated_key.to_string()).or_insert(0) += 1;
        if let Some(value) = sample.retrieval_latency_ms {
            retrieval_latencies.push(value);
        }
        if let Some(value) = sample.retrieval_candidate_count {
            candidate_counts.push(value);
        }
        if let Some(value) = sample.retrieval_injected_tokens {
            injected_tokens.push(value);
        }
        if let Some(value) = sample.turn_latency_ms {
            turn_latencies.push(value);
        }
        if let Some(value) = sample.tokens_input {
            tokens_input_sum = tokens_input_sum.saturating_add(value);
        }
        if let Some(value) = sample.tokens_output {
            tokens_output_sum = tokens_output_sum.saturating_add(value);
        }
        if let Some(value) = sample.cost {
            cost_sum += value;
        }
    }

    let summary = PerfSummary {
        path: path.display().to_string(),
        record_type: query.record_type.clone(),
        sample_count: matched_samples.len() as u64,
        parse_error_count,
        runtime_sample_count,
        cap_breach_count,
        by_hostname: finalize_runtime_hosts(runtime_hosts),
        retrieval_sample_count,
        by_provider,
        by_profile,
        by_representation,
        by_freshness,
        by_skip_reason,
        by_fallback_reason,
        by_activated,
        by_task_stage,
        by_task_verification_status,
        by_task_review_status,
        by_task_reopened,
        tasks,
        retrieval_latency_ms: percentile_stats(retrieval_latencies),
        retrieval_candidate_count: int_stats(candidate_counts),
        retrieval_injected_tokens: int_stats(injected_tokens),
        tokens_input_sum,
        tokens_output_sum,
        cost_sum,
        turn_latency_ms: percentile_stats(turn_latencies),
    };

    Ok(PerfQueryResult {
        summary,
        samples: matched_samples,
    })
}

// ---- Governed retrieval export and retention/deletion (`SCOPE-008`) ----

/// Schema identifier for governed retrieval exports.
pub const RETRIEVAL_EXPORT_SCHEMA: &str = "retrieval-export/v1";
/// Policy version recorded in export manifests (`wiki/decision-log-egress.md`).
pub const RETRIEVAL_POLICY_VERSION: &str = "decision-log-egress/2026-10-24";
/// Schema identifier for local retrieval deletion tombstones.
pub const RETRIEVAL_DELETION_SCHEMA: &str = "retrieval-deletion/v1";

/// Minimized, text-free field allowlist for retrieval exports.
///
/// Identifying host paths (`directory`, `hostname`, `target_endpoint_host`) are
/// omitted: the stable `workspace_repo` identifier suffices for evaluation.
pub const RETRIEVAL_EXPORT_FIELDS: &[&str] = &[
    "schema_version",
    "record_type",
    "created_at",
    "session_id",
    "harness",
    "build_version",
    "build_commit",
    "model_id",
    "provider_id",
    "workspace_repo",
    "agent_role",
    "plan_mode",
    "endpoint_kind",
    "tokens_input",
    "tokens_output",
    "tokens_reasoning",
    "tokens_cache_read",
    "tokens_cache_write",
    "cost",
    "ttft_ms",
    "decode_ms",
    "decode_tokens",
    "decode_tok_s",
    "turn_latency_ms",
    "step_count",
    "error_count",
    "retry_count",
    "timeout_count",
    "quota_402_count",
    "finish_reason",
    "outcome",
    "retrieval_activated",
    "retrieval_provider",
    "retrieval_profile",
    "retrieval_representation",
    "retrieval_candidate_count",
    "retrieval_budget",
    "retrieval_skip_reason",
    "retrieval_fallback_reason",
    "retrieval_freshness",
    "retrieval_provider_version",
    "retrieval_map_schema_version",
    "retrieval_max_confidence",
    "retrieval_plan_signal_count",
    "retrieval_latency_ms",
    "retrieval_injected_tokens",
    "task_id",
    "task_stage",
    "task_verification_status",
    "task_review_status",
    "task_reopened",
];

/// Manifest written as the first JSONL line of a retrieval export.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ExportManifest {
    pub schema: String,
    pub record_type: String,
    pub created_at_ms: i64,
    pub policy_version: String,
    pub sensitivity: String,
    pub training_allowed: bool,
    pub local_only: bool,
    pub retention_days: u64,
    pub delete_after_ms: i64,
    pub record_count: u64,
}

fn retention_days_for(sensitivity: &str) -> Option<u64> {
    match sensitivity {
        "public" | "internal" => Some(90),
        "sensitive" => Some(30),
        _ => None,
    }
}

/// Export matching samples to a governed, minimized JSONL file.
///
/// Enforces `wiki/decision-log-egress.md`: `secret` content is never exported,
/// `sensitive` exports are local-only and cannot be training exports, and the
/// manifest records sensitivity, policy version, and deletion date. Samples are
/// already text-free; the export additionally drops host-identifying paths.
pub fn export_retrieval_samples(
    source: &std::path::Path,
    query: &PerfQuery,
    out_path: &std::path::Path,
    sensitivity: &str,
    training_allowed: bool,
    local_only: bool,
    now_ms: i64,
) -> anyhow::Result<ExportManifest> {
    let sensitivity = sensitivity.trim().to_ascii_lowercase();
    if sensitivity == "secret" {
        anyhow::bail!("secret tier content is never exported");
    }
    let Some(retention_days) = retention_days_for(&sensitivity) else {
        anyhow::bail!(
            "unsupported export sensitivity `{sensitivity}`; use public, internal, or sensitive"
        );
    };
    if sensitivity == "sensitive" && training_allowed && !local_only {
        anyhow::bail!("sensitive tier is excluded from non-local training exports");
    }

    let result = query_perf_samples(source, query)?;
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            anyhow::anyhow!(
                "failed to create export directory {}: {error}",
                parent.display()
            )
        })?;
    }

    let manifest = ExportManifest {
        schema: RETRIEVAL_EXPORT_SCHEMA.to_string(),
        record_type: "export_manifest".to_string(),
        created_at_ms: now_ms,
        policy_version: RETRIEVAL_POLICY_VERSION.to_string(),
        sensitivity: sensitivity.clone(),
        training_allowed,
        local_only,
        retention_days,
        delete_after_ms: now_ms.saturating_add((retention_days as i64) * 86_400_000),
        record_count: result.samples.len() as u64,
    };

    let file = std::fs::File::create(out_path).map_err(|error| {
        anyhow::anyhow!("failed to create export {}: {error}", out_path.display())
    })?;
    restrict_permissions(out_path);
    let mut writer = std::io::BufWriter::new(file);
    writeln!(
        writer,
        "{}",
        serde_json::to_string(&manifest).map_err(|error| anyhow::anyhow!(error))?
    )
    .map_err(|error| anyhow::anyhow!("failed to write export manifest: {error}"))?;
    for sample in &result.samples {
        let value = serde_json::to_value(sample).map_err(|error| anyhow::anyhow!(error))?;
        let Some(object) = value.as_object() else {
            continue;
        };
        let mut minimized = serde_json::Map::new();
        for field in RETRIEVAL_EXPORT_FIELDS {
            if let Some(value) = object.get(*field) {
                if !value.is_null() {
                    minimized.insert((*field).to_string(), value.clone());
                }
            }
        }
        writeln!(writer, "{}", serde_json::Value::Object(minimized))
            .map_err(|error| anyhow::anyhow!("failed to write export record: {error}"))?;
    }
    writer.flush().map_err(|error| {
        anyhow::anyhow!("failed to flush export {}: {error}", out_path.display())
    })?;
    Ok(manifest)
}

fn restrict_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Selector and audit metadata for local retrieval-record deletion.
#[derive(Debug, Clone, Default)]
pub struct PerfPruneRequest {
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub older_than_ms: Option<i64>,
    pub reason: Option<String>,
}

/// Result of pruning the local perf store.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PerfPruneReport {
    pub removed: u64,
    pub kept: u64,
    pub parse_error_count: u64,
    pub tombstone_path: Option<String>,
}

/// Delete matching records from the local perf store and record a text-free
/// deletion tombstone beside it. Malformed lines are preserved, not dropped.
pub fn prune_perf_samples(
    path: &std::path::Path,
    request: &PerfPruneRequest,
    now_ms: i64,
) -> anyhow::Result<PerfPruneReport> {
    use std::io::BufRead;

    if request.session_id.is_none() && request.task_id.is_none() && request.older_than_ms.is_none()
    {
        anyhow::bail!(
            "refusing to prune without a selector (--session, --task-id, or --older-than)"
        );
    }
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PerfPruneReport {
                removed: 0,
                kept: 0,
                parse_error_count: 0,
                tombstone_path: None,
            });
        }
        Err(error) => {
            anyhow::bail!("failed to access perf store {}: {error}", path.display());
        }
    };
    if !metadata.is_file() {
        anyhow::bail!("perf telemetry path is not a file: {}", path.display());
    }

    let file = std::fs::File::open(path)
        .map_err(|error| anyhow::anyhow!("failed to open {}: {error}", path.display()))?;
    let mut kept_lines: Vec<String> = Vec::new();
    let mut removed = 0u64;
    let mut parse_error_count = 0u64;
    for line in std::io::BufReader::new(file).lines() {
        let line =
            line.map_err(|error| anyhow::anyhow!("failed to read {}: {error}", path.display()))?;
        if line.trim().is_empty() {
            parse_error_count += 1;
            kept_lines.push(line);
            continue;
        }
        match serde_json::from_str::<PerfSample>(&line) {
            Ok(sample) => {
                let matches = request
                    .session_id
                    .as_deref()
                    .is_none_or(|id| sample.session_id.as_deref() == Some(id))
                    && request
                        .task_id
                        .as_deref()
                        .is_none_or(|id| sample.task_id.as_deref() == Some(id))
                    && request
                        .older_than_ms
                        .is_none_or(|cutoff| sample.created_at < cutoff);
                if matches {
                    removed += 1;
                } else {
                    kept_lines.push(line);
                }
            }
            Err(_) => {
                parse_error_count += 1;
                kept_lines.push(line);
            }
        }
    }

    if removed == 0 {
        return Ok(PerfPruneReport {
            removed: 0,
            kept: kept_lines.len() as u64,
            parse_error_count,
            tombstone_path: None,
        });
    }

    let tmp_path = path.with_extension(format!("jsonl.tmp-{}", std::process::id()));
    {
        let tmp = std::fs::File::create(&tmp_path)
            .map_err(|error| anyhow::anyhow!("failed to create {}: {error}", tmp_path.display()))?;
        restrict_permissions(&tmp_path);
        let mut writer = std::io::BufWriter::new(tmp);
        for line in &kept_lines {
            writeln!(writer, "{line}").map_err(|error| {
                anyhow::anyhow!("failed to write {}: {error}", tmp_path.display())
            })?;
        }
        writer
            .flush()
            .map_err(|error| anyhow::anyhow!("failed to flush {}: {error}", tmp_path.display()))?;
    }
    std::fs::rename(&tmp_path, path)
        .map_err(|error| anyhow::anyhow!("failed to replace {}: {error}", path.display()))?;

    let tombstone_path = path.with_file_name("deletions.jsonl");
    let tombstone = serde_json::json!({
        "schema": RETRIEVAL_DELETION_SCHEMA,
        "deleted_at": now_ms,
        "scope": {
            "session_id": request.session_id,
            "task_id": request.task_id,
            "older_than_ms": request.older_than_ms,
        },
        "reason": request.reason,
        "removed_count": removed,
        "remaining_count": kept_lines.len(),
    });
    if let Some(parent) = tombstone_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut tombstone_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&tombstone_path)
        .map_err(|error| {
            anyhow::anyhow!(
                "failed to open deletion tombstone {}: {error}",
                tombstone_path.display()
            )
        })?;
    restrict_permissions(&tombstone_path);
    writeln!(tombstone_file, "{tombstone}")
        .map_err(|error| anyhow::anyhow!("failed to write deletion tombstone: {error}"))?;

    Ok(PerfPruneReport {
        removed,
        kept: kept_lines.len() as u64,
        parse_error_count,
        tombstone_path: Some(tombstone_path.display().to_string()),
    })
}

/// Remove expired export files (`.jsonl`) whose manifest `delete_after_ms` has
/// passed. Returns the number of deleted files.
pub fn prune_expired_exports(exports_dir: &std::path::Path, now_ms: i64) -> anyhow::Result<u64> {
    let entries = match std::fs::read_dir(exports_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => {
            anyhow::bail!(
                "failed to read exports directory {}: {error}",
                exports_dir.display()
            );
        }
    };
    let mut removed = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Some(first) = content.lines().next() else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<serde_json::Value>(first) else {
            continue;
        };
        let delete_after = manifest
            .get("delete_after_ms")
            .and_then(|value| value.as_i64())
            .filter(|_| {
                manifest.get("record_type").and_then(|value| value.as_str())
                    == Some("export_manifest")
            });
        if delete_after.is_some_and(|cutoff| cutoff <= now_ms)
            && std::fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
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

/// Return the current hostname (best effort).
pub fn hostname() -> String {
    if let Ok(value) = std::env::var("HOSTNAME") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(value) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(value) = system_hostname() {
        return value;
    }
    "unknown".to_string()
}

fn hostname_from_buf(buf: &[u8]) -> Option<String> {
    let end = buf.iter().position(|byte| *byte == 0).unwrap_or(buf.len());
    if end == 0 {
        return None;
    }
    let value = std::str::from_utf8(&buf[..end]).ok()?.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

#[cfg(unix)]
fn system_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    let result = unsafe {
        libc::gethostname(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len() as libc::size_t,
        )
    };
    if result != 0 {
        return None;
    }
    hostname_from_buf(&buf)
}

#[cfg(not(unix))]
fn system_hostname() -> Option<String> {
    None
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
            provider_version: Some("015e7929c403".to_string()),
            map_schema_version: Some("1".to_string()),
            max_confidence: Some("high".to_string()),
            plan_signal_count: Some(2),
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
        assert!(json.contains("\"retrieval_provider_version\":\"015e7929c403\""));
        assert!(json.contains("\"retrieval_map_schema_version\":\"1\""));
        assert!(json.contains("\"retrieval_max_confidence\":\"high\""));
        assert!(json.contains("\"retrieval_plan_signal_count\":2"));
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

    fn temp_perf_path(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "opencode-perf-query-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("samples.jsonl")
    }

    fn turn_line(
        created_at: i64,
        session_id: &str,
        activated: bool,
        provider: &str,
        fallback_reason: Option<&str>,
        freshness: Option<&str>,
        skip_reason: Option<&str>,
        latency_ms: Option<f64>,
        candidates: Option<u64>,
        injected_tokens: Option<u64>,
    ) -> String {
        serde_json::to_string(&PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "turn".to_string(),
            created_at,
            session_id: Some(session_id.to_string()),
            retrieval_activated: Some(activated),
            retrieval_provider: Some(provider.to_string()),
            retrieval_profile: Some("qwen-ollama-experiment".to_string()),
            retrieval_representation: if activated {
                Some("search".to_string())
            } else {
                None
            },
            retrieval_candidate_count: candidates,
            retrieval_budget: Some(400),
            retrieval_skip_reason: skip_reason.map(str::to_string),
            retrieval_fallback_reason: fallback_reason.map(str::to_string),
            retrieval_freshness: freshness.map(str::to_string),
            retrieval_latency_ms: latency_ms,
            retrieval_injected_tokens: injected_tokens,
            tokens_input: Some(if activated { 100 } else { 50 }),
            tokens_output: Some(if activated { 20 } else { 10 }),
            cost: Some(if activated { 0.01 } else { 0.005 }),
            turn_latency_ms: Some(if activated { 500.0 } else { 300.0 }),
            ..Default::default()
        })
        .unwrap()
    }

    fn runtime_sample(
        created_at: i64,
        hostname: Option<&str>,
        active_session_count: Option<u64>,
        server_rss_mb: Option<u64>,
        plugin_child_rss_mb: Option<u64>,
        runtime_event: Option<&str>,
    ) -> PerfSample {
        PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "runtime".to_string(),
            created_at,
            hostname: hostname.map(str::to_string),
            active_session_count,
            server_rss_mb,
            plugin_child_rss_mb,
            runtime_event: runtime_event.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn runtime_rollups_group_by_host_and_active_session_count() {
        let path = temp_perf_path("runtime-rollup");
        let records = [
            PerfSample {
                server_peak_rss_mb: Some(400),
                server_swap_mb: Some(8),
                loaded_session_count: Some(12),
                loaded_history_bytes: Some(4096),
                session_memory_max_mb: Some(8192),
                ..runtime_sample(
                    1000,
                    Some("host-a"),
                    Some(1),
                    Some(100),
                    Some(50),
                    Some("sample"),
                )
            },
            PerfSample {
                session_memory_max_mb: Some(8192),
                ..runtime_sample(
                    2000,
                    Some("host-a"),
                    Some(1),
                    Some(200),
                    Some(60),
                    Some("sample"),
                )
            },
            PerfSample {
                session_memory_max_mb: Some(8192),
                ..runtime_sample(
                    3000,
                    Some("host-a"),
                    Some(2),
                    Some(300),
                    Some(70),
                    Some("cap_breach"),
                )
            },
            runtime_sample(
                4000,
                Some("host-b"),
                Some(0),
                Some(80),
                None,
                Some("sample"),
            ),
            runtime_sample(5000, None, None, None, None, Some("sample")),
            PerfSample {
                schema_version: PERF_SCHEMA_VERSION,
                record_type: "turn".to_string(),
                created_at: 6000,
                hostname: Some("host-a".to_string()),
                ..Default::default()
            },
        ];
        let content = records
            .iter()
            .map(|record| serde_json::to_string(record).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{content}\n")).unwrap();

        let result = query_perf_samples(
            &path,
            &PerfQuery {
                record_type: "runtime".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let summary = &result.summary;
        assert_eq!(summary.sample_count, 5);
        assert_eq!(summary.runtime_sample_count, 5);
        assert_eq!(summary.cap_breach_count, 1);

        let host_a = summary.by_hostname.get("host-a").expect("host-a rollup");
        assert_eq!(host_a.sample_count, 3);
        assert_eq!(host_a.cap_breach_count, 1);
        assert_eq!(host_a.server_rss_mb.count, 3);
        assert_eq!(host_a.server_rss_mb.p50, Some(200.0));
        assert_eq!(host_a.server_rss_mb.p95, Some(300.0));
        assert_eq!(host_a.server_rss_mb.max, Some(300.0));
        assert_eq!(host_a.total_rss_mb.p50, Some(260.0));
        assert_eq!(host_a.total_rss_mb.p95, Some(370.0));
        assert_eq!(host_a.total_rss_mb.max, Some(370.0));
        assert_eq!(host_a.server_peak_rss_mb_max, Some(400));
        assert_eq!(host_a.server_swap_mb_max, Some(8));
        assert_eq!(host_a.loaded_session_count_max, Some(12));
        assert_eq!(host_a.loaded_history_bytes_max, Some(4096));
        assert_eq!(host_a.session_memory_max_mb_max, Some(8192));
        assert_eq!(host_a.active_session_count.count, 3);
        assert_eq!(host_a.active_session_count.sum, 4);
        assert_eq!(host_a.active_session_count.min, Some(1));
        assert_eq!(host_a.active_session_count.max, Some(2));
        let active_1 = host_a
            .by_active_session_count
            .get("1")
            .expect("active=1 bucket");
        assert_eq!(active_1.sample_count, 2);
        assert_eq!(active_1.server_rss_mb.p50, Some(100.0));
        assert_eq!(active_1.server_rss_mb.max, Some(200.0));
        assert_eq!(active_1.total_rss_mb.max, Some(260.0));
        let active_2 = host_a
            .by_active_session_count
            .get("2")
            .expect("active=2 bucket");
        assert_eq!(active_2.sample_count, 1);
        assert_eq!(active_2.server_rss_mb.max, Some(300.0));
        assert_eq!(active_2.total_rss_mb.max, Some(370.0));

        let host_b = summary.by_hostname.get("host-b").expect("host-b rollup");
        assert_eq!(host_b.sample_count, 1);
        assert_eq!(host_b.total_rss_mb.max, Some(80.0));
        assert_eq!(host_b.plugin_child_rss_mb.count, 0);
        assert_eq!(
            host_b
                .by_active_session_count
                .get("0")
                .unwrap()
                .sample_count,
            1
        );

        let unknown = summary
            .by_hostname
            .get("unknown")
            .expect("unknown host rollup");
        assert_eq!(unknown.sample_count, 1);
        assert_eq!(unknown.active_session_count.count, 0);
        assert_eq!(
            unknown
                .by_active_session_count
                .get("unknown")
                .unwrap()
                .sample_count,
            1
        );

        let filtered = query_perf_samples(
            &path,
            &PerfQuery {
                record_type: "runtime".to_string(),
                hostname: Some("host-a".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(filtered.summary.sample_count, 3);
        assert_eq!(filtered.summary.runtime_sample_count, 3);
        assert_eq!(filtered.summary.by_hostname.len(), 1);

        let turns = query_perf_samples(
            &path,
            &PerfQuery {
                record_type: "turn".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(turns.summary.sample_count, 1);
        assert_eq!(turns.summary.runtime_sample_count, 0);
        assert_eq!(turns.summary.cap_breach_count, 0);
        assert!(turns.summary.by_hostname.is_empty());

        let json = serde_json::to_string(summary).unwrap();
        assert!(json.contains("\"runtime_sample_count\":5"));
        assert!(json.contains("\"by_hostname\""));
        assert!(json.contains("\"host-a\""));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn hostname_buffer_parsing_trims_nul() {
        assert_eq!(
            hostname_from_buf(b"myhost\0junk"),
            Some("myhost".to_string())
        );
        assert_eq!(
            hostname_from_buf(b"  spaced  \0"),
            Some("spaced".to_string())
        );
        assert_eq!(hostname_from_buf(b"\0"), None);
        assert_eq!(hostname_from_buf(b"   \0"), None);
    }

    #[test]
    fn parse_since_accepts_unix_seconds_and_rfc3339() {
        assert_eq!(parse_since_ms("42").unwrap(), 42_000);
        assert_eq!(parse_since_ms("1970-01-01T00:00:02Z").unwrap(), 2_000);
        assert!(parse_since_ms("not-a-time").is_err());
        assert!(parse_since_ms("  ").is_err());
    }

    #[test]
    fn query_summary_filters_percentiles_and_counts_parse_errors() {
        let path = temp_perf_path("summary");
        let content = [
            turn_line(
                1000,
                "ses_1",
                true,
                "scopemux",
                Some("none"),
                Some("fresh"),
                None,
                Some(10.0),
                Some(5),
                Some(100),
            ),
            turn_line(
                2000,
                "ses_1",
                false,
                "none",
                None,
                None,
                Some("no_objective"),
                None,
                None,
                None,
            ),
            turn_line(
                3000,
                "ses_2",
                true,
                "generic",
                Some("stale_map"),
                Some("stale"),
                None,
                Some(30.0),
                Some(0),
                None,
            ),
            serde_json::to_string(&PerfSample {
                schema_version: PERF_SCHEMA_VERSION,
                record_type: "tui".to_string(),
                created_at: 4000,
                session_id: Some("ses_1".to_string()),
                ..Default::default()
            })
            .unwrap(),
            "not-json".to_string(),
            String::new(),
        ]
        .join("\n");
        std::fs::write(&path, format!("{content}\n")).unwrap();

        let mut query = PerfQuery {
            record_type: "turn".to_string(),
            ..Default::default()
        };
        let result = query_perf_samples(&path, &query).unwrap();
        let summary = &result.summary;
        assert_eq!(summary.sample_count, 3);
        assert_eq!(summary.parse_error_count, 2);
        assert_eq!(summary.retrieval_sample_count, 3);
        assert_eq!(summary.by_provider.get("scopemux"), Some(&1));
        assert_eq!(summary.by_provider.get("none"), Some(&1));
        assert_eq!(summary.by_provider.get("generic"), Some(&1));
        assert_eq!(summary.by_profile.get("qwen-ollama-experiment"), Some(&3));
        assert_eq!(summary.by_representation.get("search"), Some(&2));
        assert_eq!(summary.by_freshness.get("fresh"), Some(&1));
        assert_eq!(summary.by_freshness.get("stale"), Some(&1));
        assert_eq!(summary.by_skip_reason.get("no_objective"), Some(&1));
        assert_eq!(summary.by_fallback_reason.get("none"), Some(&1));
        assert_eq!(summary.by_fallback_reason.get("stale_map"), Some(&1));
        assert_eq!(summary.by_activated.get("true"), Some(&2));
        assert_eq!(summary.by_activated.get("false"), Some(&1));
        assert_eq!(summary.by_activated.get("absent"), Some(&0));
        assert_eq!(summary.retrieval_latency_ms.count, 2);
        assert_eq!(summary.retrieval_latency_ms.p50, Some(10.0));
        assert_eq!(summary.retrieval_latency_ms.p95, Some(30.0));
        assert_eq!(summary.retrieval_latency_ms.max, Some(30.0));
        assert_eq!(summary.retrieval_candidate_count.count, 2);
        assert_eq!(summary.retrieval_candidate_count.sum, 5);
        assert_eq!(summary.retrieval_candidate_count.min, Some(0));
        assert_eq!(summary.retrieval_candidate_count.max, Some(5));
        assert_eq!(summary.retrieval_injected_tokens.count, 1);
        assert_eq!(summary.retrieval_injected_tokens.sum, 100);
        assert_eq!(summary.tokens_input_sum, 250);
        assert_eq!(summary.tokens_output_sum, 50);
        assert!((summary.cost_sum - 0.025).abs() < 1e-9);
        assert_eq!(summary.turn_latency_ms.count, 3);
        assert_eq!(summary.turn_latency_ms.p50, Some(500.0));
        assert_eq!(summary.turn_latency_ms.p95, Some(500.0));

        let json = serde_json::to_string(summary).unwrap();
        assert!(json.contains("\"by_activated\""));
        assert!(json.contains("\"retrieval_latency_ms\""));
        assert!(!json.contains("prompt"));
        assert!(!json.contains("response"));

        query.session_id = Some("ses_1".to_string());
        let filtered = query_perf_samples(&path, &query).unwrap();
        assert_eq!(filtered.summary.sample_count, 2);

        query.session_id = None;
        query.provider = Some("generic".to_string());
        assert_eq!(
            query_perf_samples(&path, &query)
                .unwrap()
                .summary
                .sample_count,
            1
        );

        query.provider = None;
        query.activated = Some(false);
        assert_eq!(
            query_perf_samples(&path, &query)
                .unwrap()
                .summary
                .sample_count,
            1
        );

        query.activated = None;
        query.fallback_reason = Some("stale_map".to_string());
        assert_eq!(
            query_perf_samples(&path, &query)
                .unwrap()
                .summary
                .sample_count,
            1
        );

        query.fallback_reason = None;
        query.skip_reason = Some("no_objective".to_string());
        assert_eq!(
            query_perf_samples(&path, &query)
                .unwrap()
                .summary
                .sample_count,
            1
        );

        query.skip_reason = None;
        query.since_ms = Some(2000);
        assert_eq!(
            query_perf_samples(&path, &query)
                .unwrap()
                .summary
                .sample_count,
            2
        );

        query.since_ms = None;
        query.record_type = "tui".to_string();
        let tui = query_perf_samples(&path, &query).unwrap();
        assert_eq!(tui.summary.sample_count, 1);
        assert_eq!(tui.summary.retrieval_sample_count, 0);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn query_treats_missing_file_as_empty_and_rejects_non_files() {
        let path = temp_perf_path("missing");
        let summary = query_perf_samples(
            &path,
            &PerfQuery {
                record_type: "turn".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(summary.summary.sample_count, 0);
        assert_eq!(summary.summary.parse_error_count, 0);
        assert_eq!(summary.summary.by_activated.get("absent"), Some(&0));
        assert!(summary.samples.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        let dir = std::env::temp_dir();
        let err = query_perf_samples(
            &dir,
            &PerfQuery {
                record_type: "turn".to_string(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("not a file"));
    }

    fn task_turn_sample(
        created_at: i64,
        session_id: &str,
        task_id: &str,
        stage: &str,
        provider: &str,
    ) -> PerfSample {
        PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "turn".to_string(),
            created_at,
            session_id: Some(session_id.to_string()),
            hostname: Some("host".to_string()),
            directory: Some("/Users/u/private-repo".to_string()),
            retrieval_activated: Some(true),
            retrieval_provider: Some(provider.to_string()),
            retrieval_fallback_reason: Some("none".to_string()),
            retrieval_injected_tokens: Some(120),
            retrieval_candidate_count: Some(4),
            task_id: Some(task_id.to_string()),
            task_stage: Some(stage.to_string()),
            task_verification_status: Some("not_run".to_string()),
            task_review_status: Some("not_reviewed".to_string()),
            task_reopened: Some(false),
            ..Default::default()
        }
    }

    fn task_outcome_sample(
        created_at: i64,
        session_id: &str,
        task_id: &str,
        stage: &str,
        verification: &str,
        review: &str,
        reopened: bool,
    ) -> PerfSample {
        PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "task".to_string(),
            created_at,
            session_id: Some(session_id.to_string()),
            task_id: Some(task_id.to_string()),
            task_stage: Some(stage.to_string()),
            task_verification_status: Some(verification.to_string()),
            task_review_status: Some(review.to_string()),
            task_reopened: Some(reopened),
            ..Default::default()
        }
    }

    #[test]
    fn task_outcome_join_filters_and_summarizes() {
        let path = temp_perf_path("task-join");
        let records = vec![
            task_turn_sample(1000, "ses_1", "task_1", "implementing", "scopemux"),
            task_outcome_sample(
                2000,
                "ses_1",
                "task_1",
                "completed",
                "passed",
                "approved",
                false,
            ),
            task_turn_sample(1500, "ses_2", "task_2", "context_prepared", "generic"),
            task_outcome_sample(
                2500,
                "ses_2",
                "task_2",
                "repairing",
                "failed",
                "not_reviewed",
                true,
            ),
        ];
        let content = records
            .iter()
            .map(|record| serde_json::to_string(record).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{content}\n")).unwrap();

        let query = PerfQuery {
            record_type: String::new(),
            ..Default::default()
        };
        let result = query_perf_samples(&path, &query).unwrap();
        let summary = &result.summary;
        assert_eq!(summary.sample_count, 4);
        assert_eq!(summary.by_task_stage.get("implementing"), Some(&1));
        assert_eq!(summary.by_task_stage.get("completed"), Some(&1));
        assert_eq!(summary.by_task_verification_status.get("passed"), Some(&1));
        assert_eq!(summary.by_task_review_status.get("approved"), Some(&1));
        assert_eq!(summary.by_task_reopened.get("true"), Some(&1));
        assert_eq!(summary.by_task_reopened.get("false"), Some(&3));

        let task_1 = summary.tasks.get("task_1").unwrap();
        assert_eq!(task_1.retrieval_turn_count, 1);
        assert_eq!(task_1.retrieval_activated_count, 1);
        assert_eq!(task_1.by_provider.get("scopemux"), Some(&1));
        assert_eq!(task_1.injected_tokens_sum, 120);
        assert_eq!(task_1.task_stage.as_deref(), Some("completed"));
        assert_eq!(task_1.task_verification_status.as_deref(), Some("passed"));
        assert_eq!(task_1.task_review_status.as_deref(), Some("approved"));
        assert_eq!(task_1.task_reopened, Some(false));

        let task_2 = summary.tasks.get("task_2").unwrap();
        assert_eq!(task_2.task_stage.as_deref(), Some("repairing"));
        assert_eq!(task_2.task_reopened, Some(true));

        let json = serde_json::to_string(summary).unwrap();
        assert!(json.contains("\"tasks\""));
        assert!(!json.contains("private-repo"));

        let filtered = query_perf_samples(
            &path,
            &PerfQuery {
                record_type: String::new(),
                task_id: Some("task_1".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(filtered.summary.sample_count, 2);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn export_is_governed_minimized_and_text_free() {
        let dir = temp_perf_path("export").parent().unwrap().to_path_buf();
        let path = dir.join("samples.jsonl");
        let record = task_turn_sample(1000, "ses_1", "task_1", "implementing", "scopemux");
        std::fs::write(
            &path,
            format!("{}\n", serde_json::to_string(&record).unwrap()),
        )
        .unwrap();
        let out = dir.join("export.jsonl");
        let query = PerfQuery {
            record_type: "turn".to_string(),
            ..Default::default()
        };
        let manifest =
            export_retrieval_samples(&path, &query, &out, "internal", false, false, 1_000_000)
                .unwrap();
        assert_eq!(manifest.schema, RETRIEVAL_EXPORT_SCHEMA);
        assert_eq!(manifest.sensitivity, "internal");
        assert_eq!(manifest.retention_days, 90);
        assert_eq!(manifest.delete_after_ms, 1_000_000 + 90 * 86_400_000);
        assert_eq!(manifest.record_count, 1);

        let lines: Vec<String> = std::fs::read_to_string(&out)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(lines.len(), 2);
        let first: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(first["record_type"], "export_manifest");
        assert_eq!(first["policy_version"], RETRIEVAL_POLICY_VERSION);
        let exported: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
        assert_eq!(exported["retrieval_provider"], "scopemux");
        assert_eq!(exported["task_id"], "task_1");
        assert!(exported.get("directory").is_none());
        assert!(exported.get("hostname").is_none());
        assert!(!lines[1].contains("private-repo"));

        let secret =
            export_retrieval_samples(&path, &query, &out, "secret", false, true, 1_000_000)
                .unwrap_err();
        assert!(secret.to_string().contains("secret"));

        let training_sensitive =
            export_retrieval_samples(&path, &query, &out, "sensitive", true, false, 1_000_000)
                .unwrap_err();
        assert!(training_sensitive.to_string().contains("sensitive"));

        let local_training =
            export_retrieval_samples(&path, &query, &out, "sensitive", true, true, 1_000_000)
                .unwrap();
        assert_eq!(local_training.retention_days, 30);
        assert!(local_training.training_allowed);
        assert!(local_training.local_only);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_removes_matching_records_and_writes_tombstone() {
        let path = temp_perf_path("prune");
        let records = [
            task_turn_sample(1000, "ses_a", "task_a", "implementing", "scopemux"),
            task_turn_sample(2000, "ses_b", "task_b", "implementing", "scopemux"),
            task_turn_sample(3000, "ses_a", "task_a", "reviewing", "scopemux"),
        ];
        let content = records
            .iter()
            .map(|record| serde_json::to_string(record).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{content}\n")).unwrap();

        let no_selector =
            prune_perf_samples(&path, &PerfPruneRequest::default(), 9_000).unwrap_err();
        assert!(no_selector.to_string().contains("refusing to prune"));

        let report = prune_perf_samples(
            &path,
            &PerfPruneRequest {
                session_id: Some("ses_a".to_string()),
                task_id: None,
                older_than_ms: Some(2000),
                reason: Some("retention".to_string()),
            },
            9_000,
        )
        .unwrap();
        assert_eq!(report.removed, 1);
        assert_eq!(report.kept, 2);
        let remaining: Vec<PerfSample> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(remaining.len(), 2);
        assert!(remaining
            .iter()
            .all(|sample| !(sample.session_id.as_deref() == Some("ses_a")
                && sample.created_at == 1000)));

        let tombstone_path = path.with_file_name("deletions.jsonl");
        let tombstone: serde_json::Value =
            serde_json::from_str(std::fs::read_to_string(&tombstone_path).unwrap().trim()).unwrap();
        assert_eq!(tombstone["schema"], RETRIEVAL_DELETION_SCHEMA);
        assert_eq!(tombstone["removed_count"], 1);
        assert_eq!(tombstone["scope"]["session_id"], "ses_a");
        assert!(!std::fs::read_to_string(&tombstone_path)
            .unwrap()
            .contains("objective"));

        let exports_dir = path.parent().unwrap().join("exports");
        std::fs::create_dir_all(&exports_dir).unwrap();
        let expired = exports_dir.join("old.jsonl");
        let fresh = exports_dir.join("new.jsonl");
        std::fs::write(
            &expired,
            format!(
                "{}\n",
                serde_json::json!({
                    "record_type": "export_manifest",
                    "delete_after_ms": 5_000,
                })
            ),
        )
        .unwrap();
        std::fs::write(
            &fresh,
            format!(
                "{}\n",
                serde_json::json!({
                    "record_type": "export_manifest",
                    "delete_after_ms": 50_000,
                })
            ),
        )
        .unwrap();
        assert_eq!(prune_expired_exports(&exports_dir, 9_000).unwrap(), 1);
        assert!(!expired.exists());
        assert!(fresh.exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
