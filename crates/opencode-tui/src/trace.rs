//! Runtime tracing for diagnosing TUI stalls.
//!
//! Tracing is enabled by default and writes to
//! `dirs::data_local_dir()/opencode/traces/tui.log` (macOS:
//! `~/Library/Application Support/opencode/traces/tui.log`), so a freeze is
//! captured without any environment setup. Override the path with
//! `OPENCODE_TUI_TRACE`; set it to `0`, `false`, `off`, or an empty string to
//! disable tracing.
//!
//! Every line carries the active session id once it is known, so a trace can be
//! attributed to a session with `grep session=ses_... traces/tui.log`. The file
//! is truncated at startup (one trace per run) and capped at `MAX_TRACE_BYTES`
//! so a long-running session cannot fill the disk.
//!
//! A background sampler thread writes one line per second with counters for
//! event-loop iterations, `session.updated` deliveries, sync attempts and
//! cumulative sync duration, draws and cumulative draw duration, and key
//! events. Individual sync calls and long loop gaps are logged inline.
//!
//! The sampler runs on its own thread so the counters are still captured while
//! the main event loop is blocked, which is exactly the case this tracing is
//! meant to observe.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Stop appending once a trace grows past this size (roughly a full day of
/// one-sample-per-second output).
const MAX_TRACE_BYTES: u64 = 8 * 1024 * 1024;

static PATH: OnceLock<Option<String>> = OnceLock::new();
static STARTED: OnceLock<Instant> = OnceLock::new();
static INIT: OnceLock<()> = OnceLock::new();
static STOPPED: AtomicBool = AtomicBool::new(false);
static SESSION: Mutex<Option<String>> = Mutex::new(None);

static LOOP_ITERATIONS: AtomicU64 = AtomicU64::new(0);
static SESSION_UPDATED: AtomicU64 = AtomicU64::new(0);
static SYNCS: AtomicU64 = AtomicU64::new(0);
static SYNC_NS: AtomicU64 = AtomicU64::new(0);
static SYNC_MESSAGES: AtomicU64 = AtomicU64::new(0);
static SYNC_BYTES: AtomicU64 = AtomicU64::new(0);
static DRAWS: AtomicU64 = AtomicU64::new(0);
static DRAW_NS: AtomicU64 = AtomicU64::new(0);
static DRAW_MAX_NS: AtomicU64 = AtomicU64::new(0);
const ZERO_U64: AtomicU64 = AtomicU64::new(0);
pub const DRAW_HISTOGRAM_BUCKETS: usize = 32;
static DRAW_HISTOGRAM: [AtomicU64; DRAW_HISTOGRAM_BUCKETS] = [ZERO_U64; DRAW_HISTOGRAM_BUCKETS];
static SCROLL_EVENTS: AtomicU64 = AtomicU64::new(0);
static SCROLL_DRAW_NS: AtomicU64 = AtomicU64::new(0);
static KEYS: AtomicU64 = AtomicU64::new(0);
static STARVATION_EVENTS: AtomicU64 = AtomicU64::new(0);
static STARVATION_NS: AtomicU64 = AtomicU64::new(0);

// FEAT-102 paging/load counters. Frozen now with zero/absent values; FEAT-101
// wires the paged transcript path into these recorders.
static PAGING_PAGE_REQUESTS: AtomicU64 = AtomicU64::new(0);
static PAGING_BYTES_FETCHED: AtomicU64 = AtomicU64::new(0);
static PAGING_LOAD_NS_SUM: AtomicU64 = AtomicU64::new(0);
static PAGING_LOAD_NS_MAX: AtomicU64 = AtomicU64::new(0);
static PAGING_LOAD_ERRORS: AtomicU64 = AtomicU64::new(0);
static PAGING_LOAD_CANCELLED: AtomicU64 = AtomicU64::new(0);
static PAGING_LOADED_PAGES: AtomicU64 = AtomicU64::new(0);
static PAGING_CACHE_ENTRIES: AtomicU64 = AtomicU64::new(0);
static PAGING_CACHE_BYTES: AtomicU64 = AtomicU64::new(0);
static PAGING_TIMELINE_JUMPS: AtomicU64 = AtomicU64::new(0);
static PAGING_TIMELINE_JUMP_NS_SUM: AtomicU64 = AtomicU64::new(0);
static PAGING_TIMELINE_JUMP_NS_MAX: AtomicU64 = AtomicU64::new(0);
static PAGING_LOADING_WAIT_NS: AtomicU64 = AtomicU64::new(0);

