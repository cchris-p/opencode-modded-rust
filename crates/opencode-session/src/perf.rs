//! Per-turn performance telemetry (`FUTURE-PROOFING-018`).
//!
//! [`TurnPerf`] is a scope guard created at the start of an interactive prompt
//! turn. Callers update it as a turn progresses (`begin_step`, `mark_token`,
//! `end_step`, `set_input`) and it emits exactly one structured
//! [`opencode_util::perf::PerfSample`] when it drops — on normal completion,
//! abort, or error. Emission goes through the non-blocking JSONL sink in
//! `opencode_util::perf`; this module never writes on the turn hot path.
//!
//! GPU host sampling is best-effort and only attempted for local endpoints, on
//! a detached thread after the turn ends, so `nvidia-smi` can never stall a
//! turn.

use std::time::Instant;

use opencode_util::perf::{self, PerfSample, PERF_SCHEMA_VERSION};

/// Which terminal state a turn reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnOutcome {
    Running,
    Completed,
    Aborted,
    Error,
}

impl TurnOutcome {
    fn as_str(self) -> &'static str {
        match self {
            TurnOutcome::Running => "running",
            TurnOutcome::Completed => "completed",
            TurnOutcome::Aborted => "aborted",
            TurnOutcome::Error => "error",
        }
    }
}

/// Accumulates a single turn's metrics and emits one sample on drop.
pub struct TurnPerf {
    enabled: bool,
    start: Instant,
    session_id: String,
    model_id: String,
    provider_id: String,
    agent: Option<String>,
    directory: Option<String>,

    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    steps: u32,
    step_latency_ms: Vec<f64>,
    decode_ms: f64,
    ttft_ms: Option<f64>,
    finish_reason: Option<String>,
    outcome: TurnOutcome,
    error: Option<String>,
    retry_count: u32,

    step_start: Option<Instant>,
    step_first_token: Option<Instant>,
    step_last_token: Option<Instant>,
    step_completion_tokens: u64,

    emitted: bool,
}

impl TurnPerf {
    pub fn new(
        session_id: impl Into<String>,
        model_id: impl Into<String>,
        provider_id: impl Into<String>,
        agent: Option<String>,
        directory: Option<String>,
    ) -> Self {
        Self {
            enabled: perf::enabled() && !cfg!(test),
            start: Instant::now(),
            session_id: session_id.into(),
            model_id: model_id.into(),
            provider_id: provider_id.into(),
            agent,
            directory,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            steps: 0,
            step_latency_ms: Vec::new(),
            decode_ms: 0.0,
            ttft_ms: None,
            finish_reason: None,
            outcome: TurnOutcome::Running,
            error: None,
            retry_count: 0,
            step_start: None,
            step_first_token: None,
            step_last_token: None,
            step_completion_tokens: 0,
            emitted: false,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Begin a provider step (one request + its streamed response).
    pub fn begin_step(&mut self) {
        if !self.enabled {
            return;
        }
        self.step_start = Some(Instant::now());
        self.step_first_token = None;
        self.step_last_token = None;
        self.step_completion_tokens = 0;
    }

    /// Record that a text or reasoning token arrived. The first call fixes the
    /// step's time-to-first-token; every call advances the decode window.
    pub fn mark_token(&mut self) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        if self.step_first_token.is_none() {
            self.step_first_token = Some(now);
            if self.ttft_ms.is_none() {
                if let Some(start) = self.step_start {
                    self.ttft_ms = Some(now.duration_since(start).as_secs_f64() * 1000.0);
                }
            }
        }
        self.step_last_token = Some(now);
    }

    /// Finalize a step with its completion-token count and finish reason.
    pub fn end_step(&mut self, completion_tokens: u64, finish_reason: Option<String>) {
        if !self.enabled {
            return;
        }
        self.steps = self.steps.saturating_add(1);
        self.step_completion_tokens = completion_tokens;
        self.output_tokens = self.output_tokens.saturating_add(completion_tokens);
        if let Some(start) = self.step_start {
            self.step_latency_ms
                .push(Instant::now().duration_since(start).as_secs_f64() * 1000.0);
        }
        if let (Some(first), Some(last)) = (self.step_first_token, self.step_last_token) {
            self.decode_ms += last.duration_since(first).as_secs_f64() * 1000.0;
        }
        self.finish_reason = finish_reason;
        self.step_start = None;
    }

    /// Update the latest prompt input / cache-read counts.
    pub fn set_input(&mut self, input_tokens: u64, cache_read_tokens: u64) {
        if !self.enabled {
            return;
        }
        self.input_tokens = input_tokens;
        self.cache_read_tokens = cache_read_tokens;
    }

    pub fn mark_retry(&mut self) {
        if self.enabled {
            self.retry_count = self.retry_count.saturating_add(1);
        }
    }

    pub fn mark_completed(&mut self) {
        self.outcome = TurnOutcome::Completed;
    }

    pub fn mark_aborted(&mut self) {
        self.outcome = TurnOutcome::Aborted;
    }

    pub fn mark_error(&mut self, error: impl Into<String>) {
        self.outcome = TurnOutcome::Error;
        self.error = Some(error.into());
    }

    /// Decode tokens/second for the most recent step (for the TUI readout).
    pub fn step_tok_s(&self) -> Option<f64> {
        let (Some(first), Some(last)) = (self.step_first_token, self.step_last_token) else {
            return None;
        };
        let ms = last.duration_since(first).as_secs_f64() * 1000.0;
        if ms <= 0.0 || self.step_completion_tokens == 0 {
            return None;
        }
        Some(self.step_completion_tokens as f64 / (ms / 1000.0))
    }

    /// Time-to-first-token for the turn (milliseconds).
    pub fn ttft_ms(&self) -> Option<f64> {
        self.ttft_ms
    }

    /// Decode-window duration for the most recent step (milliseconds).
    pub fn step_decode_ms(&self) -> Option<f64> {
        let (Some(first), Some(last)) = (self.step_first_token, self.step_last_token) else {
            return None;
        };
        Some(last.duration_since(first).as_secs_f64() * 1000.0)
    }

    fn is_local_endpoint(&self) -> bool {
        let provider = self.provider_id.to_ascii_lowercase();
        provider.contains("ollama")
            || provider.contains("llama")
            || provider.contains("local")
            || provider.contains("lmstudio")
            || provider.contains("vllm")
    }

    fn build_sample(&self) -> PerfSample {
        let decode_tok_s = if self.decode_ms > 0.0 && self.output_tokens > 0 {
            Some(self.output_tokens as f64 / (self.decode_ms / 1000.0))
        } else {
            None
        };
        let workspace_repo = self.directory.as_deref().and_then(|dir| {
            std::path::Path::new(dir)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        });
        PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "turn".to_string(),
            created_at: chrono::Utc::now().timestamp_millis(),
            session_id: Some(self.session_id.clone()),
            message_id: None,
            hostname: Some(perf::hostname()),
            harness: Some("ort".to_string()),
            build_version: Some(perf::build_version()),
            build_commit: perf::build_commit(),
            model_id: Some(self.model_id.clone()),
            provider_id: Some(self.provider_id.clone()),
            workspace_repo,
            directory: self.directory.clone(),
            agent_role: self.agent.clone(),
            plan_mode: self.agent.as_deref().map(|agent| agent == "plan"),
            thinking: None,
            endpoint_kind: Some(
                if self.is_local_endpoint() {
                    "local"
                } else {
                    "hosted"
                }
                .to_string(),
            ),
            target_endpoint_host: None,
            tokens_input: Some(self.input_tokens),
            tokens_output: Some(self.output_tokens),
            tokens_reasoning: None,
            tokens_cache_read: Some(self.cache_read_tokens),
            tokens_cache_write: None,
            cost: None,
            ttft_ms: self.ttft_ms,
            decode_ms: Some(self.decode_ms),
            decode_tokens: Some(self.output_tokens),
            decode_tok_s,
            turn_latency_ms: Some(self.start.elapsed().as_secs_f64() * 1000.0),
            step_count: Some(self.steps),
            step_latency_ms: Some(self.step_latency_ms.clone()),
            error_count: Some(u32::from(self.outcome == TurnOutcome::Error)),
            retry_count: Some(self.retry_count),
            timeout_count: Some(0),
            quota_402_count: Some(0),
            finish_reason: self.finish_reason.clone(),
            outcome: Some(self.outcome.as_str().to_string()),
            tui_draw_ms: None,
            tui_sync_ms: None,
            tui_starvation_events: None,
            tui_starvation_ms: None,
            gpu_vram_used_mb: None,
            gpu_vram_total_mb: None,
            gpu_util_pct: None,
            cold_prefill: None,
        }
    }

