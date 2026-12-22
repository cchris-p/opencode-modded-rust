//! Persistent workspace-map supervisor (`SCOPE-017`).
//!
//! One [`WorkspaceEngine`] per canonical workspace root is owned by a dedicated
//! worker thread. The worker subscribes to `opencode-watcher`, coalesces
//! add/change/unlink events into a dirty set, and drives incremental engine
//! updates. Queries and other engine work are serialized on the same worker, so
//! no raw pointer is shared and no context is created per call.
//!
//! The supervisor records freshness measurements only. It never decides whether
//! a stale map should fall back (that is the runtime's policy), and it never
//! writes task state.

use std::any::Any;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opencode_types::workspace::{
    is_code_path, is_excluded_dir, path_has_excluded_dir, MapFreshness, MapFreshnessReport,
    ReAnchorResult, WorkspaceSearch, WorkspaceSearchRequest, WorkspaceSearchResponse,
};
use opencode_types::{RetrievalFallbackReason, WorkspaceIntelligenceMapConfig};
use opencode_watcher::{FileEvent, FileWatcher, WatcherConfig, WatcherEvent};

use crate::engine::{
    search_hit_candidate, DeltaEntryView, EngineCounters, MapItemView, PlanNodeInput,
    ReconcileView, SearchHitView, SearchRequest, WorkspaceEngine,
};

/// Default debounce window for coalescing watcher events.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(100);
/// Default idle TTL before an unused map is evicted.
pub const DEFAULT_TTL: Duration = Duration::from_secs(30 * 60);

/// Freshness SLO: watcher-to-apply lag at or below this is `Fresh`.
pub const SLO_WATCHER_LAG_MS: u64 = 1_000;

/// Freshness SLO: an incremental rebuild at or below this is `Fresh`.
pub const SLO_REBUILD_MS: u64 = 500;

/// Environment variable overriding the bounded initial map-build wait.
pub const BUILD_TIMEOUT_ENV: &str = "OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS";

/// Default bounded wait for an initial map build before falling back to generic.
pub const DEFAULT_BUILD_TIMEOUT: Duration = Duration::from_secs(5);

/// Default background reconcile cadence for the persistent map.
pub const DEFAULT_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

/// Derived snapshot cache format version.
const MAP_CACHE_SCHEMA_VERSION: u32 = 1;

/// Resolve the bounded initial map-build timeout override from the environment.
pub fn build_timeout_override_from_env() -> Option<Duration> {
    std::env::var(BUILD_TIMEOUT_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
}

/// Resolve the bounded initial map-build timeout from the environment.
///
/// Unset or invalid values use [`DEFAULT_BUILD_TIMEOUT`]. Zero is allowed and
/// means do not wait at all (useful for tests and diagnostics).
pub fn build_timeout_from_env() -> Duration {
    build_timeout_override_from_env().unwrap_or(DEFAULT_BUILD_TIMEOUT)
}

/// Classify a completed update batch into the shared freshness vocabulary.
///
/// Measurement only: the runtime decides whether `Lagging` warns or `Stale`
/// falls back. A failed update is always `Stale` and keeps the previous map.
pub fn classify_freshness(failed: bool, watcher_lag_ms: u64, rebuild_ms: u64) -> MapFreshness {
    if failed {
        MapFreshness::Stale
    } else if watcher_lag_ms > SLO_WATCHER_LAG_MS || rebuild_ms > SLO_REBUILD_MS {
        MapFreshness::Lagging
    } else {
        MapFreshness::Fresh
    }
}

/// Supervisor/worker error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorError {
    /// The workspace root is missing, not a directory, or the initial map build
    /// failed. Reported explicitly rather than silently degrading.
    Unavailable(String),
    /// The worker thread has stopped.
    WorkerStopped,
    /// A query job failed or panicked.
    JobFailed(String),
    /// The initial map build did not become ready within the bounded wait.
    TimedOut { timeout_ms: u64 },
}

impl std::fmt::Display for SupervisorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(f, "workspace map unavailable: {reason}"),
            Self::WorkerStopped => f.write_str("workspace map worker stopped"),
            Self::JobFailed(reason) => write!(f, "workspace map job failed: {reason}"),
            Self::TimedOut { timeout_ms } => write!(
                f,
                "workspace map unavailable: initial build timed out after {timeout_ms}ms \
                 (freshness=unknown; build continues in background)"
            ),
        }
    }
}

impl std::error::Error for SupervisorError {}

type BoxedJob = Box<dyn FnOnce(&mut WorkspaceEngine) -> Box<dyn Any + Send> + Send + 'static>;
type BoxedReply = Sender<Result<Box<dyn Any + Send>, SupervisorError>>;

enum InitStatus {
    Pending,
    Ready,
    Failed(SupervisorError),
}

/// Readiness state shared between the map worker and callers waiting on the
/// initial build. Callers wait with a bounded timeout; the worker keeps running
/// after a timeout so later turns can use the map once it is ready.
struct InitState {
    status: Mutex<InitStatus>,
    ready: Condvar,
}

impl InitState {
    fn new() -> Self {
        Self {
            status: Mutex::new(InitStatus::Pending),
            ready: Condvar::new(),
        }
    }

    fn complete_ready(&self) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *status = InitStatus::Ready;
        self.ready.notify_all();
    }

    fn complete_failed(&self, error: SupervisorError) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *status = InitStatus::Failed(error);
        self.ready.notify_all();
    }

    fn wait_ready(&self, timeout: Option<Duration>) -> Result<(), SupervisorError> {
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            match &*status {
                InitStatus::Ready => return Ok(()),
                InitStatus::Failed(error) => return Err(error.clone()),
                InitStatus::Pending => {}
            }
            match deadline {
                None => {
                    status = self
                        .ready
                        .wait(status)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
                Some(deadline) => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(SupervisorError::TimedOut {
                            timeout_ms: timeout
                                .map(|timeout| timeout.as_millis() as u64)
                                .unwrap_or(0),
                        });
                    }
                    let (next, wait_result) = self
                        .ready
                        .wait_timeout(status, deadline - now)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    status = next;
                    if wait_result.timed_out() && matches!(*status, InitStatus::Pending) {
                        return Err(SupervisorError::TimedOut {
                            timeout_ms: timeout
                                .map(|timeout| timeout.as_millis() as u64)
                                .unwrap_or(0),
                        });
                    }
                }
            }
        }
    }
}

struct CommandMsg {
    job: BoxedJob,
    reply: BoxedReply,
}

enum MapEvent {
    File(WatcherEvent),
    Command(CommandMsg),
    Shutdown,
}

/// One persistent map, owned by its worker thread.
pub struct MapEntry {
    root: PathBuf,
    sender: Sender<MapEvent>,
    worker: Mutex<Option<JoinHandle<()>>>,
    refs: AtomicUsize,
    last_used: Mutex<Instant>,
    freshness: Arc<RwLock<MapFreshnessReport>>,
    init: Arc<InitState>,
}

impl MapEntry {
    /// Canonical workspace root this map owns.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Wait for the initial build to become ready, optionally bounded.
    pub fn wait_ready(&self, timeout: Option<Duration>) -> Result<(), SupervisorError> {
        self.init.wait_ready(timeout)
    }