// PERF-001 startup phase markers. One bounded summary line is emitted for the
// interactive process at `input_ready` (and an optional follow-up at first
// submit); phases are monotonic elapsed milliseconds from process start. The
// kill switch is `OPENCODE_STARTUP_TRACE=0` (also false/off/empty).
static STARTUP_PHASES: Mutex<Vec<(String, f64)>> = Mutex::new(Vec::new());
static STARTUP_SEND_ACCEPTED: AtomicBool = AtomicBool::new(false);

/// Upper edge (microseconds) of each bounded draw-time histogram bucket.
const DRAW_BUCKET_EDGE_US: [u64; DRAW_HISTOGRAM_BUCKETS] = [
    100,
    250,
    500,
    750,
    1_000,
    1_500,
    2_000,
    3_000,
    4_000,
    5_000,
    7_500,
    10_000,
    15_000,
    20_000,
    30_000,
    40_000,
    50_000,
    75_000,
    100_000,
    150_000,
    200_000,
    300_000,
    500_000,
    750_000,
    1_000_000,
    2_000_000,
    5_000_000,
    10_000_000,
    30_000_000,
    60_000_000,
    120_000_000,
    u64::MAX / 1_000,
];

fn default_path() -> Option<String> {
    let dir = dirs::data_local_dir()?.join("opencode").join("traces");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("tui.log").to_string_lossy().to_string())
}

fn explicit_path(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("0")
        || trimmed.eq_ignore_ascii_case("false")
        || trimmed.eq_ignore_ascii_case("off")
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn resolve_path() -> Option<String> {
    match std::env::var("OPENCODE_TUI_TRACE") {
        Ok(value) => explicit_path(&value),
        Err(_) => default_path(),
    }
}

fn path() -> Option<&'static str> {
    PATH.get_or_init(resolve_path).as_deref()
}

pub fn enabled() -> bool {
    path().is_some()
}

fn startup_enabled_value(value: Option<&str>) -> bool {
    match value {
        None => true,
        Some(raw) => {
            let trimmed = raw.trim();
            !(trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("0")
                || trimmed.eq_ignore_ascii_case("false")
                || trimmed.eq_ignore_ascii_case("off"))
        }
    }
}

/// Whether startup phase markers are emitted.
pub fn startup_enabled() -> bool {
    startup_enabled_value(std::env::var("OPENCODE_STARTUP_TRACE").ok().as_deref())
}

/// Record a startup phase at the current monotonic elapsed time. Only the first
/// timestamp for a phase name is kept so a retried phase cannot distort the
/// breakdown.
pub fn startup_phase(name: &str) -> f64 {
    let elapsed = elapsed_ms();
    let mut phases = STARTUP_PHASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !phases.iter().any(|(existing, _)| existing == name) {
        phases.push((name.to_string(), elapsed));
    }
    elapsed
}

fn startup_marker_value(value: &str) -> String {
    if value
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '=')
    {
        serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
    } else {
        value.to_string()
    }
}

fn format_phases(phases: &[(String, f64)]) -> String {
    phases
        .iter()
        .map(|(name, ms)| format!("{}={:.3}", name, ms))
        .collect::<Vec<_>>()
        .join(",")
}

/// Emit the bounded startup summary line for `event` (for example
/// `input_ready` or `send_accepted`). No prompt text, secrets, or per-frame
/// data is included.
pub fn startup_emit(event: &str) {
    if let Some(summary) = startup_summary_line(event, startup_enabled()) {
        line(format_args!("{}", summary));
    }
}

