use async_trait::async_trait;
use axum::http::{header::HeaderValue, request::Parts};
use futures::StreamExt;
use once_cell::sync::Lazy;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;
use tokio::sync::{broadcast, watch, Mutex};
use tokio_stream::wrappers::ReceiverStream;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::trace::TraceLayer;

use opencode_config::load_config;
use opencode_plugin::init_global;
use opencode_plugin::subprocess::{
    PluginAuthBridge, PluginContext, PluginFetchRequest, PluginLoader,
};
use opencode_provider::{
    bootstrap_config_from_raw, create_registry_from_bootstrap_config, register_custom_fetch_proxy,
    unregister_custom_fetch_proxy, AuthInfo, AuthManager, ConfigModel as BootstrapConfigModel,
    ConfigProvider as BootstrapConfigProvider, CustomFetchProxy, CustomFetchRequest,
    CustomFetchResponse, CustomFetchStreamResponse, ProviderError, ProviderRegistry,
};
use opencode_session::SessionManager;
use opencode_storage::{Database, MessageRepository, SessionRepository, SessionRunRepository};

use crate::routes;

const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:4096";

/// Best-effort PERF-001 startup timing for the server process. Phases are wall
/// durations in milliseconds; optional phases are only recorded when the work
/// actually runs on this path. `OPENCODE_STARTUP_TRACE=0` suppresses emission.
struct StartupTimer {
    origin: std::time::Instant,
    phases: Vec<(&'static str, f64)>,
}

impl StartupTimer {
    fn new() -> Self {
        Self {
            origin: std::time::Instant::now(),
            phases: Vec::new(),
        }
    }

    fn record(&mut self, name: &'static str, started: std::time::Instant) {
        let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.phases.push((name, duration_ms));
    }

    fn total_ms(&self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1000.0
    }

    fn enabled() -> bool {
        match std::env::var("OPENCODE_STARTUP_TRACE") {
            Ok(raw) => {
                let trimmed = raw.trim();
                !(trimmed.is_empty()
                    || trimmed.eq_ignore_ascii_case("0")
                    || trimmed.eq_ignore_ascii_case("false")
                    || trimmed.eq_ignore_ascii_case("off"))
            }
            Err(_) => true,
        }
    }

    fn value(raw: &str) -> String {
        if raw
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '=')
        {
            serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_string())
        } else {
            raw.to_string()
        }
    }

    fn emit(&self, addr: SocketAddr) {
        if !Self::enabled() {
            return;
        }
        let phases = self
            .phases
            .iter()
            .map(|(name, ms)| format!("{}={:.3}", name, ms))
            .collect::<Vec<_>>()
            .join(",");
        let host = opencode_util::perf::hostname();
        let build = opencode_util::perf::build_version();
        let commit = opencode_util::perf::build_commit().unwrap_or_else(|| "unknown".to_string());
        let workspace = std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        eprintln!(
            "STARTUP_SERVER event=listener bind={} pid={} build={} commit={} host={} workspace={} total_to_listener_ms={:.3} phases={}",
            addr,
            std::process::id(),
            Self::value(&build),
            Self::value(&commit),
            Self::value(&host),
            Self::value(&workspace),
            self.total_ms(),
            phases,
        );
    }
}

/// Cadence for the background models.dev catalog refresh. Mirrors vanilla
/// OpenCode's `Schedule.spaced("60 minutes")` in `packages/core/src/models-dev.ts`.
pub const MODELS_DEV_REFRESH_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(60 * 60);

struct PluginBridgeFetchProxy {
    bridge: Arc<PluginAuthBridge>,
}

#[async_trait]
impl CustomFetchProxy for PluginBridgeFetchProxy {
    async fn fetch(
        &self,
        request: CustomFetchRequest,
    ) -> Result<CustomFetchResponse, ProviderError> {
        let response = self
            .bridge
            .fetch_proxy(PluginFetchRequest {
                url: request.url,
                method: request.method,
                headers: request.headers,
                body: request.body,
            })
            .await
            .map_err(|e| ProviderError::NetworkError(e.to_string()))?;

        Ok(CustomFetchResponse {
            status: response.status,
            headers: response.headers,
            body: response.body,
        })
    }

    async fn fetch_stream(
        &self,
        request: CustomFetchRequest,
    ) -> Result<CustomFetchStreamResponse, ProviderError> {
        let response = self
            .bridge
            .fetch_proxy_stream(PluginFetchRequest {
                url: request.url,
                method: request.method,
                headers: request.headers,
                body: request.body,
            })
            .await
            .map_err(|e| ProviderError::NetworkError(e.to_string()))?;

        let stream = ReceiverStream::new(response.chunks)
            .map(|item| item.map_err(|e| ProviderError::NetworkError(e.to_string())));
        Ok(CustomFetchStreamResponse {
            status: response.status,
            headers: response.headers,
            stream: Box::pin(stream),
        })
    }
}

pub(crate) fn sync_custom_fetch_proxy(
    provider_id: &str,
    bridge: Arc<PluginAuthBridge>,
    enabled: bool,
) {
    if enabled {
        register_custom_fetch_proxy(
            provider_id.to_string(),
            Arc::new(PluginBridgeFetchProxy {
                bridge: bridge.clone(),
            }),
        );
        if provider_id == "github-copilot" {
            register_custom_fetch_proxy(
                "github-copilot-enterprise",
                Arc::new(PluginBridgeFetchProxy { bridge }),
            );
        }
    } else {
        unregister_custom_fetch_proxy(provider_id);
        if provider_id == "github-copilot" {
            unregister_custom_fetch_proxy("github-copilot-enterprise");
        }
    }
}

/// Hook invoked after the TUI-close fallback grace expires and plugins have been
/// shut down. Production installs a process-termination hook; tests can install
/// an observed no-op hook so they never terminate the test process.
pub type TuiCloseShutdownHook = Arc<dyn Fn() + Send + Sync>;

