//! Server runtime/memory telemetry sampler (FEAT-102).
//!
//! Emits periodic `record_type = "runtime"` samples (and a one-shot
//! `runtime_event = "cap_breach"` when the configured per-session bound is
//! reached) to the bounded JSONL sink in `opencode_util::perf`. The sampler
//! runs on its own thread at a bounded interval, uses `try_lock` for shared
//! server state so it never waits on the turn hot path, and contains no prompt
//! or response text.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use opencode_util::perf::{self, HistoryStats, PerfSample, PerfTags, PERF_SCHEMA_VERSION};

use crate::{routes, ServerState};

pub const DEFAULT_RUNTIME_INTERVAL_MS: u64 = 15_000;
pub const MIN_RUNTIME_INTERVAL_MS: u64 = 100;
pub const MAX_RUNTIME_INTERVAL_MS: u64 = 3_600_000;

/// Parse `OPENCODE_PERF_RUNTIME_INTERVAL_MS`, keeping the cadence bounded.
pub fn parse_runtime_interval_ms(raw: Option<&str>) -> u64 {
    raw.and_then(|value| value.trim().parse::<u64>().ok())
        .map(|value| value.clamp(MIN_RUNTIME_INTERVAL_MS, MAX_RUNTIME_INTERVAL_MS))
        .unwrap_or(DEFAULT_RUNTIME_INTERVAL_MS)
}

pub fn runtime_interval() -> Duration {
    let raw = std::env::var("OPENCODE_PERF_RUNTIME_INTERVAL_MS").ok();
    Duration::from_millis(parse_runtime_interval_ms(raw.as_deref()))
}

/// Apply the workspace `perfTelemetry.enabled` setting before the sampler
/// starts. The environment kill switch still wins inside `perf::configure`.
pub fn configure_from_current_dir() {
    let config = std::env::current_dir()
        .ok()
        .and_then(|cwd| opencode_config::load_config(&cwd).ok());
    let enabled = config
        .as_ref()
        .and_then(|config| config.perf_telemetry.as_ref())
        .and_then(|perf| perf.enabled);
    perf::configure(enabled);
}

#[derive(Debug, Clone, Copy, Default)]
struct LoadedStats {
    session_count: u64,
    messages: u64,
    parts: u64,
    bytes: u64,
}

fn loaded_stats(
    state: &ServerState,
    active_session_id: Option<&str>,
) -> Option<(LoadedStats, Option<HistoryStats>)> {
    let manager = state.sessions.try_lock().ok()?;
    let sessions = manager.list();
    let mut loaded = LoadedStats {
        session_count: sessions.len() as u64,
        ..Default::default()
    };
    let mut active_history = None;
    for session in sessions {
        let stats = opencode_session::perf::session_history_stats(session);
        loaded.messages = loaded.messages.saturating_add(stats.message_count);
        loaded.parts = loaded.parts.saturating_add(stats.part_count);
        loaded.bytes = loaded.bytes.saturating_add(stats.bytes);
        if Some(session.id.as_str()) == active_session_id {
            active_history = Some(stats);
        }
    }
    Some((loaded, active_history))
}

pub fn total_server_tree_rss_mb(sample: &PerfSample) -> u64 {
    sample
        .server_rss_mb
        .unwrap_or(0)
        .saturating_add(sample.plugin_child_rss_mb.unwrap_or(0))
}

pub fn cap_breach_detected(total_rss_mb: u64, cap_mb: Option<u64>) -> bool {
    cap_mb.is_some_and(|cap| cap > 0 && total_rss_mb >= cap)
}