fn startup_summary_line(event: &str, enabled: bool) -> Option<String> {
    if !enabled {
        return None;
    }
    let elapsed = elapsed_ms();
    let phases = STARTUP_PHASES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let host = opencode_util::perf::hostname();
    let build = opencode_util::perf::build_version();
    let commit = opencode_util::perf::build_commit().unwrap_or_else(|| "unknown".to_string());
    let workspace = std::env::current_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let server_mode = std::env::var("OPENCODE_STARTUP_SERVER_MODE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "spawned".to_string());
    Some(format!(
        "STARTUP event={} build={} commit={} host={} workspace={} server={} pid={} elapsed_ms={:.3} phases={}",
        startup_marker_value(event),
        startup_marker_value(&build),
        startup_marker_value(&commit),
        startup_marker_value(&host),
        startup_marker_value(&workspace),
        startup_marker_value(&server_mode),
        std::process::id(),
        elapsed,
        format_phases(&phases),
    ))
}

/// Record and emit the `send_accepted` gate once per process (the first prompt
/// accepted by the TUI, whether queued or sent).
pub fn startup_send_accepted() {
    if STARTUP_SEND_ACCEPTED.swap(true, Ordering::Relaxed) {
        return;
    }
    startup_phase("send_accepted");
    startup_emit("send_accepted");
}

/// The path the trace is written to, for display in the TUI or CLI.
pub fn trace_path() -> Option<String> {
    path().map(|p| p.to_string())
}

fn started() -> Instant {
    *STARTED.get_or_init(Instant::now)
}

/// Anchor the monotonic startup clock as early as possible in `main`.
pub fn mark_process_start() {
    let _ = started();
}

fn elapsed_ms() -> f64 {
    started().elapsed().as_secs_f64() * 1000.0
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1_000_000.0
}

fn current_session() -> Option<String> {
    SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub fn line(args: std::fmt::Arguments<'_>) {
    if STOPPED.load(Ordering::Relaxed) {
        return;
    }
    let Some(path) = path() else {
        return;
    };
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };

    let _ = match current_session() {
        Some(session) => writeln!(
            file,
            "[{:>10.3}ms] session={} {}",
            elapsed_ms(),
            session,
            args
        ),
        None => writeln!(file, "[{:>10.3}ms] {}", elapsed_ms(), args),
    };

    if file
        .metadata()
        .map(|m| m.len() >= MAX_TRACE_BYTES)
        .unwrap_or(false)
    {
        STOPPED.store(true, Ordering::Relaxed);
    }
}

/// Record the active session id, emitting a marker line when it changes.
pub fn sync_session(session_id: Option<&str>) {
    let new_value = session_id.map(str::to_string);
    {
        let mut guard = SESSION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *guard == new_value {
            return;
        }
        *guard = new_value.clone();
    }

    match new_value {
        Some(id) => line(format_args!("SESSION set id={}", id)),
        None => line(format_args!("SESSION clear")),
    }
}

/// Start the background sampler. Safe to call more than once.
pub fn init() {
    let Some(path) = path() else {
        return;
    };
    INIT.get_or_init(|| {
        // Fresh trace per run.
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path);

        line(format_args!(
            "=== trace start pid={} epoch_ms={} path={} ===",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            path,
        ));

        std::thread::spawn(|| {
            let mut prev = Counters::load();
            let mut last = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(1000));
                let now = Counters::load();
                let dt_ms = last.elapsed().as_secs_f64() * 1000.0;
                line(format_args!(
                    "SAMPLE dt={:>5.0}ms loop={:>4} updated={:>4} syncs={:>4} sync_ms={:>8.1} \
                     draws={:>4} draw_ms={:>7.1} keys={:>3} starv={:>3} starv_ms={:>8.1}",
                    dt_ms,
                    now.loop_iterations - prev.loop_iterations,
                    now.session_updated - prev.session_updated,
                    now.syncs - prev.syncs,
                    ms(now.sync_ns - prev.sync_ns),
                    now.draws - prev.draws,
                    ms(now.draw_ns - prev.draw_ns),
                    now.keys - prev.keys,
                    now.starvation_events - prev.starvation_events,
                    ms(now.starvation_ns - prev.starvation_ns),
                ));
                prev = now;
                last = Instant::now();
            }
        });
    });
}

pub fn record_iteration() {
    LOOP_ITERATIONS.fetch_add(1, Ordering::Relaxed);
}

pub fn record_session_updated() {
    SESSION_UPDATED.fetch_add(1, Ordering::Relaxed);
}

pub fn record_key() {
    KEYS.fetch_add(1, Ordering::Relaxed);
}

pub fn record_draw(duration: Duration) {
    let ns = duration.as_nanos().min(u64::MAX as u128) as u64;
    DRAWS.fetch_add(1, Ordering::Relaxed);
    DRAW_NS.fetch_add(ns, Ordering::Relaxed);
    DRAW_MAX_NS.fetch_max(ns, Ordering::Relaxed);
    DRAW_HISTOGRAM[draw_bucket(ns)].fetch_add(1, Ordering::Relaxed);
}

fn draw_bucket(ns: u64) -> usize {
    let us = ns / 1_000;
    DRAW_BUCKET_EDGE_US
        .iter()
        .position(|edge| us <= *edge)
        .unwrap_or(DRAW_HISTOGRAM_BUCKETS - 1)
}

fn draw_p95_ns(histogram: &[u64; DRAW_HISTOGRAM_BUCKETS]) -> Option<u64> {
    let total: u64 = histogram.iter().sum();
    if total == 0 {
        return None;
    }
    let target = total.saturating_mul(95).div_ceil(100);
    let mut seen = 0u64;
    for (index, count) in histogram.iter().enumerate() {
        seen = seen.saturating_add(*count);
        if seen >= target {
            return Some(DRAW_BUCKET_EDGE_US[index].saturating_mul(1_000));
        }
    }
    Some(DRAW_BUCKET_EDGE_US[DRAW_HISTOGRAM_BUCKETS - 1].saturating_mul(1_000))
}