    /// Latest recorded freshness measurement.
    pub fn freshness(&self) -> MapFreshnessReport {
        self.freshness
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Record the re-anchor result of a projected plan node (measurement only).
    pub fn record_re_anchor(&self, result: ReAnchorResult) {
        self.freshness
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .re_anchor = Some(result);
    }

    /// Materialize one projected plan node into the persistent map.
    pub fn materialize_plan_node(
        &self,
        task_id: String,
        input: PlanNodeInput,
    ) -> Result<(), SupervisorError> {
        self.with_engine(move |engine| engine.materialize_plan_node(&task_id, &input))
    }

    /// Run a closure against the worker-owned engine.
    ///
    /// The closure runs on the map's single worker thread, which serializes all
    /// engine access. It must be `Send` and `'static`; it must not block on this
    /// map again (that would deadlock the worker).
    pub fn with_engine<R, F>(&self, f: F) -> Result<R, SupervisorError>
    where
        F: FnOnce(&mut WorkspaceEngine) -> R + Send + 'static,
        R: Send + 'static,
    {
        let (reply_tx, reply_rx) = mpsc::channel();
        let job: BoxedJob = Box::new(move |engine| Box::new(f(engine)) as Box<dyn Any + Send>);
        self.sender
            .send(MapEvent::Command(CommandMsg {
                job,
                reply: reply_tx,
            }))
            .map_err(|_| SupervisorError::WorkerStopped)?;
        let boxed = reply_rx
            .recv()
            .map_err(|_| SupervisorError::WorkerStopped)??;
        boxed
            .downcast::<R>()
            .map(|value| *value)
            .map_err(|_| SupervisorError::JobFailed("job returned an unexpected type".into()))
    }

    /// Incremental rebuild counters from the worker-owned engine.
    pub fn counters(&self) -> Result<EngineCounters, SupervisorError> {
        self.with_engine(|engine| engine.counters())
    }

    /// Tiered search over the persistent map.
    pub fn search(&self, request: SearchRequest) -> Result<Vec<SearchHitView>, SupervisorError> {
        self.with_engine(move |engine| engine.search(request).map_err(|error| error.0))?
            .map_err(SupervisorError::JobFailed)
    }

    /// Delta slice from the persistent map.
    pub fn delta(
        &self,
        task_id: Option<String>,
        stage: String,
    ) -> Result<Vec<DeltaEntryView>, SupervisorError> {
        self.with_engine(move |engine| engine.delta(task_id.as_deref(), &stage))
    }

    /// Resolve slice from the persistent map.
    pub fn resolve(
        &self,
        task_id: Option<String>,
        stage: String,
    ) -> Result<Vec<MapItemView>, SupervisorError> {
        self.with_engine(move |engine| engine.resolve(task_id.as_deref(), &stage))
    }

    /// Duplicate clusters from the persistent map.
    pub fn duplicates(&self, scope: Option<String>) -> Result<Vec<MapItemView>, SupervisorError> {
        self.with_engine(move |engine| engine.duplicates(scope.as_deref()))
    }

    /// Observability slice from the persistent map.
    pub fn observability(&self, symbol: String) -> Result<Vec<MapItemView>, SupervisorError> {
        self.with_engine(move |engine| engine.observability(&symbol))
    }

    /// Change-impact slice from the persistent map.
    pub fn change_impact(&self, files: Vec<String>) -> Result<Vec<MapItemView>, SupervisorError> {
        self.with_engine(move |engine| engine.change_impact(&files))
    }

    /// Reconcile materialized plan nodes against parsed state.
    pub fn reconcile_plan_nodes(&self) -> Result<Vec<ReconcileView>, SupervisorError> {
        self.with_engine(|engine| engine.reconcile_plan_nodes())
    }

    fn shutdown(&self) {
        let handle = self
            .worker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = handle {
            let _ = self.sender.send(MapEvent::Shutdown);
            let _ = handle.join();
        }
    }
}

/// Handle to a persistent map. Dropping it releases one reference; the map stays
/// resident until the registry's idle eviction or shutdown.
pub struct MapHandle {
    entry: Arc<MapEntry>,
}

impl MapHandle {
    pub fn root(&self) -> &Path {
        self.entry.root()
    }

    pub fn freshness(&self) -> MapFreshnessReport {
        self.entry.freshness()
    }

    pub fn counters(&self) -> Result<EngineCounters, SupervisorError> {
        self.entry.counters()
    }

    pub fn search(&self, request: SearchRequest) -> Result<Vec<SearchHitView>, SupervisorError> {
        self.entry.search(request)
    }

    pub fn delta(
        &self,
        task_id: Option<String>,
        stage: String,
    ) -> Result<Vec<DeltaEntryView>, SupervisorError> {
        self.entry.delta(task_id, stage)
    }

    pub fn resolve(
        &self,
        task_id: Option<String>,
        stage: String,
    ) -> Result<Vec<MapItemView>, SupervisorError> {
        self.entry.resolve(task_id, stage)
    }

    pub fn duplicates(&self, scope: Option<String>) -> Result<Vec<MapItemView>, SupervisorError> {
        self.entry.duplicates(scope)
    }

    pub fn observability(&self, symbol: String) -> Result<Vec<MapItemView>, SupervisorError> {
        self.entry.observability(symbol)
    }

    pub fn change_impact(&self, files: Vec<String>) -> Result<Vec<MapItemView>, SupervisorError> {
        self.entry.change_impact(files)
    }

    pub fn reconcile_plan_nodes(&self) -> Result<Vec<ReconcileView>, SupervisorError> {
        self.entry.reconcile_plan_nodes()
    }

    pub fn record_re_anchor(&self, result: ReAnchorResult) {
        self.entry.record_re_anchor(result);
    }

    pub fn materialize_plan_node(
        &self,
        task_id: String,
        input: PlanNodeInput,
    ) -> Result<(), SupervisorError> {
        self.entry.materialize_plan_node(task_id, input)
    }

    /// True when both handles point at the same worker-owned map.
    pub fn is_same_map(&self, other: &MapHandle) -> bool {
        Arc::ptr_eq(&self.entry, &other.entry)
    }
}

impl std::fmt::Debug for MapHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapHandle")
            .field("root", &self.entry.root)
            .finish()
    }
}

impl std::ops::Deref for MapHandle {
    type Target = MapEntry;

    fn deref(&self) -> &Self::Target {
        &self.entry
    }
}