pub struct ServerState {
    pub sessions: Mutex<SessionManager>,
    pub providers: RwLock<ProviderRegistry>,
    pub auth_manager: Arc<AuthManager>,
    pub event_bus: broadcast::Sender<String>,
    /// Model passed explicitly at launch via `serve --model`.
    pub launch_model: Option<String>,
    /// Lazily populated from `lsp` config per workspace root. Empty until a
    /// workspace is configured, so an unconfigured product starts no LSP server.
    pub lsp_registry: Arc<opencode_lsp::LspClientRegistry>,
    session_repo: Option<SessionRepository>,
    pub(crate) message_repo: Option<MessageRepository>,
    pub(crate) session_run_repo: Option<SessionRunRepository>,
    /// Sessions loaded from storage with metadata only, whose full `messages`
    /// have not been hydrated yet. Sessions created in this process are never
    /// in this set. Startup loads metadata only (FEAT-101).
    pub(crate) unhydrated_sessions: Mutex<HashSet<String>>,
    /// Serializes first-load hydration so an on-demand read cannot race an
    /// active prompt's first append.
    pub(crate) hydration_lock: Mutex<()>,
    /// Root sessions that already requested a TUI force-close in this process.
    /// Repeated close requests stay idempotent and do not stack fallback timers.
    pub(crate) tui_close_sessions: Mutex<HashSet<String>>,
    /// Test/embedding override for the close fallback grace period.
    pub(crate) tui_close_grace_override: Mutex<Option<Duration>>,
    /// Installed shutdown hook for the close fallback. `None` leaves the server
    /// running (unit-test default) instead of terminating the test process.
    pub(crate) tui_close_shutdown_hook: Mutex<Option<TuiCloseShutdownHook>>,
    /// Cancels pending close fallback timers when the server stops normally.
    pub(crate) tui_close_cancel: watch::Sender<bool>,
}

/// Reconcile persisted queued markers at startup (BUG-079). The volatile queue
/// is empty after a restart, so every `queued_pending` marker is an orphan;
/// clear it and mark the turn explicitly unstarted (never delete or auto-run).
pub(crate) fn reconcile_queued_markers(session: &mut opencode_session::Session) -> bool {
    let mut changed = false;
    for message in &mut session.messages {
        if message.metadata.remove("queued_pending").is_some() {
            message.metadata.insert(
                "queue_reconciled".to_string(),
                serde_json::json!("unstarted"),
            );
            changed = true;
        }
    }
    if changed {
        session.touch();
    }
    changed
}