pub fn record_scroll_event() {
    SCROLL_EVENTS.fetch_add(1, Ordering::Relaxed);
}

pub fn record_scroll_draw(duration: Duration) {
    SCROLL_DRAW_NS.fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
}

pub fn record_sync(get_session: Duration, get_messages: Duration, messages: usize, bytes: usize) {
    let total = get_session + get_messages;
    SYNCS.fetch_add(1, Ordering::Relaxed);
    SYNC_NS.fetch_add(total.as_nanos() as u64, Ordering::Relaxed);
    SYNC_MESSAGES.fetch_add(messages as u64, Ordering::Relaxed);
    SYNC_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
    line(format_args!(
        "SYNC get_session={:.1}ms get_messages={:.1}ms total={:.1}ms messages={} bytes={}",
        get_session.as_secs_f64() * 1000.0,
        get_messages.as_secs_f64() * 1000.0,
        total.as_secs_f64() * 1000.0,
        messages,
        bytes,
    ));
}

/// Snapshot of the paging/load counters (FEAT-102).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PagingSnapshot {
    pub page_requests: u64,
    pub bytes_fetched: u64,
    pub load_ns_sum: u64,
    pub load_ns_max: u64,
    pub load_errors: u64,
    pub load_cancelled: u64,
    pub loaded_pages: u64,
    pub cache_entries: u64,
    pub cache_bytes: u64,
    pub timeline_jumps: u64,
    pub timeline_jump_ns_sum: u64,
    pub timeline_jump_ns_max: u64,
    pub loading_wait_ns: u64,
}

pub fn paging_snapshot() -> PagingSnapshot {
    PagingSnapshot {
        page_requests: PAGING_PAGE_REQUESTS.load(Ordering::Relaxed),
        bytes_fetched: PAGING_BYTES_FETCHED.load(Ordering::Relaxed),
        load_ns_sum: PAGING_LOAD_NS_SUM.load(Ordering::Relaxed),
        load_ns_max: PAGING_LOAD_NS_MAX.load(Ordering::Relaxed),
        load_errors: PAGING_LOAD_ERRORS.load(Ordering::Relaxed),
        load_cancelled: PAGING_LOAD_CANCELLED.load(Ordering::Relaxed),
        loaded_pages: PAGING_LOADED_PAGES.load(Ordering::Relaxed),
        cache_entries: PAGING_CACHE_ENTRIES.load(Ordering::Relaxed),
        cache_bytes: PAGING_CACHE_BYTES.load(Ordering::Relaxed),
        timeline_jumps: PAGING_TIMELINE_JUMPS.load(Ordering::Relaxed),
        timeline_jump_ns_sum: PAGING_TIMELINE_JUMP_NS_SUM.load(Ordering::Relaxed),
        timeline_jump_ns_max: PAGING_TIMELINE_JUMP_NS_MAX.load(Ordering::Relaxed),
        loading_wait_ns: PAGING_LOADING_WAIT_NS.load(Ordering::Relaxed),
    }
}

pub fn record_page_request() {
    PAGING_PAGE_REQUESTS.fetch_add(1, Ordering::Relaxed);
}

pub fn record_page_loaded(bytes: usize, duration: Duration) {
    let ns = duration.as_nanos().min(u64::MAX as u128) as u64;
    PAGING_BYTES_FETCHED.fetch_add(bytes as u64, Ordering::Relaxed);
    PAGING_LOAD_NS_SUM.fetch_add(ns, Ordering::Relaxed);
    PAGING_LOAD_NS_MAX.fetch_max(ns, Ordering::Relaxed);
}

pub fn record_load_error() {
    PAGING_LOAD_ERRORS.fetch_add(1, Ordering::Relaxed);
}

pub fn record_load_cancelled() {
    PAGING_LOAD_CANCELLED.fetch_add(1, Ordering::Relaxed);
}

pub fn set_loaded_pages(pages: u64) {
    PAGING_LOADED_PAGES.store(pages, Ordering::Relaxed);
}

pub fn set_cache_entries(entries: u64, bytes: u64) {
    PAGING_CACHE_ENTRIES.store(entries, Ordering::Relaxed);
    PAGING_CACHE_BYTES.store(bytes, Ordering::Relaxed);
}

pub fn record_timeline_jump(duration: Duration) {
    let ns = duration.as_nanos().min(u64::MAX as u128) as u64;
    PAGING_TIMELINE_JUMPS.fetch_add(1, Ordering::Relaxed);
    PAGING_TIMELINE_JUMP_NS_SUM.fetch_add(ns, Ordering::Relaxed);
    PAGING_TIMELINE_JUMP_NS_MAX.fetch_max(ns, Ordering::Relaxed);
}