impl Drop for MapHandle {
    fn drop(&mut self) {
        self.entry.refs.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One map per canonical workspace root, with idle eviction and shutdown.
pub struct WorkspaceMapRegistry {
    maps: Mutex<HashMap<PathBuf, Arc<MapEntry>>>,
    config: RwLock<RegistryRuntimeConfig>,
}

#[derive(Debug, Clone)]
struct RegistryRuntimeConfig {
    debounce: Duration,
    ttl: Duration,
    refresh_interval: Duration,
    build_timeout: Duration,
    relevant_roots: HashMap<PathBuf, Vec<PathBuf>>,
}

impl Default for WorkspaceMapRegistry {
    fn default() -> Self {
        Self::new(DEFAULT_DEBOUNCE, DEFAULT_TTL)
    }
}

impl WorkspaceMapRegistry {
    pub fn new(debounce: Duration, ttl: Duration) -> Self {
        Self {
            maps: Mutex::new(HashMap::new()),
            config: RwLock::new(RegistryRuntimeConfig {
                debounce,
                ttl,
                refresh_interval: DEFAULT_REFRESH_INTERVAL,
                build_timeout: DEFAULT_BUILD_TIMEOUT,
                relevant_roots: HashMap::new(),
            }),
        }
    }

    /// Apply validated map settings for one workspace root and its configured
    /// relevant repo roots.
    pub fn configure_workspace(
        &self,
        workspace_root: &str,
        map_config: &WorkspaceIntelligenceMapConfig,
    ) {
        let config = map_config.normalized();
        let canonical =
            canonical_root(workspace_root).unwrap_or_else(|_| PathBuf::from(workspace_root));
        let mut relevant = Vec::new();
        for raw in &config.relevant_repos {
            let candidate = PathBuf::from(raw);
            let candidate = if candidate.is_absolute() {
                candidate
            } else {
                canonical.join(candidate)
            };
            match std::fs::canonicalize(&candidate) {
                Ok(path) if path.is_dir() && path != canonical => {
                    if !relevant.contains(&path) {
                        relevant.push(path);
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        path = %candidate.display(),
                        %error,
                        "scopemux: ignoring unavailable relevant repo root"
                    );
                }
            }
        }
        let mut runtime = self
            .config
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        runtime.debounce = Duration::from_millis(config.debounce_ms.max(1));
        runtime.ttl = Duration::from_millis(config.idle_ttl_ms.max(1));
        runtime.refresh_interval = Duration::from_millis(config.refresh_interval_ms);
        runtime.build_timeout = Duration::from_millis(config.build_timeout_ms);
        runtime.relevant_roots.insert(canonical, relevant);
    }

    /// Workspace root plus configured relevant roots, in query order.
    pub fn configured_roots(&self, workspace_root: &str) -> Vec<PathBuf> {
        let canonical =
            canonical_root(workspace_root).unwrap_or_else(|_| PathBuf::from(workspace_root));
        let mut roots = vec![canonical.clone()];
        let runtime = self
            .config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(relevant) = runtime.relevant_roots.get(&canonical) {
            for root in relevant {
                if !roots.contains(root) {
                    roots.push(root.clone());
                }
            }
        }
        roots
    }

    /// Configured bounded initial build wait.
    pub fn build_timeout(&self) -> Duration {
        self.config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .build_timeout
    }

    /// Configured refresh interval (`Duration::ZERO` disables periodic tick).
    pub fn refresh_interval(&self) -> Duration {
        self.config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .refresh_interval
    }

    /// Acquire the persistent map for `root`, waiting unbounded for readiness.
    ///
    /// Prefer [`Self::acquire_with_timeout`] on runtime paths so a slow initial
    /// build cannot block a prompt turn.
    pub fn acquire(&self, root: &str) -> Result<MapHandle, SupervisorError> {
        self.acquire_with_timeout(root, None)
    }

    /// Acquire the persistent map for `root`, creating it on first use.
    ///
    /// The registry entry is registered before the initial build finishes, so a
    /// caller that times out leaves the worker building in the background for
    /// later turns. Creation or build failure is returned explicitly; a timeout
    /// returns [`SupervisorError::TimedOut`] and keeps the entry alive.
    pub fn acquire_with_timeout(
        &self,
        root: &str,
        timeout: Option<Duration>,
    ) -> Result<MapHandle, SupervisorError> {
        let canonical = canonical_root(root)?;
        self.sweep_idle();
        let entry = {
            let mut maps = self
                .maps
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(entry) = maps.get(&canonical) {
                entry.refs.fetch_add(1, Ordering::AcqRel);
                *entry
                    .last_used
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
                entry.clone()
            } else {
                let entry = self.spawn_map(canonical.clone())?;
                entry.refs.store(1, Ordering::Release);
                maps.insert(canonical.clone(), entry.clone());
                entry
            }
        };

        let handle = MapHandle {
            entry: entry.clone(),
        };
        match entry.wait_ready(timeout) {
            Ok(()) => Ok(handle),
            Err(error) => {
                drop(handle);
                if !matches!(error, SupervisorError::TimedOut { .. }) {
                    self.remove_failed(&canonical, &entry);
                }
                Err(error)
            }
        }
    }

    fn remove_failed(&self, root: &PathBuf, failed: &Arc<MapEntry>) {
        let removed = {
            let mut maps = self
                .maps
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if maps
                .get(root)
                .is_some_and(|entry| Arc::ptr_eq(entry, failed))
            {
                maps.remove(root)
            } else {
                None
            }
        };
        if let Some(entry) = removed {
            entry.shutdown();
        }
    }

    /// Number of resident maps (primarily for tests/observability).
    pub fn len(&self) -> usize {
        self.maps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Evict maps with no live handles idle for at least `ttl`.
    ///
    /// Passed explicitly so callers/tests can sweep with a zero TTL.
    pub fn sweep(&self, ttl: Duration) {
        let now = Instant::now();
        let mut maps = self
            .maps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let expired: Vec<PathBuf> = maps
            .iter()
            .filter(|(_, entry)| {
                entry.refs.load(Ordering::Acquire) == 0
                    && now.saturating_duration_since(
                        *entry
                            .last_used
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()),
                    ) >= ttl
            })
            .map(|(root, _)| root.clone())
            .collect();
        for root in expired {
            if let Some(entry) = maps.remove(&root) {
                entry.shutdown();
            }
        }
    }

    /// Evict idle maps using the registry's configured TTL.
    pub fn sweep_idle(&self) {
        let ttl = self
            .config
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .ttl;
        self.sweep(ttl);
    }

    /// Stop every map and join its worker.
    pub fn shutdown(&self) {
        let entries: Vec<Arc<MapEntry>> = {
            let mut maps = self
                .maps
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            maps.drain().map(|(_, entry)| entry).collect()
        };
        for entry in entries {
            entry.shutdown();
        }
    }

    fn spawn_map(&self, root: PathBuf) -> Result<Arc<MapEntry>, SupervisorError> {
        let (event_tx, event_rx) = mpsc::channel();
        let init = Arc::new(InitState::new());
        let freshness = Arc::new(RwLock::new(MapFreshnessReport::default()));

        let worker_root = root.clone();
        let worker_events = event_tx.clone();
        let worker_freshness = freshness.clone();
        let worker_init = init.clone();
        let (debounce, refresh_interval) = {
            let config = self
                .config
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (config.debounce, config.refresh_interval)
        };
        let worker = thread::Builder::new()
            .name(format!("scopemux-map:{}", root.display()))
            .spawn(move || {
                worker_main(
                    worker_root,
                    worker_events,
                    event_rx,
                    worker_freshness,
                    debounce,
                    refresh_interval,
                    worker_init,
                )
            })
            .map_err(|error| {
                SupervisorError::Unavailable(format!("worker spawn failed: {error}"))
            })?;

        Ok(Arc::new(MapEntry {
            root,
            sender: event_tx,
            worker: Mutex::new(Some(worker)),
            refs: AtomicUsize::new(0),
            last_used: Mutex::new(Instant::now()),
            freshness,
            init,
        }))
    }
}

impl Drop for WorkspaceMapRegistry {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// `WorkspaceSearch` capability backed by the shared registry.
///
/// The tool receives this through `ToolContext`; it only sees the neutral trait
/// and never FFI, model strings, or the registry itself.
pub struct RegistryWorkspaceSearch {
    registry: Arc<WorkspaceMapRegistry>,
}

impl RegistryWorkspaceSearch {
    pub fn new(registry: Arc<WorkspaceMapRegistry>) -> Self {
        Self { registry }
    }
}

impl WorkspaceSearch for RegistryWorkspaceSearch {
    fn search_code(&self, request: &WorkspaceSearchRequest) -> WorkspaceSearchResponse {
        let timeout =
            build_timeout_override_from_env().unwrap_or_else(|| self.registry.build_timeout());
        let roots = self.registry.configured_roots(&request.workspace_root);
        let mut candidates: Vec<opencode_types::RetrievalCandidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut freshness = MapFreshness::Unknown;
        let mut any_map = false;

        for (index, root) in roots.iter().enumerate() {
            let root_string = root.to_string_lossy().to_string();
            let Ok(map) = self
                .registry
                .acquire_with_timeout(&root_string, Some(timeout))
            else {
                continue;
            };
            any_map = true;
            if index == 0 {
                freshness = map.freshness().state;
            }
            let Ok(hits) = map.search(SearchRequest {
                query: request.query.clone(),
                anchor_file: None,
                max_hits: request.max_results,
            }) else {
                continue;
            };
            for hit in hits {
                let Some(candidate) = search_hit_candidate(hit) else {
                    continue;
                };
                let key = format!(
                    "{}|{}|{}",
                    candidate.path,
                    candidate.symbol.as_deref().unwrap_or(""),
                    candidate.block_id.as_deref().unwrap_or("")
                );
                if seen.insert(key) {
                    candidates.push(candidate);
                }
            }
        }

        candidates.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.path.cmp(&right.path))
                .then_with(|| left.symbol.cmp(&right.symbol))
        });
        candidates.truncate(request.max_results);
        let fallback_reason = if candidates.is_empty() {
            if any_map {
                Some(RetrievalFallbackReason::NoMatches)
            } else {
                Some(RetrievalFallbackReason::ProviderUnavailable)
            }
        } else {
            None
        };
        if !any_map {
            freshness = MapFreshness::Unknown;
        }
        WorkspaceSearchResponse {
            candidates,
            freshness,
            fallback_reason,
        }
    }
}