impl ServerState {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self {
            sessions: Mutex::new(SessionManager::new()),
            providers: RwLock::new(ProviderRegistry::new()),
            auth_manager: Arc::new(AuthManager::new()),
            event_bus: tx,
            launch_model: None,
            lsp_registry: Arc::new(opencode_lsp::LspClientRegistry::new()),
            session_repo: None,
            message_repo: None,
            session_run_repo: None,
            unhydrated_sessions: Mutex::new(HashSet::new()),
            hydration_lock: Mutex::new(()),
            tui_close_sessions: Mutex::new(HashSet::new()),
            tui_close_grace_override: Mutex::new(None),
            tui_close_shutdown_hook: Mutex::new(None),
            tui_close_cancel: watch::channel(false).0,
        }
    }

    pub async fn new_with_storage() -> anyhow::Result<Self> {
        Self::new_with_storage_for_url(DEFAULT_SERVER_URL.to_string()).await
    }

    pub async fn new_with_storage_for_url(server_url: String) -> anyhow::Result<Self> {
        let mut timer = StartupTimer::new();
        Self::new_with_storage_for_url_timed(server_url, &mut timer).await
    }

    async fn new_with_storage_for_url_timed(
        server_url: String,
        timer: &mut StartupTimer,
    ) -> anyhow::Result<Self> {
        let mut state = Self::new();
        let started = std::time::Instant::now();
        let auth_manager = Arc::new(AuthManager::load_from_file(&auth_data_dir()?).await);
        state.auth_manager = auth_manager.clone();
        timer.record("auth", started);

        let started = std::time::Instant::now();
        load_plugin_auth_store(&server_url, auth_manager.clone()).await;
        timer.record("plugins", started);

        let started = std::time::Instant::now();
        let auth_store = auth_manager.list().await;
        let bootstrap_config = load_provider_bootstrap_config();
        // Do not block startup on a network fetch of the models.dev catalog
        // (BUG-090). Build the registry from the existing on-disk cache (or the
        // bundled fallback) so the listener can bind immediately; the refresh
        // task performs an immediate background refresh right after startup.
        *state.providers.write().unwrap() =
            create_registry_from_bootstrap_config(&bootstrap_config, &auth_store);
        timer.record("registry", started);

        let started = std::time::Instant::now();
        let db = Database::new().await?;
        timer.record("db", started);

        let started = std::time::Instant::now();
        let pool = db.pool().clone();
        state.session_repo = Some(SessionRepository::new(pool.clone()));
        state.message_repo = Some(MessageRepository::new(pool.clone()));
        let session_run_repo = SessionRunRepository::new(pool);
        if let Err(err) = session_run_repo.clear_dead().await {
            tracing::warn!(%err, "failed to clear stale session run markers");
        }
        state.session_run_repo = Some(session_run_repo);
        state.load_sessions_from_storage().await?;
        if let Err(err) = state.backfill_auto_titles().await {
            tracing::warn!(%err, "failed to backfill durable auto titles");
        }
        timer.record("sessions", started);
        Ok(state)
    }

    pub fn broadcast(&self, event: &str) {
        let _ = self.event_bus.send(event.to_string());
    }

    /// Install the hook used by the TUI-close fallback once its grace expires.
    pub async fn set_tui_close_shutdown_hook(&self, hook: TuiCloseShutdownHook) {
        *self.tui_close_shutdown_hook.lock().await = Some(hook);
    }

    /// Override the close fallback grace period (tests/embedding).
    pub async fn set_tui_close_grace(&self, grace: Duration) {
        *self.tui_close_grace_override.lock().await = Some(grace);
    }

    pub(crate) async fn resolve_tui_close_grace(&self) -> Duration {
        if let Some(grace) = *self.tui_close_grace_override.lock().await {
            return grace;
        }
        std::env::var("ORT_TUI_CLOSE_GRACE_MS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_millis(1500))
    }

    /// Cancel every pending TUI-close fallback timer. Called when the server
    /// stops normally or its serve future is dropped.
    pub(crate) fn cancel_tui_close_fallbacks(&self) {
        self.tui_close_cancel.send_replace(true);
    }

    pub async fn refresh_providers(&self) -> anyhow::Result<()> {
        let auth_store = self.auth_manager.list().await;
        let bootstrap_config = load_provider_bootstrap_config();
        opencode_provider::ensure_models_dev_cache().await;
        *self.providers.write().unwrap() =
            create_registry_from_bootstrap_config(&bootstrap_config, &auth_store);
        Ok(())
    }

    async fn load_sessions_from_storage(&self) -> anyhow::Result<()> {
        let (Some(session_repo), Some(message_repo)) = (&self.session_repo, &self.message_repo)
        else {
            return Ok(());
        };

        let stored_sessions = session_repo.list(None, 100_000).await?;
        let mut manager = self.sessions.lock().await;

        // FEAT-101: startup loads session metadata only. Message histories are
        // hydrated lazily on the legacy full/prompt paths and served page-by-
        // page for transcript navigation, so startup/idle RSS no longer scales
        // with total stored transcript bytes.
        let _ = message_repo;
        let mut unhydrated = self.unhydrated_sessions.lock().await;
        unhydrated.clear();
        for stored in stored_sessions {
            let stored_id = stored.id.clone();
            let mut session: opencode_session::Session =
                serde_json::from_value(serde_json::to_value(stored)?)?;
            session.messages.clear();
            manager.update(session);
            unhydrated.insert(stored_id);
        }

        Ok(())
    }

    /// Ensure a session's full message history is present in memory.
    ///
    /// Idle/paged reads must not call this; callers that still need whole-history
    /// semantics (legacy `/message`, prompt/context execution, compaction, and
    /// mutating message routes) do so explicitly.
    pub(crate) async fn ensure_session_loaded(&self, session_id: &str) -> anyhow::Result<()> {
        if !self.unhydrated_sessions.lock().await.contains(session_id) {
            return Ok(());
        }
        let _guard = self.hydration_lock.lock().await;
        if !self.unhydrated_sessions.lock().await.contains(session_id) {
            return Ok(());
        }
        let Some(message_repo) = &self.message_repo else {
            self.unhydrated_sessions.lock().await.remove(session_id);
            return Ok(());
        };
        let stored_messages = message_repo.list_for_session(session_id).await?;
        let messages: Vec<opencode_session::SessionMessage> =
            serde_json::from_value(serde_json::to_value(stored_messages)?)?;
        {
            let mut manager = self.sessions.lock().await;
            if let Some(session) = manager.get_mut(session_id) {
                if session.messages.is_empty() {
                    session.messages = messages;
                }
                reconcile_queued_markers(session);
                // FEAT-107: a session hydrated from storage may predate the
                // durable auto-title hook. If a readable summary title is
                // already persisted on its first user message, promote it now so
                // the placeholder disappears on first load instead of waiting
                // for a restart-time backfill or another successful LLM call.
                if session.parent_id.is_none() && session.is_default_title() {
                    if let Some(title) = opencode_session::summary_title_hint(&session.messages) {
                        session.set_auto_title(title);
                    }
                }
            }
        }
        self.unhydrated_sessions.lock().await.remove(session_id);
        Ok(())
    }

    /// Bounded, provider-free backfill of stranded placeholder titles.
    ///
    /// FEAT-107: sessions created before the durable auto-title hook (or whose
    /// dedicated title request always failed) can still be sitting on the
    /// creation placeholder even though first-step postprocessing already stored
    /// a readable `summary_title` on the first user message. Promote those
    /// summaries to durable, still-upgradeable auto titles at startup. This never
    /// calls a provider, never touches child sessions, and never overwrites a
    /// user-renamed title.
    async fn backfill_auto_titles(&self) -> anyhow::Result<()> {
        const TITLE_BACKFILL_LIMIT: usize = 200;

        let Some(message_repo) = &self.message_repo else {
            return Ok(());
        };

        let candidates: Vec<String> = {
            let manager = self.sessions.lock().await;
            let sessions: Vec<opencode_session::Session> =
                manager.list().into_iter().cloned().collect();
            sessions
                .into_iter()
                .filter(|session| session.parent_id.is_none() && session.is_default_title())
                .map(|session| session.id)
                .take(TITLE_BACKFILL_LIMIT)
                .collect()
        };

        if candidates.is_empty() {
            return Ok(());
        }

        let mut repaired = 0usize;
        for session_id in candidates {
            let stored = message_repo.list_for_session(&session_id).await?;
            let messages: Vec<opencode_session::SessionMessage> =
                serde_json::from_value(serde_json::to_value(stored)?)?;
            let Some(title) = opencode_session::summary_title_hint(&messages) else {
                continue;
            };

            let mut manager = self.sessions.lock().await;
            if let Some(session) = manager.get_mut(&session_id) {
                if session.parent_id.is_none() && session.is_default_title() {
                    session.set_auto_title(title);
                    repaired += 1;
                }
            }
        }

        if repaired > 0 {
            self.sync_sessions_to_storage().await?;
            tracing::info!(
                repaired,
                "backfilled durable auto titles from first-message summaries"
            );
        }

        Ok(())
    }

    /// Mark a session as hydrated by removing it from the lazy-load set.
    pub(crate) async fn mark_session_hydrated(&self, session_id: &str) {
        self.unhydrated_sessions.lock().await.remove(session_id);
    }

    pub async fn sync_sessions_to_storage(&self) -> anyhow::Result<()> {
        let (Some(session_repo), Some(message_repo)) = (&self.session_repo, &self.message_repo)
        else {
            return Ok(());
        };

        let snapshot: Vec<opencode_session::Session> = {
            let manager = self.sessions.lock().await;
            manager.list().into_iter().cloned().collect()
        };
        let unhydrated: HashSet<String> = self.unhydrated_sessions.lock().await.clone();

        // A running server only knows the sessions it loaded at startup plus the
        // ones it created, so its snapshot may be stale relative to another live
        // server. Saving is additive: never remove stored state that is absent
        // from this view. Freshness comes from comparing stored `updated_at`
        // against the in-memory `time.updated`, so a stale writer never
        // overwrites newer durable state.
        let stored_updated_at: HashMap<String, i64> = session_repo
            .list(None, 100_000)
            .await?
            .into_iter()
            .map(|stored| (stored.id, stored.time.updated))
            .collect();

        for session in snapshot {
            let mut stored_session: opencode_types::Session =
                serde_json::from_value(serde_json::to_value(&session)?)?;
            let stored_messages: Vec<opencode_types::SessionMessage> =
                stored_session.messages.clone();
            stored_session.messages.clear();

            let stored_updated = stored_updated_at.get(&stored_session.id).copied();
            if stored_updated.is_some_and(|updated| updated > stored_session.time.updated) {
                continue;
            }

            match stored_updated {
                Some(_) => session_repo.update(&stored_session).await?,
                None => session_repo.create(&stored_session).await?,
            }

            // Startup metadata sessions have empty `messages` until hydrated;
            // syncing them would delete durable history. Only hydrated sessions
            // own live message state.
            if !unhydrated.contains(&stored_session.id) {
                message_repo
                    .sync_for_session(&stored_session.id, &stored_messages)
                    .await?;
            }
        }

        Ok(())
    }

    /// Explicitly remove sessions and their messages from durable storage.
    ///
    /// Deletion is user-initiated and must not rely on a later snapshot diff,
    /// so the delete path drives this directly for the root session and every
    /// descendant id.
    pub(crate) async fn delete_sessions_from_storage(&self, ids: &[String]) -> anyhow::Result<()> {
        let (Some(session_repo), Some(message_repo)) = (&self.session_repo, &self.message_repo)
        else {
            return Ok(());
        };

        for id in ids {
            message_repo.delete_for_session(id).await?;
            session_repo.delete(id).await?;
        }

        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn test_state_with_repos(
    session_repo: SessionRepository,
    message_repo: MessageRepository,
) -> ServerState {
    let mut state = ServerState::new();
    state.session_run_repo = Some(SessionRunRepository::new(session_repo.pool()));
    state.session_repo = Some(session_repo);
    state.message_repo = Some(message_repo);
    state
}

fn load_provider_bootstrap_config() -> opencode_provider::BootstrapConfig {
    let cwd = std::env::current_dir().unwrap_or_default();
    match load_config(&cwd) {
        Ok(config) => {
            let providers = convert_config_providers_for_bootstrap(&config);
            bootstrap_config_from_raw(
                providers,
                config.disabled_providers.clone(),
                config.enabled_providers.clone(),
                config.model.clone(),
                config.small_model.clone(),
            )
        }
        Err(error) => {
            tracing::warn!(%error, "failed to load config for provider bootstrap, using defaults");
            opencode_provider::BootstrapConfig::default()
        }
    }
}

/// Convert opencode_config::ProviderConfig map to bootstrap ConfigProvider map.
fn convert_config_providers_for_bootstrap(
    config: &opencode_config::Config,
) -> std::collections::HashMap<String, BootstrapConfigProvider> {
    let Some(ref providers) = config.provider else {
        return std::collections::HashMap::new();
    };

    providers
        .iter()
        .map(|(id, provider)| (id.clone(), provider_to_bootstrap(provider)))
        .collect()
}

fn provider_to_bootstrap(provider: &opencode_config::ProviderConfig) -> BootstrapConfigProvider {
    let mut options = provider.options.clone().unwrap_or_default();
    if let Some(api_key) = &provider.api_key {
        options
            .entry("apiKey".to_string())
            .or_insert_with(|| serde_json::Value::String(api_key.clone()));
    }
    if let Some(base_url) = &provider.base_url {
        options
            .entry("baseURL".to_string())
            .or_insert_with(|| serde_json::Value::String(base_url.clone()));
    }

    let models = provider.models.as_ref().map(|models| {
        models
            .iter()
            .map(|(id, model)| (id.clone(), model_to_bootstrap(id, model)))
            .collect()
    });

    BootstrapConfigProvider {
        name: provider.name.clone(),
        api: provider.base_url.clone(),
        npm: provider.npm.clone(),
        options: (!options.is_empty()).then_some(options),
        models,
        blacklist: (!provider.blacklist.is_empty()).then_some(provider.blacklist.clone()),
        whitelist: (!provider.whitelist.is_empty()).then_some(provider.whitelist.clone()),
        ..Default::default()
    }
}

fn model_to_bootstrap(id: &str, model: &opencode_config::ModelConfig) -> BootstrapConfigModel {
    let mut options = HashMap::new();
    if let Some(api_key) = &model.api_key {
        options.insert(
            "apiKey".to_string(),
            serde_json::Value::String(api_key.clone()),
        );
    }

    let variants = model.variants.as_ref().map(|variants| {
        variants
            .iter()
            .map(|(name, variant)| (name.clone(), variant_to_bootstrap(variant)))
            .collect()
    });

    BootstrapConfigModel {
        id: model.model.clone().or_else(|| Some(id.to_string())),
        name: model.name.clone(),
        provider: model.base_url.as_ref().map(|url| {
            opencode_provider::bootstrap::ConfigModelProvider {
                api: Some(url.clone()),
                npm: None,
            }
        }),
        options: (!options.is_empty()).then_some(options),
        limit: model
            .limit
            .as_ref()
            .map(|limit| opencode_provider::bootstrap::ConfigModelLimit {
                context: limit.context,
                output: limit.output,
            }),
        variants,
        ..Default::default()
    }
}

fn variant_to_bootstrap(
    variant: &opencode_config::ModelVariantConfig,
) -> HashMap<String, serde_json::Value> {
    let mut values = variant.extra.clone();
    if let Some(disabled) = variant.disabled {
        values.insert("disabled".to_string(), serde_json::Value::Bool(disabled));
    }
    values
}

fn auth_data_dir() -> anyhow::Result<PathBuf> {
    Ok(opencode_storage::canonical_ort_data_dir()?)
}

async fn load_plugin_auth_store(server_url: &str, auth_manager: Arc<AuthManager>) {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            tracing::warn!(%error, "failed to get current directory for plugin bootstrap");
            return;
        }
    };

    let config = match load_config(&cwd) {
        Ok(config) => config,
        Err(error) => {
            tracing::warn!(%error, "failed to load config for plugin bootstrap");
            return;
        }
    };

    let loader = match PluginLoader::new() {
        Ok(loader) => Arc::new(loader),
        Err(error) => {
            tracing::warn!(%error, "failed to initialize plugin loader");
            return;
        }
    };
    init_global(loader.hook_system());

    let directory = cwd.to_string_lossy().to_string();
    let context = PluginContext {
        worktree: directory.clone(),
        directory,
        server_url: server_url.to_string(),
    };

    if let Err(error) = loader.load_builtins(&context).await {
        tracing::warn!(%error, "failed to load builtin auth plugins");
    }

    if !config.plugin.is_empty() {
        if let Err(error) = loader.load_all(&config.plugin, &context).await {
            tracing::warn!(%error, "failed to load configured plugins");
            return;
        }
    }

    routes::set_plugin_loader(loader.clone());

    let bridges = loader.auth_bridges().await;
    for (provider_id, bridge) in bridges {
        let stored_auth = auth_manager.get(&provider_id).await;
        let stored_auth_json = stored_auth
            .as_ref()
            .and_then(|auth| serde_json::to_value(auth).ok());
        let has_oauth = matches!(stored_auth.as_ref(), Some(AuthInfo::OAuth { .. }));

        match bridge.load(stored_auth_json).await {
            Ok(result) => {
                sync_custom_fetch_proxy(&provider_id, bridge.clone(), result.has_custom_fetch);

                // OAuth loaders return a placeholder key so the provider path can
                // run; it must not replace the stored OAuth credential.
                if let Some(api_key) = result.api_key {
                    if !has_oauth {
                        auth_manager
                            .set(
                                &provider_id,
                                AuthInfo::Api {
                                    key: api_key.clone(),
                                },
                            )
                            .await;
                        // TS parity: copilot auth can power both standard and enterprise providers.
                        if provider_id == "github-copilot" {
                            auth_manager
                                .set("github-copilot-enterprise", AuthInfo::Api { key: api_key })
                                .await;
                        }
                    }
                }
            }
            Err(error) => {
                sync_custom_fetch_proxy(&provider_id, bridge.clone(), false);
                tracing::warn!(provider = provider_id, %error, "failed to load plugin auth");
            }
        }
    }
}