pub fn record_loading_wait(duration: Duration) {
    PAGING_LOADING_WAIT_NS.fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
}

pub fn record_starvation(gap: Duration) {
    STARVATION_EVENTS.fetch_add(1, Ordering::Relaxed);
    STARVATION_NS.fetch_add(gap.as_nanos() as u64, Ordering::Relaxed);
    line(format_args!(
        "STARVATION loop_gap={:.1}ms",
        gap.as_secs_f64() * 1000.0
    ));
}

// ---------------------------------------------------------------------------
// FUTURE-PROOFING-018: per-turn trace correlation.
//
// The TUI runs in a different process from the `serve` backend that emits the
// per-turn performance sample, so the client cannot stamp trace counters onto
// that sample directly. Instead the client records a `"tui"` performance
// record for each turn window (busy -> idle) in the same JSONL store; the
// archive joins it to the `"turn"` record by `session_id` and time. This works
// whether or not `OPENCODE_TUI_TRACE` is set, because the counters below are
// always incremented.
// ---------------------------------------------------------------------------

/// A snapshot of the cumulative trace counters.
#[derive(Debug, Clone, Copy, Default)]
pub struct TraceSnapshot {
    pub draws: u64,
    pub draw_ns: u64,
    pub draw_max_ns: u64,
    pub draw_histogram: [u64; DRAW_HISTOGRAM_BUCKETS],
    pub syncs: u64,
    pub sync_ns: u64,
    pub sync_messages: u64,
    pub sync_bytes: u64,
    pub scroll_events: u64,
    pub scroll_draw_ns: u64,
    pub starvation_events: u64,
    pub starvation_ns: u64,
    pub paging: PagingSnapshot,
}

/// Snapshot the current cumulative counters.
pub fn snapshot() -> TraceSnapshot {
    let mut draw_histogram = [0u64; DRAW_HISTOGRAM_BUCKETS];
    for (index, counter) in DRAW_HISTOGRAM.iter().enumerate() {
        draw_histogram[index] = counter.load(Ordering::Relaxed);
    }
    TraceSnapshot {
        draws: DRAWS.load(Ordering::Relaxed),
        draw_ns: DRAW_NS.load(Ordering::Relaxed),
        draw_max_ns: DRAW_MAX_NS.load(Ordering::Relaxed),
        draw_histogram,
        syncs: SYNCS.load(Ordering::Relaxed),
        sync_ns: SYNC_NS.load(Ordering::Relaxed),
        sync_messages: SYNC_MESSAGES.load(Ordering::Relaxed),
        sync_bytes: SYNC_BYTES.load(Ordering::Relaxed),
        scroll_events: SCROLL_EVENTS.load(Ordering::Relaxed),
        scroll_draw_ns: SCROLL_DRAW_NS.load(Ordering::Relaxed),
        starvation_events: STARVATION_EVENTS.load(Ordering::Relaxed),
        starvation_ns: STARVATION_NS.load(Ordering::Relaxed),
        paging: paging_snapshot(),
    }
}

fn configured_session_memory_max_mb() -> Option<u64> {
    std::env::var("OPENCODE_SESSION_MEMORY_MAX_MB")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|mb| *mb > 0)
}

/// TUI-side identity/context attached to turn and lifecycle records.
#[derive(Debug, Clone, Default)]
pub struct PerfTurnContext {
    pub tags: opencode_util::perf::PerfTags,
    pub history: opencode_util::perf::HistoryStats,
}

fn base_perf_sample(
    record_type: &str,
    event: Option<&str>,
    session_id: Option<&str>,
    ctx: &PerfTurnContext,
) -> opencode_util::PerfSample {
    let tags = opencode_util::perf::PerfTags::for_process(None);
    let mut sample = opencode_util::PerfSample {
        schema_version: opencode_util::PERF_SCHEMA_VERSION,
        record_type: record_type.to_string(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0),
        session_id: session_id.map(str::to_string),
        runtime_event: event.map(str::to_string),
        hostname: tags.hostname,
        harness: tags.harness,
        build_version: tags.build_version,
        build_commit: tags.build_commit,
        ..Default::default()
    };
    ctx.tags.apply_to(&mut sample);
    sample.history_message_count = Some(ctx.history.message_count);
    sample.history_part_count = Some(ctx.history.part_count);
    sample.history_bytes = Some(ctx.history.bytes);
    sample.history_timeline_count = Some(ctx.history.prompt_count);
    sample
}