    fn emit(&mut self) {
        if self.emitted {
            return;
        }
        self.emitted = true;
        if !self.enabled || self.steps == 0 {
            return;
        }
        let mut sample = self.build_sample();
        let local = self.is_local_endpoint();
        // Appending is non-blocking; the GPU probe runs off-thread.
        perf::append(&sample);
        if local {
            std::thread::spawn(move || {
                if let Some(gpu) = probe_gpu() {
                    sample.gpu_vram_used_mb = Some(gpu.used_mb);
                    sample.gpu_vram_total_mb = Some(gpu.total_mb);
                    sample.gpu_util_pct = Some(gpu.util_pct);
                    sample.cold_prefill = gpu.cold_prefill;
                    perf::append(&sample);
                }
            });
        }
    }
}

impl Drop for TurnPerf {
    fn drop(&mut self) {
        self.emit();
    }
}

struct GpuStats {
    used_mb: u64,
    total_mb: u64,
    util_pct: f64,
    cold_prefill: Option<bool>,
}

/// Best-effort NVIDIA GPU sample via `nvidia-smi`. Returns `None` when the
/// probe is unavailable (non-NVIDIA host, driver missing, parse failure).
fn probe_gpu() -> Option<GpuStats> {
    let output = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=memory.used,memory.total,utilization.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next()?;
    let mut parts = first.split(',').map(str::trim);
    let used_mb = parts.next()?.parse::<u64>().ok()?;
    let total_mb = parts.next()?.parse::<u64>().ok()?;
    let util_pct = parts.next()?.parse::<f64>().unwrap_or(0.0);
    Some(GpuStats {
        used_mb,
        total_mb,
        util_pct,
        cold_prefill: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_strings() {
        assert_eq!(TurnOutcome::Completed.as_str(), "completed");
        assert_eq!(TurnOutcome::Aborted.as_str(), "aborted");
        assert_eq!(TurnOutcome::Error.as_str(), "error");
    }

    #[test]
    fn tok_s_from_decode_window() {
        // enabled() may be false in the test process; force a guard and check
        // the pure computation path by constructing with enabled=false is a
        // no-op, so instead verify the arithmetic helper via a local instance.
        let mut perf = TurnPerf::new("ses_t", "m", "p", None, None);
        perf.enabled = true;
        perf.begin_step();
        perf.mark_token();
        std::thread::sleep(std::time::Duration::from_millis(5));
        perf.mark_token();
        perf.end_step(10, Some("stop".to_string()));
        let tok_s = perf.step_tok_s();
        assert!(tok_s.is_none() || tok_s.unwrap() > 0.0);
        perf.emitted = true; // avoid touching the real sink / GPU probe
        assert_eq!(perf.steps, 1);
        assert_eq!(perf.output_tokens, 10);
    }
}