impl Default for ServerState {
    fn default() -> Self {
        Self::new()
    }
}

static EXTRA_CORS_WHITELIST: Lazy<RwLock<HashSet<String>>> =
    Lazy::new(|| RwLock::new(HashSet::new()));

fn normalize_origin(origin: &str) -> Option<String> {
    let trimmed = origin.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn set_cors_whitelist(origins: Vec<String>) {
    let mut next = HashSet::new();
    for origin in origins {
        if let Some(normalized) = normalize_origin(&origin) {
            next.insert(normalized);
        }
    }

    match EXTRA_CORS_WHITELIST.write() {
        Ok(mut guard) => *guard = next,
        Err(poisoned) => *poisoned.into_inner() = next,
    }
}

fn is_extra_allowed_origin(origin: &str) -> bool {
    let normalized = normalize_origin(origin).unwrap_or_else(|| origin.to_string());
    match EXTRA_CORS_WHITELIST.read() {
        Ok(guard) => guard.contains(&normalized),
        Err(poisoned) => poisoned.into_inner().contains(&normalized),
    }
}

fn is_allowed_origin(origin: &str) -> bool {
    origin.starts_with("http://localhost:")
        || origin.starts_with("http://127.0.0.1:")
        || origin == "tauri://localhost"
        || origin == "http://tauri.localhost"
        || origin == "https://tauri.localhost"
        || (origin.starts_with("https://") && origin.ends_with(".opencode.ai"))
        || is_extra_allowed_origin(origin)
}

fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(
            |origin: &HeaderValue, _parts: &Parts| {
                origin.to_str().map(is_allowed_origin).unwrap_or(false)
            },
        ))
        .allow_methods(Any)
        .allow_headers(Any)
}