fn apply_paging_fields(
    sample: &mut opencode_util::PerfSample,
    start: &PagingSnapshot,
    end: &PagingSnapshot,
) {
    sample.paging_page_requests = Some(end.page_requests.saturating_sub(start.page_requests));
    sample.paging_bytes_fetched = Some(end.bytes_fetched.saturating_sub(start.bytes_fetched));
    sample.paging_load_ms_sum =
        Some(end.load_ns_sum.saturating_sub(start.load_ns_sum) as f64 / 1_000_000.0);
    sample.paging_load_ms_max = Some(end.load_ns_max as f64 / 1_000_000.0);
    sample.paging_load_errors = Some(end.load_errors.saturating_sub(start.load_errors));
    sample.paging_load_cancelled = Some(end.load_cancelled.saturating_sub(start.load_cancelled));
    sample.paging_loaded_pages = Some(end.loaded_pages);
    sample.paging_cache_entries = Some(end.cache_entries);
    sample.paging_cache_bytes = Some(end.cache_bytes);
    sample.paging_timeline_jumps = Some(end.timeline_jumps.saturating_sub(start.timeline_jumps));
    sample.paging_timeline_jump_ms_sum = Some(
        end.timeline_jump_ns_sum
            .saturating_sub(start.timeline_jump_ns_sum) as f64
            / 1_000_000.0,
    );
    sample.paging_timeline_jump_ms_max = Some(end.timeline_jump_ns_max as f64 / 1_000_000.0);
    sample.paging_loading_wait_ms =
        Some(end.loading_wait_ns.saturating_sub(start.loading_wait_ns) as f64 / 1_000_000.0);
}

fn build_turn_sample(
    session_id: &str,
    start: TraceSnapshot,
    end: TraceSnapshot,
    ctx: &PerfTurnContext,
) -> opencode_util::PerfSample {
    let draw_ms = end.draw_ns.saturating_sub(start.draw_ns) as f64 / 1_000_000.0;
    let sync_ms = end.sync_ns.saturating_sub(start.sync_ns) as f64 / 1_000_000.0;
    let starvation_events = end
        .starvation_events
        .saturating_sub(start.starvation_events);
    let starvation_ms = end.starvation_ns.saturating_sub(start.starvation_ns) as f64 / 1_000_000.0;
    let mut histogram_delta = [0u64; DRAW_HISTOGRAM_BUCKETS];
    for index in 0..DRAW_HISTOGRAM_BUCKETS {
        histogram_delta[index] =
            end.draw_histogram[index].saturating_sub(start.draw_histogram[index]);
    }
    let mut sample = base_perf_sample("tui", None, Some(session_id), ctx);
    sample.tui_draw_ms = Some(draw_ms);
    sample.tui_sync_ms = Some(sync_ms);
    sample.tui_starvation_events = Some(starvation_events);
    sample.tui_starvation_ms = Some(starvation_ms);
    sample.tui_draw_count = Some(end.draws.saturating_sub(start.draws));
    sample.tui_draw_max_ms = Some(end.draw_max_ns as f64 / 1_000_000.0);
    sample.tui_draw_p95_ms = draw_p95_ns(&histogram_delta).map(|ns| ns as f64 / 1_000_000.0);
    sample.tui_sync_count = Some(end.syncs.saturating_sub(start.syncs));
    sample.tui_sync_messages = Some(end.sync_messages.saturating_sub(start.sync_messages));
    sample.tui_sync_bytes = Some(end.sync_bytes.saturating_sub(start.sync_bytes));
    sample.tui_scroll_events = Some(end.scroll_events.saturating_sub(start.scroll_events));
    sample.tui_scroll_draw_ms =
        Some(end.scroll_draw_ns.saturating_sub(start.scroll_draw_ns) as f64 / 1_000_000.0);
    apply_paging_fields(&mut sample, &start.paging, &end.paging);
    sample
}

static PERF_TURN_START: Mutex<Option<TraceSnapshot>> = Mutex::new(None);

/// Mark the start of a turn for trace correlation (called when a session goes
/// busy).
pub fn perf_turn_begin() {
    let mut guard = PERF_TURN_START
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(snapshot());
}

/// Mark the end of a turn: compute the busiest deltas and append a `"tui"`
/// performance record. A no-op when no turn start was recorded or telemetry is
/// disabled.
pub fn perf_turn_end(session_id: &str, ctx: &PerfTurnContext) {
    let start = {
        let mut guard = PERF_TURN_START
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take()
    };
    let Some(start) = start else {
        return;
    };
    if !opencode_util::perf::enabled() {
        return;
    }
    let end = snapshot();
    let sample = build_turn_sample(session_id, start, end, ctx);
    opencode_util::perf::append(&sample);
}

/// Emit a bounded runtime lifecycle event record (FEAT-102) correlated with
/// the active session and configured memory bound.
pub fn perf_event(event: &str, session_id: Option<&str>, ctx: &PerfTurnContext) {
    if !opencode_util::perf::enabled() {
        return;
    }
    let mut sample = base_perf_sample("runtime", Some(event), session_id, ctx);
    sample.session_memory_max_mb = configured_session_memory_max_mb();
    opencode_util::perf::append(&sample);
}