fn canonical_root(root: &str) -> Result<PathBuf, SupervisorError> {
    let path = std::fs::canonicalize(root).map_err(|error| {
        SupervisorError::Unavailable(format!("cannot canonicalize {root}: {error}"))
    })?;
    if !path.is_dir() {
        return Err(SupervisorError::Unavailable(format!(
            "{root} is not a directory"
        )));
    }
    Ok(path)
}

fn fnv1a_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn file_fingerprints(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut files = Vec::new();
    discover_supported_files(root, root, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let hash = std::fs::read(&path)
                .map(|bytes| fnv1a_bytes(&bytes))
                .unwrap_or(0);
            (path, hash)
        })
        .collect()
}

fn cache_dir_for(root: &Path) -> Option<PathBuf> {
    let cache = dirs::cache_dir()?;
    let root_key = format!("{:016x}", fnv1a_bytes(root.to_string_lossy().as_bytes()));
    Some(
        cache
            .join("opencode")
            .join("scopemux")
            .join("maps")
            .join(root_key),
    )
}

fn cache_key(root: &Path) -> String {
    format!(
        "v{}|{}|{}|{}",
        MAP_CACHE_SCHEMA_VERSION,
        env!("CARGO_PKG_VERSION"),
        env!("SCOPEMUX_QUERIES_KEY"),
        root.to_string_lossy()
    )
}

fn cache_manifest_path(dir: &Path) -> PathBuf {
    dir.join("manifest.txt")
}

fn cache_snapshot_path(dir: &Path) -> PathBuf {
    dir.join("snapshot.bin")
}

fn read_cache_manifest(root: &Path, dir: &Path) -> Option<Vec<(PathBuf, u64)>> {
    let text = std::fs::read_to_string(cache_manifest_path(dir)).ok()?;
    let mut lines = text.lines();
    let key_line = lines.next()?;
    if key_line != format!("key={}", cache_key(root)) {
        return None;
    }
    let mut files = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        if parts.next()? != "file" {
            return None;
        }
        let hash = u64::from_str_radix(parts.next()?, 16).ok()?;
        let path = PathBuf::from(parts.next()?);
        files.push((path, hash));
    }
    Some(files)
}

fn write_cache_manifest(root: &Path, dir: &Path, files: &[(PathBuf, u64)]) -> bool {
    let mut text = format!("key={}\n", cache_key(root));
    for (path, hash) in files {
        text.push_str(&format!(
            "file\t{:016x}\t{}\n",
            hash,
            path.to_string_lossy()
        ));
    }
    let temp = dir.join(format!(".manifest-{}.tmp", std::process::id()));
    if std::fs::write(&temp, text).is_err() {
        let _ = std::fs::remove_file(&temp);
        return false;
    }
    if std::fs::rename(&temp, cache_manifest_path(dir)).is_err() {
        let _ = std::fs::remove_file(&temp);
        return false;
    }
    true
}

fn try_restore_from_cache(
    engine: &mut WorkspaceEngine,
    root: &Path,
) -> Option<Vec<(PathBuf, u64)>> {
    let dir = cache_dir_for(root)?;
    let manifest = read_cache_manifest(root, &dir)?;
    let current = file_fingerprints(root);
    if manifest != current {
        return None;
    }
    let snapshot = cache_snapshot_path(&dir);
    if !snapshot.is_file() {
        return None;
    }
    if engine.load_derived_snapshot(&snapshot.to_string_lossy()) {
        tracing::debug!(
            root = %root.display(),
            files = current.len(),
            "scopemux supervisor: restored derived map cache"
        );
        Some(current)
    } else {
        tracing::warn!(
            root = %root.display(),
            "scopemux supervisor: derived map cache load failed; rebuilding"
        );
        None
    }
}

fn save_derived_cache(engine: &WorkspaceEngine, root: &Path) {
    let Some(dir) = cache_dir_for(root) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let files = file_fingerprints(root);
    let snapshot = cache_snapshot_path(&dir);
    let temp_snapshot = dir.join(format!(".snapshot-{}.tmp", std::process::id()));
    if !engine.save_derived_snapshot(&temp_snapshot.to_string_lossy()) {
        let _ = std::fs::remove_file(&temp_snapshot);
        return;
    }
    if std::fs::rename(&temp_snapshot, &snapshot).is_err() {
        let _ = std::fs::remove_file(&temp_snapshot);
        return;
    }
    let _ = write_cache_manifest(root, &dir, &files);
}