/// Spawn the periodic models.dev catalog refresh. `refresh_providers` re-reads
/// the on-disk catalog (refetching when stale under `MODELS_DEV_TTL`) and
/// rebuilds the provider registry, so long-running sessions pick up new models
/// without a restart. Failures are logged and never stop the server.
fn spawn_models_dev_refresh(state: Arc<ServerState>) {
    tokio::spawn(async move {
        // Refresh once immediately after startup so a stale on-disk catalog is
        // brought up to date without delaying the listener bind (BUG-090).
        // `refresh_providers` refetches only when the cache is older than the
        // TTL and rebuilds the runtime registry from the result.
        if let Err(error) = state.refresh_providers().await {
            tracing::warn!(%error, "startup models.dev catalog refresh failed");
        }
        let mut interval = tokio::time::interval(MODELS_DEV_REFRESH_INTERVAL);
        // `interval` completes immediately on the first tick; consume it so the
        // next scheduled refresh happens after one full interval.
        interval.tick().await;
        loop {
            interval.tick().await;
            if let Err(error) = state.refresh_providers().await {
                tracing::warn!(%error, "scheduled models.dev catalog refresh failed");
            }
        }
    });
}

/// Cancels pending close fallback timers when the server serve future ends or
/// is dropped (normal shutdown, SIGTERM/Ctrl-C, or dropped select branch).
struct TuiCloseFallbackGuard(Arc<ServerState>);

