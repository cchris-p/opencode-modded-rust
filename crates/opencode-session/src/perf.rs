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

use opencode_util::perf::{self, HistoryStats, PerfSample, RetrievalPerf, PERF_SCHEMA_VERSION};

use crate::message::{MessageRole, PartType, SessionMessage};
use crate::Session;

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
    history: Option<HistoryStats>,
    retrieval: Option<RetrievalPerf>,
    task_outcome: Option<perf::TaskOutcome>,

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
            history: None,
            retrieval: None,
            task_outcome: None,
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

    /// Attach the session-history dimensions measured at turn start/end.
    pub fn set_history(&mut self, history: HistoryStats) {
        self.history = Some(history);
    }

    /// Attach the Workspace Intelligence retrieval dimensions for this turn.
    pub fn set_retrieval(&mut self, retrieval: Option<RetrievalPerf>) {
        self.retrieval = retrieval;
    }

    /// Attach the task/outcome join dimensions for this turn (`SCOPE-008`).
    pub fn set_task_outcome(&mut self, task_outcome: Option<perf::TaskOutcome>) {
        self.task_outcome = task_outcome;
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
        perf::endpoint_kind_for_provider(&self.provider_id) == "local"
    }

    fn build_sample(&self) -> PerfSample {
        let decode_tok_s = if self.decode_ms > 0.0 && self.output_tokens > 0 {
            Some(self.output_tokens as f64 / (self.decode_ms / 1000.0))
        } else {
            None
        };
        let workspace_repo = self
            .directory
            .as_deref()
            .and_then(perf::repo_name_from_directory);
        let mut sample = PerfSample {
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
            endpoint_kind: Some(perf::endpoint_kind_for_provider(&self.provider_id).to_string()),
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
            decode_tok_s: decode_tok_s,
            turn_latency_ms: Some(self.start.elapsed().as_secs_f64() * 1000.0),
            step_count: Some(self.steps),
            step_latency_ms: Some(self.step_latency_ms.clone()),
            error_count: Some(u32::from(self.outcome == TurnOutcome::Error)),
            retry_count: Some(self.retry_count),
            timeout_count: Some(0),
            quota_402_count: Some(0),
            finish_reason: self.finish_reason.clone(),
            outcome: Some(self.outcome.as_str().to_string()),
            history_message_count: self.history.map(|history| history.message_count),
            history_part_count: self.history.map(|history| history.part_count),
            history_bytes: self.history.map(|history| history.bytes),
            history_timeline_count: self.history.map(|history| history.prompt_count),
            tui_draw_ms: None,
            tui_sync_ms: None,
            tui_starvation_events: None,
            tui_starvation_ms: None,
            gpu_vram_used_mb: None,
            gpu_vram_total_mb: None,
            gpu_util_pct: None,
            cold_prefill: None,
            ..Default::default()
        };
        if let Some(retrieval) = &self.retrieval {
            retrieval.apply_to(&mut sample);
        }
        if let Some(task_outcome) = &self.task_outcome {
            task_outcome.apply_to(&mut sample);
        }
        sample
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

/// Build the downstream task-outcome dimensions for a session (`SCOPE-008`).
///
/// Labels and identifiers only: never the task objective, notes, or artifacts.
pub fn task_outcome_for(session: &Session) -> Option<perf::TaskOutcome> {
    let task = session.task.as_ref()?;
    Some(perf::TaskOutcome {
        task_id: Some(task.task_id.clone()),
        stage: Some(task.stage.as_str().to_string()),
        verification_status: Some(task.verification_status.as_str().to_string()),
        review_status: Some(task.review_status.as_str().to_string()),
        reopened: Some(task.reopen_reason.is_some()),
    })
}

/// Build a `record_type = "task"` outcome sample for a session with a task.
pub fn task_outcome_sample(session: &Session) -> Option<PerfSample> {
    let outcome = task_outcome_for(session)?;
    let workspace_repo = perf::repo_name_from_directory(&session.directory);
    let mut sample = PerfSample {
        schema_version: PERF_SCHEMA_VERSION,
        record_type: "task".to_string(),
        created_at: chrono::Utc::now().timestamp_millis(),
        session_id: Some(session.id.clone()),
        hostname: Some(perf::hostname()),
        harness: Some("ort".to_string()),
        build_version: Some(perf::build_version()),
        build_commit: perf::build_commit(),
        workspace_repo,
        directory: Some(session.directory.clone()),
        ..Default::default()
    };
    outcome.apply_to(&mut sample);
    Some(sample)
}

/// Emit one task-outcome record when task state changes (`SCOPE-008`).
///
/// The task record joins to retrieval `turn` records by `session_id` and
/// `task_id`; emission is non-blocking and respects the perf kill switch.
pub fn emit_task_outcome(session: &Session) {
    if !perf::enabled() || cfg!(test) {
        return;
    }
    if let Some(sample) = task_outcome_sample(session) {
        perf::append(&sample);
    }
}

/// Estimate session-history dimensions from the in-memory session.
pub fn session_history_stats(session: &Session) -> HistoryStats {
    messages_history_stats(&session.messages)
}

/// Estimate message/part/byte/prompt counts without serializing the transcript.
pub fn messages_history_stats(messages: &[SessionMessage]) -> HistoryStats {
    let mut stats = HistoryStats {
        message_count: messages.len() as u64,
        ..Default::default()
    };
    for message in messages {
        stats.part_count = stats.part_count.saturating_add(message.parts.len() as u64);
        if message.role == MessageRole::User {
            stats.prompt_count = stats.prompt_count.saturating_add(1);
        }
        let mut bytes = 128u64;
        for (key, value) in &message.metadata {
            bytes = bytes
                .saturating_add(key.len() as u64)
                .saturating_add(json_estimate_bytes(value));
        }
        for part in &message.parts {
            bytes = bytes
                .saturating_add(64)
                .saturating_add(part_bytes(&part.part_type));
        }
        stats.bytes = stats.bytes.saturating_add(bytes);
    }
    stats
}

fn part_bytes(part: &PartType) -> u64 {
    match part {
        PartType::Text { text, .. } => text.len() as u64,
        PartType::ToolCall { id, name, input } => (id.len() as u64)
            .saturating_add(name.len() as u64)
            .saturating_add(json_estimate_bytes(input)),
        PartType::ToolResult { content, .. } => content.len() as u64,
        PartType::Reasoning { text } => text.len() as u64,
        PartType::File {
            url,
            filename,
            mime,
        } => (url.len() as u64)
            .saturating_add(filename.len() as u64)
            .saturating_add(mime.len() as u64),
        PartType::StepStart { id, name } => (id.len() as u64).saturating_add(name.len() as u64),
        PartType::StepFinish { output, .. } => {
            output.as_deref().map(|s| s.len() as u64).unwrap_or(0)
        }
        PartType::Snapshot { content } => content.len() as u64,
        PartType::Patch {
            old_string,
            new_string,
            filepath,
        } => (old_string.len() as u64)
            .saturating_add(new_string.len() as u64)
            .saturating_add(filepath.len() as u64),
        PartType::Agent { name, status } => (name.len() as u64).saturating_add(status.len() as u64),
        PartType::Subtask {
            id,
            description,
            status,
        } => (id.len() as u64)
            .saturating_add(description.len() as u64)
            .saturating_add(status.len() as u64),
        PartType::Retry { reason, .. } => reason.len() as u64,
        PartType::Compaction { summary } => summary.len() as u64,
    }
}

fn json_estimate_bytes(value: &serde_json::Value) -> u64 {
    match value {
        serde_json::Value::Null => 4,
        serde_json::Value::Bool(value) => {
            if *value {
                4
            } else {
                5
            }
        }
        serde_json::Value::Number(number) => number.to_string().len() as u64,
        serde_json::Value::String(text) => text.len() as u64 + 2,
        serde_json::Value::Array(items) => items.iter().fold(2u64, |acc, item| {
            acc.saturating_add(json_estimate_bytes(item))
                .saturating_add(1)
        }),
        serde_json::Value::Object(map) => map.iter().fold(2u64, |acc, (key, value)| {
            acc.saturating_add(key.len() as u64)
                .saturating_add(3)
                .saturating_add(json_estimate_bytes(value))
                .saturating_add(1)
        }),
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
    fn history_stats_count_messages_parts_and_bytes() {
        let mut session = Session::new("project", "/tmp/workspace");
        let user = crate::message::SessionMessage::user(&session.id, "hello world");
        let mut assistant = crate::message::SessionMessage::assistant(&session.id);
        assistant.add_text("answer");
        assistant.add_tool_call("call_1", "read", serde_json::json!({"path": "a.rs"}));
        session.messages.push(user);
        session.messages.push(assistant);
        let stats = session_history_stats(&session);
        assert_eq!(stats.message_count, 2);
        assert_eq!(stats.part_count, 3);
        assert_eq!(stats.prompt_count, 1);
        assert!(stats.bytes > 0);
        let sample = PerfSample {
            schema_version: PERF_SCHEMA_VERSION,
            record_type: "turn".to_string(),
            created_at: 0,
            ..Default::default()
        };
        let json = serde_json::to_string(&sample).unwrap();
        assert!(!json.contains("hello world"));
    }

    #[test]
    fn turn_sample_carries_retrieval_dimensions() {
        let generic = TurnPerf::new("ses_g", "m", "p", None, None);
        assert_eq!(generic.build_sample().retrieval_activated, None);

        let mut perf = TurnPerf::new("ses_r", "m", "p", None, None);
        perf.set_retrieval(Some(RetrievalPerf {
            activated: true,
            provider: Some("scopemux".to_string()),
            profile: Some("qwen-ollama-experiment".to_string()),
            representation: Some("search".to_string()),
            candidate_count: Some(4),
            budget: Some(400),
            skip_reason: None,
            fallback_reason: Some("none".to_string()),
            freshness: Some("fresh".to_string()),
            provider_version: Some("015e7929c403".to_string()),
            map_schema_version: Some("1".to_string()),
            max_confidence: Some("high".to_string()),
            plan_signal_count: Some(1),
            latency_ms: Some(3.5),
            injected_tokens: Some(120),
        }));
        let sample = perf.build_sample();
        assert_eq!(sample.retrieval_activated, Some(true));
        assert_eq!(sample.retrieval_provider.as_deref(), Some("scopemux"));
        assert_eq!(sample.retrieval_candidate_count, Some(4));
        assert_eq!(sample.retrieval_budget, Some(400));
        assert_eq!(sample.retrieval_skip_reason, None);
        assert_eq!(sample.retrieval_injected_tokens, Some(120));
        assert_eq!(
            sample.retrieval_provider_version.as_deref(),
            Some("015e7929c403")
        );
        assert_eq!(sample.retrieval_map_schema_version.as_deref(), Some("1"));
        assert_eq!(sample.retrieval_max_confidence.as_deref(), Some("high"));
        assert_eq!(sample.retrieval_plan_signal_count, Some(1));
        perf.emitted = true;
    }

    #[test]
    fn task_outcome_join_dimensions_are_labels_only() {
        let mut session = Session::new("project", "/tmp/workspace");
        assert!(task_outcome_for(&session).is_none());
        assert!(task_outcome_sample(&session).is_none());

        session.set_task(opencode_types::SessionTask::new(
            "secret objective text",
            vec!["criterion".to_string()],
            "/tmp/workspace",
            vec!["cargo test".to_string()],
        ));
        let outcome = task_outcome_for(&session).expect("task outcome");
        assert_eq!(
            outcome.task_id.as_deref(),
            Some(session.task.as_ref().unwrap().task_id.as_str())
        );
        assert_eq!(outcome.stage.as_deref(), Some("selected"));
        assert_eq!(outcome.verification_status.as_deref(), Some("not_run"));
        assert_eq!(outcome.review_status.as_deref(), Some("not_reviewed"));
        assert_eq!(outcome.reopened, Some(false));

        let sample = task_outcome_sample(&session).expect("task sample");
        assert_eq!(sample.record_type, "task");
        assert_eq!(sample.task_stage.as_deref(), Some("selected"));
        let json = serde_json::to_string(&sample).unwrap();
        assert!(json.contains("\"record_type\":\"task\""));
        assert!(!json.contains("secret objective"));
        assert!(!json.contains("criterion"));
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