fn set_fresh_report(
    freshness: &RwLock<MapFreshnessReport>,
    revision: u64,
    duration_ms: u64,
    watcher_lag_ms: Option<u64>,
) {
    let mut report = freshness
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let prior_re_anchor = report.re_anchor;
    report.state = MapFreshness::Fresh;
    report.last_revision = Some(revision);
    report.dirty_set_size = 0;
    report.watcher_lag_ms = watcher_lag_ms;
    report.last_rebuild_duration_ms = Some(duration_ms);
    report.re_anchor = prior_re_anchor;
}

fn mark_stale(freshness: &RwLock<MapFreshnessReport>) {
    let mut report = freshness
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    report.state = MapFreshness::Stale;
}

fn populate_engine_from_source(
    engine: &mut WorkspaceEngine,
    root: &Path,
) -> Result<Vec<PathBuf>, SupervisorError> {
    let mut files = Vec::new();
    discover_supported_files(root, root, &mut files);
    for file in &files {
        engine.add_file(&file.to_string_lossy());
    }
    if !engine.parse_all() {
        return Err(SupervisorError::Unavailable(
            "initial project parse failed".to_string(),
        ));
    }
    if !engine.resolve_references() {
        tracing::warn!("scopemux supervisor: reference resolution returned false");
    }
    if !engine.rebuild_ir() || !engine.rebuild_info_blocks() {
        return Err(SupervisorError::Unavailable(
            "initial map build failed".to_string(),
        ));
    }
    Ok(files)
}

fn rebuild_full_engine(
    engine: &mut WorkspaceEngine,
    root: &Path,
    freshness: &RwLock<MapFreshnessReport>,
) -> Result<Vec<PathBuf>, SupervisorError> {
    let started = Instant::now();
    let prior_revision = freshness
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last_revision
        .unwrap_or(0);
    let mut fresh_engine = WorkspaceEngine::open(&root.to_string_lossy())
        .map_err(|error| SupervisorError::Unavailable(error.0))?;
    let files = populate_engine_from_source(&mut fresh_engine, root)?;
    *engine = fresh_engine;
    set_fresh_report(
        freshness,
        prior_revision + 1,
        started.elapsed().as_millis() as u64,
        Some(0),
    );
    save_derived_cache(engine, root);
    Ok(files)
}

fn run_periodic_reconcile(
    engine: &mut WorkspaceEngine,
    root: &Path,
    known_files: &mut BTreeSet<PathBuf>,
    restored: &mut bool,
    restored_files: &mut Option<Vec<(PathBuf, u64)>>,
    freshness: &RwLock<MapFreshnessReport>,
) {
    let started = Instant::now();
    if *restored {
        let current = file_fingerprints(root);
        let unchanged = restored_files
            .as_ref()
            .is_some_and(|cached| *cached == current);
        if unchanged {
            let next_revision = freshness
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .last_revision
                .unwrap_or(0)
                + 1;
            set_fresh_report(
                freshness,
                next_revision,
                started.elapsed().as_millis() as u64,
                Some(0),
            );
            return;
        }
        match rebuild_full_engine(engine, root, freshness) {
            Ok(files) => {
                *restored = false;
                *restored_files = None;
                *known_files = files.into_iter().collect();
            }
            Err(error) => {
                tracing::warn!(%error, "scopemux supervisor: periodic rebuild failed");
                mark_stale(freshness);
            }
        }
        return;
    }

    let mut current_files = Vec::new();
    discover_supported_files(root, root, &mut current_files);
    let current_set: BTreeSet<PathBuf> = current_files.iter().cloned().collect();
    let mut applied = false;
    let mut failed = false;
    for file in &current_files {
        match engine.update_file(&file.to_string_lossy()) {
            Ok(changed) => applied |= changed,
            Err(error) => {
                failed = true;
                tracing::warn!(path = %file.display(), %error, "scopemux supervisor: periodic update failed");
            }
        }
    }
    for old in known_files.iter() {
        if !current_set.contains(old) && engine.remove_file(&old.to_string_lossy()).is_ok() {
            applied = true;
        }
    }
    let rebuild_started = Instant::now();
    if applied && !engine.rebuild_ir() {
        failed = true;
    }
    if applied && !engine.rebuild_info_blocks() {
        failed = true;
    }
    let rebuild_ms = rebuild_started.elapsed().as_millis() as u64;
    if applied && !failed {
        save_derived_cache(engine, root);
    }
    let next_revision = freshness
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last_revision
        .unwrap_or(0)
        + 1;
    let mut report = freshness
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let prior_re_anchor = report.re_anchor;
    report.state = classify_freshness(failed, 0, rebuild_ms);
    report.last_revision = Some(next_revision);
    report.dirty_set_size = 0;
    report.watcher_lag_ms = Some(0);
    report.last_rebuild_duration_ms = Some(rebuild_ms);
    report.re_anchor = prior_re_anchor;
    *known_files = current_set;
}