/// Build one runtime sample from best-effort process, plugin, and loaded-state
/// probes. Unavailable probes stay `None` instead of failing the sample.
pub fn build_runtime_sample(state: &ServerState, event: &str) -> PerfSample {
    let active_sessions = routes::active_prompt_sessions();
    let active_session_count = active_sessions.as_ref().map(|ids| ids.len() as u64);
    let active_session_id = active_sessions
        .as_ref()
        .and_then(|ids| ids.iter().min().cloned());
    let (loaded, active_history) = loaded_stats(state, active_session_id.as_deref())
        .map(|(loaded, history)| (Some(loaded), history))
        .unwrap_or((None, None));

    let memory = perf::current_process_memory();
    let plugin_pids = routes::plugin_child_pids();
    let plugin_child_count = plugin_pids.len() as u64;
    let plugin_child_rss_mb = perf::aggregate_rss_mb(&plugin_pids);
    let cap_mb = opencode_plugin::memory::session_memory_max_mb();
    let directory = std::env::current_dir()
        .ok()
        .map(|path| path.display().to_string());
    let tags = PerfTags::for_process(directory);

    let mut sample = PerfSample {
        schema_version: PERF_SCHEMA_VERSION,
        record_type: "runtime".to_string(),
        created_at: chrono::Utc::now().timestamp_millis(),
        session_id: active_session_id.clone(),
        runtime_event: Some(event.to_string()),
        server_pid: Some(std::process::id()),
        server_rss_mb: memory.map(|memory| memory.rss_mb),
        server_peak_rss_mb: memory.and_then(|memory| memory.peak_rss_mb),
        server_swap_mb: memory.and_then(|memory| memory.swap_mb),
        plugin_child_count: Some(plugin_child_count),
        plugin_child_rss_mb: Some(plugin_child_rss_mb),
        session_memory_max_mb: cap_mb,
        loaded_session_count: loaded.map(|loaded| loaded.session_count),
        loaded_message_count: loaded.map(|loaded| loaded.messages),
        loaded_part_count: loaded.map(|loaded| loaded.parts),
        loaded_history_bytes: loaded.map(|loaded| loaded.bytes),
        active_session_count,
        active_session_id,
        history_message_count: active_history.map(|history| history.message_count),
        history_part_count: active_history.map(|history| history.part_count),
        history_bytes: active_history.map(|history| history.bytes),
        history_timeline_count: active_history.map(|history| history.prompt_count),
        ..Default::default()
    };
    tags.apply_to(&mut sample);
    sample
}

/// Start the periodic runtime sampler once per process.
pub fn spawn_runtime_sampler(state: Arc<ServerState>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    let interval = runtime_interval();
    let _ = std::thread::Builder::new()
        .name("opencode-runtime-perf".to_string())
        .spawn(move || {
            let mut breached = false;
            loop {
                if perf::enabled() {
                    let sample = build_runtime_sample(&state, "sample");
                    let total_rss = total_server_tree_rss_mb(&sample);
                    let cap = sample.session_memory_max_mb;
                    let next_breached = cap_breach_detected(total_rss, cap);
                    if next_breached && !breached {
                        let mut event_sample = sample.clone();
                        event_sample.runtime_event = Some("cap_breach".to_string());
                        perf::append(&event_sample);
                    }
                    if next_breached {
                        breached = true;
                    } else if cap.is_some_and(|cap| total_rss < cap.saturating_mul(9) / 10) {
                        breached = false;
                    }
                    perf::append(&sample);
                }
                std::thread::sleep(interval);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_parsing_is_bounded() {
        assert_eq!(parse_runtime_interval_ms(None), DEFAULT_RUNTIME_INTERVAL_MS);
        assert_eq!(
            parse_runtime_interval_ms(Some("bad")),
            DEFAULT_RUNTIME_INTERVAL_MS
        );
        assert_eq!(
            parse_runtime_interval_ms(Some("5")),
            MIN_RUNTIME_INTERVAL_MS
        );
        assert_eq!(
            parse_runtime_interval_ms(Some("999999999")),
            MAX_RUNTIME_INTERVAL_MS
        );
        assert_eq!(parse_runtime_interval_ms(Some("5000")), 5000);
    }

    #[test]
    fn cap_breach_requires_configured_positive_cap() {
        assert!(!cap_breach_detected(100, None));
        assert!(!cap_breach_detected(100, Some(0)));
        assert!(!cap_breach_detected(99, Some(100)));
        assert!(cap_breach_detected(100, Some(100)));
        assert!(cap_breach_detected(101, Some(100)));
    }

    #[tokio::test]
    async fn runtime_sample_carries_loaded_history_and_is_text_free() {
        let state = ServerState::new();
        {
            let mut manager = state.sessions.lock().await;
            let session = manager.create("project", "/tmp/example-repo");
            let session_id = session.id.clone();
            let session = manager.get_mut(&session_id).expect("session exists");
            session
                .messages
                .push(opencode_session::SessionMessage::user(
                    &session_id,
                    "secret prompt body",
                ));
            session
                .messages
                .push(opencode_session::SessionMessage::assistant(&session_id));
        }
        let sample = build_runtime_sample(&state, "sample");
        assert_eq!(sample.record_type, "runtime");
        assert_eq!(sample.runtime_event.as_deref(), Some("sample"));
        assert_eq!(sample.loaded_session_count, Some(1));
        assert_eq!(sample.loaded_message_count, Some(2));
        assert_eq!(sample.loaded_part_count, Some(1));
        assert!(sample.loaded_history_bytes.unwrap_or(0) > 0);
        assert!(sample.plugin_child_count.is_some());
        assert!(sample.plugin_child_rss_mb.is_some());
        let json = serde_json::to_string(&sample).unwrap();
        assert!(!json.contains("secret prompt body"));
        assert!(!json.contains("prompt"));
        assert!(!json.contains("response"));
    }
}