struct Counters {
    loop_iterations: u64,
    session_updated: u64,
    syncs: u64,
    sync_ns: u64,
    draws: u64,
    draw_ns: u64,
    keys: u64,
    starvation_events: u64,
    starvation_ns: u64,
}

impl Counters {
    fn load() -> Self {
        Self {
            loop_iterations: LOOP_ITERATIONS.load(Ordering::Relaxed),
            session_updated: SESSION_UPDATED.load(Ordering::Relaxed),
            syncs: SYNCS.load(Ordering::Relaxed),
            sync_ns: SYNC_NS.load(Ordering::Relaxed),
            draws: DRAWS.load(Ordering::Relaxed),
            draw_ns: DRAW_NS.load(Ordering::Relaxed),
            keys: KEYS.load(Ordering::Relaxed),
            starvation_events: STARVATION_EVENTS.load(Ordering::Relaxed),
            starvation_ns: STARVATION_NS.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_switch_parses_kill_values() {
        assert!(startup_enabled_value(None));
        assert!(startup_enabled_value(Some("1")));
        assert!(startup_enabled_value(Some("true")));
        assert!(!startup_enabled_value(Some("0")));
        assert!(!startup_enabled_value(Some("false")));
        assert!(!startup_enabled_value(Some("off")));
        assert!(!startup_enabled_value(Some("")));
    }

    #[test]
    fn startup_marker_emits_bounded_line_and_honors_suppression() {
        startup_phase("cli_entry");
        startup_phase("input_ready");
        assert!(startup_summary_line("input_ready", false).is_none());
        let line = startup_summary_line("input_ready", true).expect("enabled summary");
        assert!(line.starts_with("STARTUP event=input_ready "));
        assert!(line.contains(" phases=cli_entry="));
        assert!(line.contains(",input_ready="));
        assert!(line.contains(" server="));
        assert!(line.split_whitespace().count() <= 12);
    }

    #[test]
    fn startup_marker_quotes_unsafe_values_and_formats_phases() {
        assert_eq!(startup_marker_value("plain"), "plain");
        assert_eq!(startup_marker_value("warm"), "warm");
        assert_eq!(startup_marker_value("two words"), "\"two words\"");
        assert_eq!(
            format_phases(&[
                ("cli_entry".to_string(), 0.0),
                ("input_ready".to_string(), 123.456),
            ]),
            "cli_entry=0.000,input_ready=123.456"
        );
    }

    #[test]
    fn explicit_path_parses_disable_and_override() {
        assert_eq!(explicit_path(""), None);
        assert_eq!(explicit_path("0"), None);
        assert_eq!(explicit_path("false"), None);
        assert_eq!(explicit_path("off"), None);
        assert_eq!(
            explicit_path("  /tmp/tui-trace.log  "),
            Some("/tmp/tui-trace.log".to_string())
        );
    }

    #[test]
    fn draw_histogram_p95_is_bounded_approximation() {
        let histogram = [0u64; DRAW_HISTOGRAM_BUCKETS];
        assert_eq!(draw_p95_ns(&histogram), None);
        let mut histogram = [0u64; DRAW_HISTOGRAM_BUCKETS];
        for _ in 0..99 {
            histogram[draw_bucket(500_000)] += 1; // 0.5 ms
        }
        histogram[draw_bucket(20_000_000)] += 1; // 20 ms
        let p95 = draw_p95_ns(&histogram).expect("non-empty histogram");
        assert!(p95 >= 500_000 && p95 < 20_000_000);
    }

    #[test]
    fn turn_sample_carries_frame_scroll_paging_history_and_tags() {
        let start = TraceSnapshot {
            paging: PagingSnapshot {
                page_requests: 1,
                bytes_fetched: 10,
                load_ns_sum: 1_000_000,
                load_errors: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut end_histogram = [0u64; DRAW_HISTOGRAM_BUCKETS];
        end_histogram[draw_bucket(1_000_000)] = 4;
        end_histogram[draw_bucket(6_000_000)] = 1;
        let end = TraceSnapshot {
            draws: 5,
            draw_ns: 15_000_000,
            draw_max_ns: 6_000_000,
            draw_histogram: end_histogram,
            syncs: 2,
            sync_ns: 8_000_000,
            sync_messages: 120,
            sync_bytes: 4096,
            scroll_events: 3,
            scroll_draw_ns: 2_000_000,
            paging: PagingSnapshot {
                page_requests: 5,
                bytes_fetched: 4106,
                load_ns_sum: 9_000_000,
                load_ns_max: 4_000_000,
                load_errors: 1,
                load_cancelled: 1,
                loaded_pages: 3,
                cache_entries: 3,
                cache_bytes: 2048,
                timeline_jumps: 2,
                timeline_jump_ns_sum: 3_000_000,
                timeline_jump_ns_max: 2_000_000,
                loading_wait_ns: 500_000,
            },
            ..Default::default()
        };
        let ctx = PerfTurnContext {
            tags: opencode_util::perf::PerfTags {
                build_version: Some("0.1.20".to_string()),
                model_id: Some("deepseek".to_string()),
                provider_id: Some("opencode-go".to_string()),
                workspace_repo: Some("opencode-modded-rust".to_string()),
                endpoint_kind: Some("hosted".to_string()),
                ..Default::default()
            },
            history: opencode_util::perf::HistoryStats {
                message_count: 120,
                part_count: 240,
                bytes: 8192,
                prompt_count: 60,
            },
        };
        let sample = build_turn_sample("ses_test", start, end, &ctx);
        assert_eq!(sample.record_type, "tui");
        assert_eq!(sample.tui_draw_count, Some(5));
        assert_eq!(sample.tui_draw_max_ms, Some(6.0));
        assert!(sample.tui_draw_p95_ms.is_some());
        assert_eq!(sample.tui_sync_count, Some(2));
        assert_eq!(sample.tui_sync_messages, Some(120));
        assert_eq!(sample.tui_sync_bytes, Some(4096));
        assert_eq!(sample.tui_scroll_events, Some(3));
        assert_eq!(sample.paging_page_requests, Some(4));
        assert_eq!(sample.paging_bytes_fetched, Some(4096));
        assert_eq!(sample.paging_load_errors, Some(1));
        assert_eq!(sample.paging_timeline_jumps, Some(2));
        assert_eq!(sample.history_message_count, Some(120));
        assert_eq!(sample.model_id.as_deref(), Some("deepseek"));
        assert_eq!(sample.provider_id.as_deref(), Some("opencode-go"));
        assert_eq!(
            sample.workspace_repo.as_deref(),
            Some("opencode-modded-rust")
        );
        let json = serde_json::to_string(&sample).unwrap();
        assert!(!json.contains("prompt"));
        assert!(!json.contains("response"));
    }

    #[test]
    fn paging_counters_aggregate_and_bound() {
        let before = paging_snapshot();
        record_page_request();
        record_page_loaded(256, Duration::from_millis(2));
        record_page_loaded(128, Duration::from_millis(5));
        record_load_error();
        record_load_cancelled();
        set_loaded_pages(2);
        set_cache_entries(2, 384);
        record_timeline_jump(Duration::from_millis(3));
        record_loading_wait(Duration::from_millis(1));
        let after = paging_snapshot();
        assert_eq!(after.page_requests.saturating_sub(before.page_requests), 1);
        assert_eq!(
            after.bytes_fetched.saturating_sub(before.bytes_fetched),
            384
        );
        assert!(after.load_ns_max >= 5_000_000);
        assert_eq!(after.load_errors.saturating_sub(before.load_errors), 1);
        assert_eq!(
            after.load_cancelled.saturating_sub(before.load_cancelled),
            1
        );
        assert_eq!(after.loaded_pages, 2);
        assert_eq!(after.cache_entries, 2);
        assert_eq!(after.cache_bytes, 384);
        assert_eq!(
            after.timeline_jumps.saturating_sub(before.timeline_jumps),
            1
        );
        assert!(after.timeline_jump_ns_max >= 3_000_000);
        assert!(after.loading_wait_ns.saturating_sub(before.loading_wait_ns) >= 1_000_000);
    }

    #[test]
    fn writes_header_session_and_samples() {
        // Skip if another test already fixed the global trace path.
        if PATH.get().is_some() {
            return;
        }

        let path = std::env::temp_dir().join(format!(
            "opencode-tui-trace-test-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        std::env::set_var("OPENCODE_TUI_TRACE", &path);

        init();
        sync_session(Some("ses_test123"));
        std::thread::sleep(Duration::from_millis(1300));

        let contents = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        std::env::remove_var("OPENCODE_TUI_TRACE");

        assert!(
            contents.contains("=== trace start"),
            "missing header:\n{}",
            contents
        );
        assert!(
            contents.contains("SESSION set id=ses_test123"),
            "missing session marker:\n{}",
            contents
        );
        assert!(
            contents.contains("SAMPLE"),
            "sampler never wrote:\n{}",
            contents
        );
        assert!(
            contents.contains("session=ses_test123"),
            "samples are not session-tagged:\n{}",
            contents
        );
    }
}