fn worker_main(
    root: PathBuf,
    event_tx: Sender<MapEvent>,
    event_rx: Receiver<MapEvent>,
    freshness: Arc<RwLock<MapFreshnessReport>>,
    debounce: Duration,
    refresh_interval: Duration,
    init: Arc<InitState>,
) {
    let mut engine = match WorkspaceEngine::open(&root.to_string_lossy()) {
        Ok(engine) => engine,
        Err(error) => {
            init.complete_failed(SupervisorError::Unavailable(error.0));
            return;
        }
    };

    let watcher_config = WatcherConfig {
        debounce_ms: debounce.as_millis().max(1) as u64,
        ..WatcherConfig::default()
    };
    let watcher = match FileWatcher::new(watcher_config) {
        Ok(watcher) => watcher,
        Err(error) => {
            init.complete_failed(SupervisorError::Unavailable(format!(
                "watcher create failed: {error}"
            )));
            return;
        }
    };
    if let Err(error) = watcher.watch(&root) {
        init.complete_failed(SupervisorError::Unavailable(format!(
            "watcher failed for {}: {error}",
            root.display()
        )));
        return;
    }

    // Bridge the tokio broadcast into the worker's std channel.
    let mut broadcast_rx = watcher.subscribe();
    let bridge_tx = event_tx.clone();
    thread::Builder::new()
        .name(format!("scopemux-map-watch:{}", root.display()))
        .spawn(move || loop {
            match broadcast_rx.blocking_recv() {
                Ok(event) => {
                    if bridge_tx.send(MapEvent::File(event)).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        })
        .ok();

    let restore_started = Instant::now();
    let mut restored_files = try_restore_from_cache(&mut engine, &root);
    let mut restored = restored_files.is_some();
    let mut known_files: BTreeSet<PathBuf> = if let Some(files) = &restored_files {
        files.iter().map(|(path, _)| path.clone()).collect()
    } else {
        match build_initial(&mut engine, &root, &freshness) {
            Ok(files) => files.into_iter().collect(),
            Err(error) => {
                let mut report = freshness
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                report.state = MapFreshness::Unknown;
                drop(report);
                init.complete_failed(error);
                return;
            }
        }
    };
    if restored {
        set_fresh_report(
            &freshness,
            1,
            restore_started.elapsed().as_millis() as u64,
            None,
        );
    }
    init.complete_ready();

    let mut next_reconcile = if refresh_interval.is_zero() {
        None
    } else {
        Some(Instant::now() + refresh_interval)
    };

    loop {
        let first = if let Some(deadline) = next_reconcile {
            let now = Instant::now();
            if now >= deadline {
                run_periodic_reconcile(
                    &mut engine,
                    &root,
                    &mut known_files,
                    &mut restored,
                    &mut restored_files,
                    &freshness,
                );
                next_reconcile = Some(Instant::now() + refresh_interval);
                continue;
            }
            match event_rx.recv_timeout(deadline - now) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    run_periodic_reconcile(
                        &mut engine,
                        &root,
                        &mut known_files,
                        &mut restored,
                        &mut restored_files,
                        &freshness,
                    );
                    next_reconcile = Some(Instant::now() + refresh_interval);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match event_rx.recv() {
                Ok(event) => event,
                Err(_) => break,
            }
        };

        match first {
            MapEvent::Shutdown => break,
            MapEvent::Command(command) => handle_command(&mut engine, command),
            MapEvent::File(event) => {
                let mut batch = vec![(event, Instant::now())];
                let deadline = Instant::now() + debounce;
                let mut commands = Vec::new();
                let mut shutdown = false;
                loop {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    match event_rx.recv_timeout(deadline - now) {
                        Ok(MapEvent::File(event)) => batch.push((event, Instant::now())),
                        Ok(MapEvent::Command(command)) => commands.push(command),
                        Ok(MapEvent::Shutdown) => {
                            shutdown = true;
                            break;
                        }
                        Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                            break;
                        }
                    }
                }
                if restored {
                    match rebuild_full_engine(&mut engine, &root, &freshness) {
                        Ok(files) => {
                            known_files = files.into_iter().collect();
                            restored = false;
                            restored_files = None;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "scopemux supervisor: rebuild after cached map change failed");
                            mark_stale(&freshness);
                        }
                    }
                } else {
                    for (watcher_event, _) in &batch {
                        if !is_code_path(&watcher_event.file.to_string_lossy())
                            || is_ignored(&root, &watcher_event.file)
                        {
                            continue;
                        }
                        match watcher_event.event {
                            FileEvent::Add | FileEvent::Change => {
                                known_files.insert(watcher_event.file.clone());
                            }
                            FileEvent::Unlink => {
                                known_files.remove(&watcher_event.file);
                            }
                        }
                    }
                    apply_file_batch(&mut engine, &root, batch, &freshness);
                }
                for command in commands {
                    handle_command(&mut engine, command);
                }
                if shutdown {
                    break;
                }
            }
        }
    }
}

fn build_initial(
    engine: &mut WorkspaceEngine,
    root: &Path,
    freshness: &RwLock<MapFreshnessReport>,
) -> Result<Vec<PathBuf>, SupervisorError> {
    let started = Instant::now();
    let files = populate_engine_from_source(engine, root)?;
    set_fresh_report(freshness, 1, started.elapsed().as_millis() as u64, None);
    save_derived_cache(engine, root);
    Ok(files)
}

fn discover_supported_files(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if name.starts_with('.') || is_excluded_dir(&name) {
                continue;
            }
            discover_supported_files(&path, root, out);
        } else if file_type.is_file() {
            let path_text = path.to_string_lossy();
            if is_code_path(&path_text) && !is_ignored(root, &path) {
                out.push(path);
            }
        }
    }
}

fn is_ignored(root: &Path, path: &Path) -> bool {
    if path_has_excluded_dir(path) {
        return true;
    }
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| name.starts_with('.'))
    })
}

fn apply_file_batch(
    engine: &mut WorkspaceEngine,
    root: &Path,
    batch: Vec<(WatcherEvent, Instant)>,
    freshness: &RwLock<MapFreshnessReport>,
) {
    if batch.is_empty() {
        return;
    }
    let started = batch
        .iter()
        .map(|(_, at)| *at)
        .min()
        .unwrap_or_else(Instant::now);

    // Coalesce to the last event per path and drop ignored/non-code paths.
    let mut events: HashMap<PathBuf, FileEvent> = HashMap::new();
    for (event, _) in batch {
        if !is_code_path(&event.file.to_string_lossy()) || is_ignored(root, &event.file) {
            continue;
        }
        events.insert(event.file, event.event);
    }
    if events.is_empty() {
        return;
    }

    let dirty_set_size = events.len();
    tracing::debug!(
        dirty_set_size,
        "scopemux supervisor: applying coalesced batch"
    );
    let mut failed = false;
    let mut applied = false;
    for (path, event) in &events {
        let path = path.to_string_lossy();
        match event {
            FileEvent::Add | FileEvent::Change => {
                if !Path::new(path.as_ref()).exists() {
                    // Some watcher backends report a delete as a modify/change.
                    let _ = engine.remove_file(&path);
                    applied = true;
                    continue;
                }
                match engine.update_file(&path) {
                    Ok(changed) => applied |= changed,
                    Err(error) => {
                        failed = true;
                        tracing::warn!(
                            path = %path,
                            "scopemux supervisor: incremental update failed: {error}"
                        );
                    }
                }
            }
            FileEvent::Unlink => {
                // A removed file that was never in the map is not an error.
                let _ = engine.remove_file(&path);
                applied = true;
            }
        }
    }

    let rebuild_started = Instant::now();
    if applied && !engine.rebuild_ir() {
        failed = true;
        tracing::warn!("scopemux supervisor: incremental IR rebuild failed");
    }
    if applied && !engine.rebuild_info_blocks() {
        failed = true;
        tracing::warn!("scopemux supervisor: incremental InfoBlock rebuild failed");
    }
    if applied && !failed {
        save_derived_cache(engine, root);
    }
    let rebuild_duration = rebuild_started.elapsed();

    let lag_ms = started.elapsed().as_millis() as u64;
    let rebuild_ms = rebuild_duration.as_millis() as u64;
    let mut report = freshness
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let prior_re_anchor = report.re_anchor;
    let revision = report.last_revision.unwrap_or(0) + 1;
    report.state = classify_freshness(failed, lag_ms, rebuild_ms);
    report.last_revision = Some(revision);
    report.dirty_set_size = 0;
    report.watcher_lag_ms = Some(lag_ms);
    report.last_rebuild_duration_ms = Some(rebuild_ms);
    report.re_anchor = prior_re_anchor;
}

fn handle_command(engine: &mut WorkspaceEngine, command: CommandMsg) {
    let result = (command.job)(engine);
    let _ = command.reply.send(Ok(result));
}