impl Drop for TuiCloseFallbackGuard {
    fn drop(&mut self) {
        self.0.cancel_tui_close_fallbacks();
    }
}

/// Ask this server process to terminate through the normal SIGTERM shutdown
/// path so the listener drops, plugin hosts shut down, and the parent TUI's
/// ServerLost listener exits. Never invoked in unit tests because they do not
/// install the production hook.
fn terminate_server_process() {
    #[cfg(unix)]
    unsafe {
        libc::kill(libc::getpid(), libc::SIGTERM);
    }
    #[cfg(not(unix))]
    {
        std::process::exit(0);
    }
}

pub async fn run_server(addr: SocketAddr) -> anyhow::Result<()> {
    run_server_with_model(addr, None).await
}

pub async fn run_server_with_model(
    addr: SocketAddr,
    launch_model: Option<String>,
) -> anyhow::Result<()> {
    let mut startup = StartupTimer::new();
    let mut state =
        ServerState::new_with_storage_for_url_timed(format!("http://{}", addr), &mut startup)
            .await?;
    state.launch_model = launch_model;
    let state = Arc::new(state);
    state
        .set_tui_close_shutdown_hook(Arc::new(terminate_server_process))
        .await;
    let _tui_close_fallback_guard = TuiCloseFallbackGuard(state.clone());
    let started = std::time::Instant::now();
    crate::runtime_perf::configure_from_current_dir();
    crate::runtime_perf::spawn_runtime_sampler(state.clone());
    spawn_models_dev_refresh(state.clone());
    let cwd = std::env::current_dir().unwrap_or_default();
    let workspace_config = load_config(&cwd).ok();
    let wi_policy = routes::workspace_intelligence_policy(workspace_config.as_ref());
    opencode_scopemux::configure_and_prewarm_workspace(&cwd.to_string_lossy(), &wi_policy);
    routes::configure_lsp_for_directory(&state.lsp_registry, &cwd).await;

    let app = routes::router()
        .layer(cors_layer())
        .layer(TraceLayer::new_for_http())
        .with_state(state);
    startup.record("setup", started);

    let started = std::time::Instant::now();
    let listener = tokio::net::TcpListener::bind(addr).await?;
    startup.record("listener", started);
    startup.emit(addr);

    tracing::info!("Server listening on {}", addr);

    axum::serve(listener, app).await?;

    Ok(())
}

pub async fn run_server_with_state(
    addr: SocketAddr,
    state: Arc<ServerState>,
) -> anyhow::Result<()> {
    let mut startup = StartupTimer::new();
    let _tui_close_fallback_guard = TuiCloseFallbackGuard(state.clone());
    let started = std::time::Instant::now();
    crate::runtime_perf::configure_from_current_dir();
    crate::runtime_perf::spawn_runtime_sampler(state.clone());
    spawn_models_dev_refresh(state.clone());
    let cwd = std::env::current_dir().unwrap_or_default();
    let workspace_config = load_config(&cwd).ok();
    let wi_policy = routes::workspace_intelligence_policy(workspace_config.as_ref());
    opencode_scopemux::configure_and_prewarm_workspace(&cwd.to_string_lossy(), &wi_policy);
    routes::configure_lsp_for_directory(&state.lsp_registry, &cwd).await;

    let app = routes::router()
        .layer(cors_layer())
        .layer(TraceLayer::new_for_http())
        .with_state(state);
    startup.record("setup", started);

    let started = std::time::Instant::now();
    let listener = tokio::net::TcpListener::bind(addr).await?;
    startup.record("listener", started);
    startup.emit(addr);

    tracing::info!("Server listening on {}", addr);

    axum::serve(listener, app).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use opencode_session::{SessionTask, TaskAction, TaskReviewStatus, TaskVerificationStatus};

    fn state_with_repos(
        session_repo: SessionRepository,
        message_repo: MessageRepository,
    ) -> ServerState {
        test_state_with_repos(session_repo, message_repo)
    }

    #[tokio::test]
    async fn backfill_promotes_persisted_summary_title_to_durable_auto_title() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let state = Arc::new(state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        ));

        let session_id = {
            let mut manager = state.sessions.lock().await;
            manager.create("default", ".").id.clone()
        };
        state
            .sync_sessions_to_storage()
            .await
            .expect("persist session row");

        let mut message = opencode_types::SessionMessage::user(
            &session_id,
            "why do jasper and lapis not appear in the run actions form?",
        );
        message.metadata.insert(
            "summary_title".to_string(),
            serde_json::json!("Jasper and Lapis Run Actions"),
        );
        state
            .message_repo
            .as_ref()
            .expect("message repo")
            .create(&message)
            .await
            .expect("persist message");

        state.backfill_auto_titles().await.expect("backfill");

        {
            let manager = state.sessions.lock().await;
            let session = manager.get(&session_id).expect("session exists");
            assert_eq!(session.title, "Jasper and Lapis Run Actions");
            assert!(session.is_auto_title_pending());
        }

        let stored = state
            .session_repo
            .as_ref()
            .expect("session repo")
            .get(&session_id)
            .await
            .expect("get stored")
            .expect("stored session");
        assert_eq!(stored.title, "Jasper and Lapis Run Actions");
        assert_eq!(
            stored.metadata.get("title_auto"),
            Some(&serde_json::json!(true)),
            "backfilled title must stay upgradeable across restarts"
        );
    }

    #[tokio::test]
    async fn backfill_never_overwrites_user_rename() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let state = Arc::new(state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        ));

        let session_id = {
            let mut manager = state.sessions.lock().await;
            let session = manager.create("default", ".");
            let id = session.id.clone();
            let owned = manager.get_mut(&id).expect("session exists");
            owned.set_title("My own title");
            owned.mark_title_user_owned();
            id
        };
        state
            .sync_sessions_to_storage()
            .await
            .expect("persist session row");

        let mut message =
            opencode_types::SessionMessage::user(&session_id, "why do jasper and lapis not appear");
        message.metadata.insert(
            "summary_title".to_string(),
            serde_json::json!("Jasper and Lapis Run Actions"),
        );
        state
            .message_repo
            .as_ref()
            .expect("message repo")
            .create(&message)
            .await
            .expect("persist message");

        state.backfill_auto_titles().await.expect("backfill");

        let manager = state.sessions.lock().await;
        let session = manager.get(&session_id).expect("session exists");
        assert_eq!(session.title, "My own title");
    }

    #[tokio::test]
    async fn storage_roundtrip_restores_sessions_and_messages() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();

        let state = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        );
        let (session_id, user_created_at, assistant_created_at) = {
            let mut manager = state.sessions.lock().await;
            let session = manager.create("default", ".");
            let session_id = session.id.clone();

            let fixed_user_time = chrono::Utc
                .timestamp_millis_opt(1_700_000_000_000)
                .single()
                .expect("valid user timestamp");
            let fixed_assistant_time = chrono::Utc
                .timestamp_millis_opt(1_700_000_000_123)
                .single()
                .expect("valid assistant timestamp");

            let session = manager
                .get_mut(&session_id)
                .expect("session should be available for mutation");
            session.set_task(SessionTask::new(
                "Persist task gates",
                vec!["Verification passes".to_string()],
                ".",
                vec!["cargo test -p opencode-session".to_string()],
            ));
            session
                .advance_task(TaskAction::PrepareContext)
                .expect("task should prepare context");
            session
                .advance_task(TaskAction::StartImplementing)
                .expect("task should enter implementing");
            session
                .advance_task(TaskAction::StartVerifying)
                .expect("task should enter verifying");
            session
                .advance_task(TaskAction::RecordVerification {
                    status: TaskVerificationStatus::Passed,
                    notes: Some("cargo test passed".to_string()),
                })
                .expect("verification should pass");
            session
                .advance_task(TaskAction::RecordReview {
                    status: TaskReviewStatus::Approved,
                    notes: Some("review approved".to_string()),
                })
                .expect("review should approve completion");
            let user = session.add_user_message("hello");
            user.created_at = fixed_user_time;
            if let Some(part) = user.parts.first_mut() {
                part.created_at = fixed_user_time;
            }

            let assistant = session.add_assistant_message();
            assistant.created_at = fixed_assistant_time;
            assistant.add_text("world");
            if let Some(part) = assistant.parts.first_mut() {
                part.created_at = fixed_assistant_time;
            }

            (session_id, fixed_user_time, fixed_assistant_time)
        };

        state
            .sync_sessions_to_storage()
            .await
            .expect("session snapshot should sync to storage");

        let reloaded = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool),
        );
        reloaded
            .load_sessions_from_storage()
            .await
            .expect("sessions should reload from storage");

        {
            let manager = reloaded.sessions.lock().await;
            let session = manager
                .get(&session_id)
                .expect("session should exist after reload");
            assert!(
                session.messages.is_empty(),
                "FEAT-101: startup loads metadata only, histories lazy-load"
            );
            let task = session.task.as_ref().expect("task should round-trip");
            assert_eq!(task.verification_status, TaskVerificationStatus::Passed);
            assert_eq!(task.review_status, TaskReviewStatus::Approved);
        }
        reloaded
            .ensure_session_loaded(&session_id)
            .await
            .expect("history should hydrate on demand");
        let manager = reloaded.sessions.lock().await;
        let session = manager
            .get(&session_id)
            .expect("session should exist after reload");
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[0].created_at, user_created_at);
        assert_eq!(session.messages[1].created_at, assistant_created_at);
        assert_eq!(session.messages[0].get_text(), "hello");
        assert_eq!(session.messages[1].get_text(), "world");
    }

    #[tokio::test]
    async fn fork_persists_independent_histories_across_reload() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();

        let state = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        );
        let (source_id, second_id) = {
            let mut manager = state.sessions.lock().await;
            let session = manager.create("default", ".");
            let source_id = session.id.clone();
            let session = manager.get_mut(&source_id).expect("source exists");
            let first_time = session.add_user_message("one").created_at;
            let second = session.add_user_message("two");
            second.created_at = first_time + chrono::Duration::milliseconds(1);
            let second_id = second.id.clone();
            (source_id, second_id)
        };
        state
            .sync_sessions_to_storage()
            .await
            .expect("source should sync to storage");

        let (through_id, before_id) = {
            let mut manager = state.sessions.lock().await;
            let through = manager
                .fork(&source_id, None)
                .expect("through fork should exist");
            let before = manager
                .fork(&source_id, Some(&second_id))
                .expect("before fork should exist");
            (through.id, before.id)
        };
        state
            .sync_sessions_to_storage()
            .await
            .expect("forked sessions should sync to storage");

        let reloaded = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool),
        );
        reloaded
            .load_sessions_from_storage()
            .await
            .expect("sessions should reload from storage");
        for id in [&source_id, &through_id, &before_id] {
            reloaded
                .ensure_session_loaded(id)
                .await
                .expect("session history should hydrate");
        }

        let manager = reloaded.sessions.lock().await;
        let source = manager.get(&source_id).expect("source reloads");
        let through = manager.get(&through_id).expect("through fork reloads");
        let before = manager.get(&before_id).expect("before fork reloads");

        assert_eq!(
            source
                .messages
                .iter()
                .map(|message| message.get_text())
                .collect::<Vec<_>>(),
            vec!["one", "two"]
        );
        assert_eq!(
            through
                .messages
                .iter()
                .map(|message| message.get_text())
                .collect::<Vec<_>>(),
            vec!["one", "two"]
        );
        assert_eq!(
            before
                .messages
                .iter()
                .map(|message| message.get_text())
                .collect::<Vec<_>>(),
            vec!["one"]
        );

        let source_ids = source
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<std::collections::HashSet<_>>();
        for fork in [through, before] {
            assert!(fork
                .messages
                .iter()
                .all(|message| message.session_id == fork.id));
            assert!(fork
                .messages
                .iter()
                .all(|message| !source_ids.contains(&message.id)));
        }
    }

    #[tokio::test]
    async fn sync_does_not_remove_sessions_absent_from_snapshot() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());

        let state = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool),
        );
        let session_id = {
            let mut manager = state.sessions.lock().await;
            manager.create("default", ".").id
        };

        state
            .sync_sessions_to_storage()
            .await
            .expect("initial snapshot should sync");
        assert_eq!(
            session_repo
                .list(None, 10)
                .await
                .expect("list should succeed")
                .len(),
            1
        );

        {
            let mut manager = state.sessions.lock().await;
            manager.delete(&session_id);
        }

        // Saving is additive: a sync never removes a stored session that is
        // absent from the caller's in-memory view. Explicit deletion owns removal.
        state
            .sync_sessions_to_storage()
            .await
            .expect("additive sync should succeed");
        assert!(session_repo
            .get(&session_id)
            .await
            .expect("get should succeed")
            .is_some());
    }

    #[tokio::test]
    async fn concurrent_states_keep_each_others_sessions_and_messages() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();

        let state_a = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        );
        let state_b = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        );

        let id_a = {
            let mut manager = state_a.sessions.lock().await;
            let created = manager.create("default", ".");
            let id = created.id.clone();
            manager
                .get_mut(&id)
                .expect("session should exist")
                .add_user_message("from a");
            id
        };
        let id_b = {
            let mut manager = state_b.sessions.lock().await;
            let created = manager.create("default", ".");
            let id = created.id.clone();
            manager
                .get_mut(&id)
                .expect("session should exist")
                .add_user_message("from b");
            id
        };

        // A writes, then a stale B writes, then A writes again. Neither view
        // knows about the other's session.
        state_a
            .sync_sessions_to_storage()
            .await
            .expect("state a should sync");
        state_b
            .sync_sessions_to_storage()
            .await
            .expect("state b should sync");
        state_a
            .sync_sessions_to_storage()
            .await
            .expect("state a should sync again");

        let session_repo = SessionRepository::new(pool.clone());
        let message_repo = MessageRepository::new(pool.clone());
        assert!(session_repo.get(&id_a).await.expect("get a").is_some());
        assert!(session_repo.get(&id_b).await.expect("get b").is_some());
        assert_eq!(
            message_repo
                .list_for_session(&id_a)
                .await
                .expect("messages a")
                .len(),
            1
        );
        assert_eq!(
            message_repo
                .list_for_session(&id_b)
                .await
                .expect("messages b")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn stale_state_does_not_overwrite_newer_stored_session() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let session_repo = SessionRepository::new(pool.clone());
        let message_repo = MessageRepository::new(pool.clone());

        let state_stale = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        );
        let session_id = {
            let mut manager = state_stale.sessions.lock().await;
            let created = manager.create("default", ".");
            let id = created.id.clone();
            let session = manager.get_mut(&id).expect("session should exist");
            session.add_user_message("original");
            session.time.updated = 1_000;
            id
        };
        state_stale
            .sync_sessions_to_storage()
            .await
            .expect("stale state should sync first");

        // A second server loads the stored session and writes newer state.
        let state_new = state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        );
        state_new
            .load_sessions_from_storage()
            .await
            .expect("new state should load stored sessions");
        state_new
            .ensure_session_loaded(&session_id)
            .await
            .expect("history should hydrate before mutating");
        {
            let mut manager = state_new.sessions.lock().await;
            let session = manager.get_mut(&session_id).expect("session should exist");
            session.title = "newer title".to_string();
            session.add_user_message("newer");
            session.time.updated = 2_000;
        }
        state_new
            .sync_sessions_to_storage()
            .await
            .expect("new state should sync");

        // The stale server syncs again with an older `updated_at`.
        state_stale
            .sync_sessions_to_storage()
            .await
            .expect("stale state should sync again");

        let stored = session_repo
            .get(&session_id)
            .await
            .expect("get should succeed")
            .expect("session should remain stored");
        assert_eq!(stored.time.updated, 2_000);
        assert_eq!(stored.title, "newer title");
        assert_eq!(
            message_repo
                .list_for_session(&session_id)
                .await
                .expect("messages should load")
                .len(),
            2
        );
    }
}