/// Serialize native tests: the C core keeps process-global parser/query state and
/// is not safe for concurrent use.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::native_test_lock;
    use std::fs;

    fn write(dir: &Path, name: &str, content: &str) {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn wait_until(mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if condition() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("condition not met before timeout");
    }

    fn search(handle: &MapHandle, query: &str) -> Vec<SearchHitView> {
        handle
            .search(SearchRequest {
                query: query.to_string(),
                anchor_file: None,
                max_hits: 20,
            })
            .expect("search should succeed")
    }

    #[test]
    fn freshness_classification_matches_the_slo() {
        assert_eq!(classify_freshness(false, 0, 0), MapFreshness::Fresh);
        assert_eq!(
            classify_freshness(false, SLO_WATCHER_LAG_MS + 1, 0),
            MapFreshness::Lagging
        );
        assert_eq!(
            classify_freshness(false, 0, SLO_REBUILD_MS + 1),
            MapFreshness::Lagging
        );
        assert_eq!(classify_freshness(true, 0, 0), MapFreshness::Stale);
    }

    #[test]
    fn registry_reuses_one_map_per_root() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn one() {}\n");
        let root = dir.path().to_string_lossy().to_string();

        let registry = WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::ZERO);
        let first = registry.acquire(&root).unwrap();
        let second = registry.acquire(&root).unwrap();
        assert!(first.is_same_map(&second));
        assert_eq!(registry.len(), 1);

        drop(first);
        drop(second);
        registry.sweep(Duration::ZERO);
        assert_eq!(registry.len(), 0, "idle map should be evicted");
    }

    #[test]
    fn edit_updates_nodes_incrementally_through_the_watcher() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn before() {}\n");
        write(dir.path(), "b.rs", "pub fn keeper() {}\n");
        let root = dir.path().to_string_lossy().to_string();

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        let handle = registry.acquire(&root).unwrap();
        assert!(search(&handle, "added_symbol").is_empty());

        write(
            dir.path(),
            "a.rs",
            "pub fn before() {}\npub fn added_symbol() {}\n",
        );

        wait_until(|| handle.freshness().last_revision >= Some(2));
        assert!(
            search(&handle, "added_symbol")
                .iter()
                .any(|hit| hit.block.name.contains("added_symbol")),
            "edit should be visible through the persistent map"
        );
        let counters = handle.counters().unwrap();
        assert!(
            counters.last_rebuild_incremental,
            "watcher-driven update should reuse retained entries"
        );
        let report = handle.freshness();
        assert!(report.last_rebuild_duration_ms.is_some());
        assert!(
            report.watcher_lag_ms.is_some(),
            "watcher lag must be measured"
        );
        assert_ne!(
            report.state,
            MapFreshness::Stale,
            "successful update is not stale"
        );
    }

    #[test]
    fn unlink_removes_nodes() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn removable_symbol() {}\n");
        write(dir.path(), "b.rs", "pub fn keeper() {}\n");
        let root = dir.path().to_string_lossy().to_string();

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        let handle = registry.acquire(&root).unwrap();
        assert!(!search(&handle, "removable_symbol").is_empty());

        fs::remove_file(dir.path().join("a.rs")).unwrap();
        wait_until(|| {
            handle
                .freshness()
                .last_revision
                .is_some_and(|revision| revision >= 2)
        });

        assert!(
            search(&handle, "removable_symbol").is_empty(),
            "deleted file nodes must not remain"
        );
    }

    #[test]
    fn ignored_directories_never_enter_the_map() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn kept() {}\n");
        let root = dir.path().to_string_lossy().to_string();

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        let handle = registry.acquire(&root).unwrap();
        let revision = handle.freshness().last_revision;

        write(
            dir.path(),
            "target/debug/ignored.rs",
            "pub fn ignored_symbol() {}\n",
        );
        thread::sleep(Duration::from_millis(250));

        assert!(search(&handle, "ignored_symbol").is_empty());
        assert_eq!(
            handle.freshness().last_revision,
            revision,
            "ignored paths must not trigger a revision"
        );
    }

    #[test]
    fn no_cross_workspace_leakage() {
        let _guard = native_test_lock();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        write(first.path(), "a.rs", "pub fn only_in_first() {}\n");
        write(second.path(), "a.rs", "pub fn only_in_second() {}\n");

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        let first_handle = registry.acquire(&first.path().to_string_lossy()).unwrap();
        let second_handle = registry.acquire(&second.path().to_string_lossy()).unwrap();
        assert!(!first_handle.is_same_map(&second_handle));

        assert!(!search(&first_handle, "only_in_first").is_empty());
        assert!(search(&second_handle, "only_in_first").is_empty());
        assert!(!search(&second_handle, "only_in_second").is_empty());
        assert!(search(&first_handle, "only_in_second").is_empty());
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn code_search_tool_answers_from_the_persistent_map() {
        use opencode_tool::code_search_tool::WorkspaceCodeSearchTool;
        use opencode_tool::{Tool as _, ToolContext};

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn locate_me() -> u32 { 1 }\n");
        write(dir.path(), "README.md", "prose_only_token lives here\n");
        let root = dir.path().to_string_lossy().to_string();

        let registry = Arc::new(WorkspaceMapRegistry::new(
            Duration::from_millis(20),
            Duration::from_secs(60),
        ));
        // Prime the map so the capability does not race the initial build.
        drop(registry.acquire(&root).unwrap());
        let handle = registry.acquire(&root).unwrap();

        let capability: Arc<dyn opencode_types::workspace::WorkspaceSearch> =
            Arc::new(RegistryWorkspaceSearch::new(registry.clone()));
        let ctx = ToolContext::new("session".into(), "message".into(), root.clone())
            .with_workspace_search(Some(capability));

        let result = WorkspaceCodeSearchTool
            .execute(serde_json::json!({"query": "locate_me"}), ctx.clone())
            .await
            .unwrap();
        assert_eq!(
            result.metadata["backend"],
            serde_json::json!("scopemux"),
            "{}",
            result.output
        );
        assert!(result.output.contains("a.rs"), "{}", result.output);
        assert!(
            result.output.contains("sym:"),
            "block id missing: {}",
            result.output
        );

        // The watcher updates the map after an edit; the tool sees the new symbol
        // without a per-call filesystem walk.
        write(
            dir.path(),
            "a.rs",
            "pub fn locate_me() -> u32 { 1 }\npub fn added_after_watch() -> u32 { 2 }\n",
        );
        wait_until(|| {
            handle
                .freshness()
                .last_revision
                .is_some_and(|revision| revision >= 2)
        });
        let result = WorkspaceCodeSearchTool
            .execute(
                serde_json::json!({"query": "added_after_watch"}),
                ctx.clone(),
            )
            .await
            .unwrap();
        assert_eq!(result.metadata["backend"], serde_json::json!("scopemux"));
        assert!(
            result.output.contains("added_after_watch"),
            "updated symbol missing: {}",
            result.output
        );

        // Prose mode always uses grep, never the code map.
        let result = WorkspaceCodeSearchTool
            .execute(
                serde_json::json!({"query": "prose_only_token", "mode": "prose"}),
                ctx,
            )
            .await
            .unwrap();
        assert_eq!(result.metadata["backend"], serde_json::json!("grep"));
        assert_eq!(
            result.metadata["fallbackReason"],
            serde_json::json!("prose_mode")
        );
    }

    #[test]
    fn vendor_files_are_not_discovered_or_indexed() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/kept.c",
            "int kept_symbol(void) { return 1; }\n",
        );
        write(
            dir.path(),
            "vendor/curl/lib/vendored.c",
            "int vendored_curl_symbol(void) { return 2; }\n",
        );
        let root = dir.path().to_string_lossy().to_string();

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        let handle = registry.acquire(&root).unwrap();

        assert!(
            !search(&handle, "kept_symbol").is_empty(),
            "non-vendored source must be indexed"
        );
        assert!(
            search(&handle, "vendored_curl_symbol").is_empty(),
            "vendor/ must not be parsed into the map"
        );
        assert_eq!(
            handle.counters().unwrap().last_rebuild_file_count,
            1,
            "only the non-vendored file should be discovered"
        );

        let revision = handle.freshness().last_revision;
        write(
            dir.path(),
            "vendor/json-c/added.c",
            "int vendored_json_symbol(void) { return 3; }\n",
        );
        thread::sleep(Duration::from_millis(250));
        assert!(search(&handle, "vendored_json_symbol").is_empty());
        assert_eq!(
            handle.freshness().last_revision,
            revision,
            "vendor edits must not trigger a map revision"
        );
    }

    #[test]
    fn slow_initial_build_times_out_and_continues_in_background() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        let mut source = String::new();
        for index in 0..1_000 {
            source.push_str(&format!(
                "int generated_{index}(void) {{ return {index}; }}\n"
            ));
        }
        write(dir.path(), "large.c", &source);
        let root = dir.path().to_string_lossy().to_string();

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        let error = registry
            .acquire_with_timeout(&root, Some(Duration::ZERO))
            .expect_err("zero-timeout acquire must report an unready build");
        assert!(
            matches!(error, SupervisorError::TimedOut { .. }),
            "expected a timeout error, got {error:?}"
        );
        assert!(error.to_string().contains("freshness=unknown"));
        assert_eq!(
            registry.len(),
            1,
            "the building worker must stay registered"
        );

        let handle = registry
            .acquire_with_timeout(&root, Some(Duration::from_secs(30)))
            .expect("the background build should eventually become ready");
        assert_eq!(handle.freshness().state, MapFreshness::Fresh);
        assert!(
            !search(&handle, "generated_999").is_empty(),
            "the continued background build must index the workspace"
        );
    }

    #[test]
    fn freshness_reports_and_reanchor_are_recorded() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn fresh() {}\n");

        let registry = WorkspaceMapRegistry::default();
        let handle = registry.acquire(&dir.path().to_string_lossy()).unwrap();
        let report = handle.freshness();
        assert_eq!(report.state, MapFreshness::Fresh);
        assert_eq!(report.last_revision, Some(1));
        assert_eq!(report.dirty_set_size, 0);

        handle.record_re_anchor(ReAnchorResult::Shifted);
        assert_eq!(handle.freshness().re_anchor, Some(ReAnchorResult::Shifted));
    }

    #[test]
    fn missing_root_is_reported_as_unavailable() {
        let _guard = native_test_lock();
        let registry = WorkspaceMapRegistry::default();
        let error = registry
            .acquire("/definitely/not/a/workspace")
            .expect_err("missing root must fail");
        assert!(matches!(error, SupervisorError::Unavailable(_)));
    }
    #[test]
    fn derived_cache_is_reused_and_refreshed_on_change() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn cached_symbol() {}\n");
        let root = dir.path().to_string_lossy().to_string();
        let cache_dir = cache_dir_for(&canonical_root(&root).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&cache_dir);

        {
            let registry =
                WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
            let handle = registry.acquire(&root).unwrap();
            assert!(!search(&handle, "cached_symbol").is_empty());
            assert!(cache_snapshot_path(&cache_dir).is_file());
            assert!(cache_manifest_path(&cache_dir).is_file());
            registry.shutdown();
        }

        {
            let registry =
                WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
            let handle = registry.acquire(&root).unwrap();
            assert!(
                !search(&handle, "cached_symbol").is_empty(),
                "restored cache must serve search without reparsing"
            );
            assert_eq!(
                handle.counters().unwrap().last_rebuild_file_count,
                0,
                "cache restore must not run a full source rebuild"
            );

            write(
                dir.path(),
                "a.rs",
                "pub fn cached_symbol() {}\npub fn fresh_symbol() {}\n",
            );
            wait_until(|| handle.freshness().last_revision.unwrap_or(0) >= 2);
            assert!(!search(&handle, "fresh_symbol").is_empty());
            registry.shutdown();
        }

        {
            let registry =
                WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
            let handle = registry.acquire(&root).unwrap();
            assert!(
                !search(&handle, "fresh_symbol").is_empty(),
                "refreshed cache must be reused on the next start"
            );
            assert_eq!(
                handle.counters().unwrap().last_rebuild_file_count,
                0,
                "second restart should restore the refreshed cache"
            );
            registry.shutdown();
        }
        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn periodic_refresh_tick_runs_on_configured_cadence() {
        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.rs", "pub fn periodic_symbol() {}\n");
        let root = dir.path().to_string_lossy().to_string();

        let registry =
            WorkspaceMapRegistry::new(Duration::from_millis(20), Duration::from_secs(60));
        registry.configure_workspace(
            &root,
            &WorkspaceIntelligenceMapConfig {
                refresh_interval_ms: 40,
                ..Default::default()
            },
        );
        let handle = registry.acquire(&root).unwrap();
        wait_until(|| handle.freshness().last_revision.unwrap_or(0) >= 2);
        let report = handle.freshness();
        assert_eq!(report.watcher_lag_ms, Some(0));
        assert_eq!(report.state, MapFreshness::Fresh);
        assert!(!search(&handle, "periodic_symbol").is_empty());
        registry.shutdown();
    }

    #[test]
    fn workspace_search_merges_configured_relevant_repos() {
        let _guard = native_test_lock();
        let workspace = tempfile::tempdir().unwrap();
        let related = tempfile::tempdir().unwrap();
        write(workspace.path(), "a.rs", "pub fn alpha_symbol() {}\n");
        write(related.path(), "b.rs", "pub fn beta_symbol() {}\n");
        let root = workspace.path().to_string_lossy().to_string();

        let registry = Arc::new(WorkspaceMapRegistry::new(
            Duration::from_millis(20),
            Duration::from_secs(60),
        ));
        registry.configure_workspace(
            &root,
            &WorkspaceIntelligenceMapConfig {
                relevant_repos: vec![related.path().to_string_lossy().to_string()],
                ..Default::default()
            },
        );
        let capability = RegistryWorkspaceSearch::new(registry.clone());
        let response = capability.search_code(&WorkspaceSearchRequest::new(
            root.clone(),
            "beta_symbol",
            10,
        ));
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.path.ends_with("b.rs")),
            "relevant repo candidate missing: {:?}",
            response
        );
        let response =
            capability.search_code(&WorkspaceSearchRequest::new(root, "alpha_symbol", 10));
        assert!(response
            .candidates
            .iter()
            .any(|candidate| candidate.path.ends_with("a.rs")));
        registry.shutdown();
    }
}
