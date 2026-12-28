use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Extension, Path, Query, State,
    },
    http::Request,
    middleware::{self, Next},
    response::sse::{Event, Sse},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use futures::stream::Stream;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::convert::Infallible;
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex, Notify, OnceCell, RwLock};
use tokio_stream::{
    wrappers::{BroadcastStream, ReceiverStream},
    StreamExt,
};
use uuid::Uuid;

use crate::mcp_oauth::{
    LocalMcpConfig, McpOAuthError, McpOAuthManager, McpRuntimeConfig,
    McpServerInfo as McpServerInfoStruct, McpServerLogEntry, RemoteMcpConfig,
};
use crate::oauth::ProviderAuth;
use crate::pty::{PtyManager, PtySession as PtySessionStruct, PtySubscription};
use crate::worktree::{self, WorktreeInfo as WorktreeInfoStruct};
use crate::{ApiError, Result, ServerState};
use opencode_agent::{AgentMode, AgentRegistry};
use opencode_config::{
    load_config, load_config_with_source, model_hierarchy_write_path,
    reset_project_model_selection, save_model_hierarchy, set_project_model_selection,
    update_config, Config as AppConfig, McpServerConfig as LoadedMcpServerConfig,
    PermissionAction as ConfigPermissionAction, PermissionConfig as ConfigPermissionConfig,
    PermissionRule as ConfigPermissionRule, MODEL_SOURCE_PROJECT_CONFIG,
};
use opencode_plugin::subprocess::{PluginAuthBridge, PluginLoader, PluginSubprocessError};
use opencode_provider::{
    temperature_for_model, top_p_for_model, AuthInfo, AuthMethodType, ModelsData, ModelsDevInfo,
    ModelsRegistry,
};
use opencode_tool::skill::{list_available_skills, AvailableSkill};

pub fn router() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(web_index))
        .route("/health", get(health))
        .route("/event", get(event_stream))
        .route("/path", get(get_paths))
        .route("/vcs", get(get_vcs_info))
        .route("/command", get(list_commands))
        .route("/agent", get(list_agents))
        .route("/skill", get(list_skills))
        .route("/lsp", get(get_lsp_status))
        .route("/formatter", get(get_formatter_status))
        .route(
            "/auth/{id}",
            get(get_auth).put(set_auth).delete(delete_auth),
        )
        .route("/doc", get(get_doc))
        .route("/log", post(write_log))
        .nest(
            "/session",
            session_routes().layer(middleware::from_fn(inject_opencode_directory)),
        )
        .nest("/provider", provider_routes())
        .nest("/config", config_routes())
        .nest("/mcp", mcp_routes())
        .nest("/file", file_routes())
        .nest("/find", find_routes())
        .nest("/permission", permission_routes())
        .nest("/project", project_routes())
        .nest("/pty", pty_routes())
        .nest("/question", question_routes())
        .nest("/tui", tui_routes())
        .nest("/global", global_routes())
        .nest("/experimental", experimental_routes())
        .nest("/plugin", plugin_auth_routes())
}

/// Injected by middleware from x-opencode-directory header for session create.
#[derive(Clone)]
struct OpenCodeDirectory(pub Option<String>);

async fn inject_opencode_directory(mut request: Request<axum::body::Body>, next: Next) -> Response {
    let dir = request
        .headers()
        .get("x-opencode-directory")
        .and_then(|v| v.to_str().ok())
        .map(std::string::ToString::to_string);
    request.extensions_mut().insert(OpenCodeDirectory(dir));
    next.run(request).await
}

fn session_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_sessions).post(create_session))
        .route("/status", get(session_status))
        .route(
            "/{id}",
            get(get_session)
                .patch(update_session)
                .delete(delete_session),
        )
        .route("/{id}/children", get(get_session_children))
        .route("/{id}/todo", get(get_session_todos))
        .route("/{id}/fork", post(fork_session))
        .route("/{id}/abort", post(abort_session))
        .route("/{id}/background", post(promote_session_background))
        .route("/{id}/share", post(share_session).delete(unshare_session))
        .route("/{id}/archive", post(archive_session))
        .route("/{id}/title", patch(set_session_title))
        .route(
            "/{id}/permission",
            get(list_session_permissions).patch(set_session_permission),
        )
        .route(
            "/{id}/summary",
            get(get_session_summary).patch(set_session_summary),
        )
        .route("/{id}/compaction", post(start_compaction))
        .route("/{id}/summarize", post(summarize_session))
        .route("/{id}/init", post(init_session))
        .route("/{id}/command", post(execute_command))
        .route("/{id}/shell", post(execute_shell))
        .route("/{id}/message", post(send_message).get(list_messages))
        .route("/{id}/messages", get(list_message_page))
        .route("/{id}/timeline", get(list_timeline))
        .route(
            "/{id}/message/{msgID}",
            get(get_message).delete(delete_message),
        )
        .route("/{id}/message/{msgID}/part", post(add_message_part))
        .route(
            "/{id}/message/{msgID}/part/{partID}",
            delete(delete_part).patch(update_part),
        )
        .route("/{id}/stream", post(stream_message))
        .route("/{id}/prompt", post(session_prompt))
        .route("/{id}/prompt/abort", post(abort_prompt))
        .route("/{id}/close", post(close_session))
        .route("/{id}/prompt/cancel", post(cancel_queued_prompt))
        .route("/{id}/prompt_async", post(prompt_async))
        .route("/{id}/question", get(list_session_questions))
        .route(
            "/{id}/question/{request_id}/reply",
            post(reply_session_question),
        )
        .route(
            "/{id}/question/{request_id}/reject",
            post(reject_session_question),
        )
        .route("/{id}/diff", get(get_session_diff))
}

#[derive(Debug, Deserialize)]
pub struct ListSessionsQuery {
    pub directory: Option<String>,
    pub workspace_identity: Option<String>,
    pub roots: Option<bool>,
    pub start: Option<i64>,
    pub search: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct SessionInfo {
    pub id: String,
    pub slug: String,
    pub project_id: String,
    pub directory: String,
    pub workspace_identity: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub version: String,
    pub time: SessionTimeInfo,
    pub summary: Option<SessionSummaryInfo>,
    pub share: Option<SessionShareInfo>,
    pub permission: Option<PermissionRulesetInfo>,
    pub task: Option<opencode_types::SessionTask>,
}

#[derive(Debug, Serialize)]
pub struct SessionTimeInfo {
    pub created: i64,
    pub updated: i64,
    pub compacting: Option<i64>,
    pub archived: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct SessionSummaryInfo {
    pub additions: u64,
    pub deletions: u64,
    pub files: u64,
}

#[derive(Debug, Serialize)]
pub struct SessionShareInfo {
    pub url: String,
}

#[derive(Debug, Serialize)]
pub struct PermissionRulesetInfo {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub mode: Option<String>,
}

fn session_to_info(session: &opencode_session::Session) -> SessionInfo {
    SessionInfo {
        id: session.id.clone(),
        slug: session.slug.clone(),
        project_id: session.project_id.clone(),
        directory: session.directory.clone(),
        workspace_identity: session.workspace_identity.clone(),
        parent_id: session.parent_id.clone(),
        title: session.title.clone(),
        version: session.version.clone(),
        time: SessionTimeInfo {
            created: session.time.created,
            updated: session.time.updated,
            compacting: session.time.compacting,
            archived: session.time.archived,
        },
        summary: session.summary.as_ref().map(|s| SessionSummaryInfo {
            additions: s.additions,
            deletions: s.deletions,
            files: s.files,
        }),
        share: session
            .share
            .as_ref()
            .map(|s| SessionShareInfo { url: s.url.clone() }),
        permission: session.permission.as_ref().map(|p| PermissionRulesetInfo {
            allow: p.allow.clone(),
            deny: p.deny.clone(),
            mode: p.mode.clone(),
        }),
        task: session.task.clone(),
    }
}

/// The provider/model a session last ran on, from the newest turn that recorded
/// one. Assistant turns persist `model_provider`/`model_id` in their metadata,
/// so this survives a server restart and is the durable source of truth for a
/// resumed session that did not pass an explicit model.
fn session_recorded_model(session: &opencode_session::Session) -> Option<String> {
    session.messages.iter().rev().find_map(|message| {
        let provider = message
            .metadata
            .get("model_provider")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty());
        let model = message
            .metadata
            .get("model_id")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())?;
        Some(match provider {
            Some(provider) => format!("{provider}/{model}"),
            None => model.to_string(),
        })
    })
}

async fn persist_sessions_if_enabled(state: &Arc<ServerState>) {
    if let Err(err) = state.sync_sessions_to_storage().await {
        tracing::error!("failed to sync sessions to storage: {}", err);
    }
}

/// Resolve the provider/model used for automatic session titles.
///
/// Priority: a configured `title` agent model, then the explicit `small_model`
/// config or the vanilla provider small-model family priority. `None` means the
/// caller should fall back to the session's own provider/model.
fn resolve_title_model(
    state: &ServerState,
    provider_id: &str,
    directory: &str,
    config_small_model: Option<&str>,
) -> Option<(Arc<dyn opencode_provider::Provider>, String)> {
    let providers = state.providers.read().unwrap();

    let agent_model = crate::agentic::build_agent_registry(directory)
        .get("title")
        .and_then(|agent| agent.model.clone());

    let (title_provider_id, title_model_id) = if let Some(model) = agent_model {
        (model.provider_id, model.model_id)
    } else {
        providers.get_small_model(provider_id, config_small_model)?
    };

    let provider = providers.get_provider(&title_provider_id).ok()?;
    provider.get_model(&title_model_id)?;
    Some((provider, title_model_id))
}

/// Upgrade the placeholder title to an LLM-generated one on the non-agentic
/// `/stream` path, which has no prompt runner to do it. No-op once the title has
/// been finalized or manually renamed.
fn spawn_title_upgrade(
    state: Arc<ServerState>,
    session_id: String,
    provider: Arc<dyn opencode_provider::Provider>,
    model_id: String,
    first_user_text: String,
) {
    tokio::spawn(async move {
        let Some(generated) = opencode_session::generate_session_title_llm(
            &first_user_text,
            provider,
            &model_id,
            &session_id,
        )
        .await
        else {
            return;
        };

        let mut sessions = state.sessions.lock().await;
        let Some(session) = sessions.get_mut(&session_id) else {
            return;
        };
        if !session.should_generate_title() {
            return;
        }
        session.finalize_auto_title(generated);
        drop(sessions);

        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": session_id,
                "source": "prompt.title",
            })
            .to_string(),
        );
        persist_sessions_if_enabled(&state).await;
    });
}

async fn list_sessions(
    State(state): State<Arc<ServerState>>,
    Query(query): Query<ListSessionsQuery>,
) -> Result<Json<Vec<SessionInfo>>> {
    let workspace_identity = query
        .workspace_identity
        .as_deref()
        .and_then(opencode_session::Session::canonical_workspace_identity);
    let filter = opencode_session::SessionFilter {
        directory: query.directory,
        workspace_identity,
        roots: query.roots.unwrap_or(false),
        start: query.start,
        search: query.search,
        limit: query.limit,
    };
    let manager = state.sessions.lock().await;
    let sessions = manager.list_filtered(filter);
    let infos: Vec<SessionInfo> = sessions.into_iter().map(session_to_info).collect();
    Ok(Json(infos))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum SessionRunStatus {
    Idle,
    Busy,
    Queued {
        position: usize,
        depth: usize,
    },
    Retry {
        attempt: u32,
        message: String,
        next: i64,
    },
}

impl Default for SessionRunStatus {
    fn default() -> Self {
        Self::Idle
    }
}

static SESSION_RUN_STATUS: Lazy<RwLock<HashMap<String, SessionRunStatus>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// How long abort waits for the cooperative prompt-token path (which lets tools
/// kill their child processes) before the hard run-cancel drops the run future.
const ABORT_HARD_CANCEL_GRACE: std::time::Duration = std::time::Duration::from_millis(250);

static ACTIVE_PROMPTS: Lazy<RwLock<HashMap<String, Arc<opencode_session::SessionPrompt>>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// Maximum number of accepted-but-not-yet-active prompts per session.
const SESSION_QUEUE_LIMIT: usize = 32;

/// A prompt that has been durably accepted and materialized into the session,
/// awaiting its turn in the per-session FIFO queue.
#[derive(Clone)]
struct PendingPrompt {
    message_id: String,
    prompt_text: String,
    /// Explicit non-text parts (e.g. CLI file attachments) to apply to the
    /// materialized user message when this prompt's turn drains.
    parts: Vec<opencode_session::PartInput>,
    provider: Arc<dyn opencode_provider::Provider>,
    provider_id: String,
    model_id: String,
    variant: Option<String>,
    agent: Option<String>,
}

/// Shared, per-session ordering state. `active` means a runner (or the drain
/// loop) owns the session; exactly one drain runs per session at a time.
#[derive(Default)]
struct SessionQueue {
    pending: VecDeque<PendingPrompt>,
    active: bool,
    next_seq: u64,
    /// Cancels the currently running turn. `abort` triggers this so a run parked
    /// on a non-cancellable await is dropped and finalized instead of wedging.
    run_cancel: Option<opencode_tool::CancellationToken>,
    /// BUG-057: set by abort before cancelling the active run so the drain loop
    /// cannot pop and start another queued prompt while the abort grace elapses.
    stopping: bool,
}

static SESSION_QUEUES: Lazy<Mutex<HashMap<String, SessionQueue>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// FEAT-048: a running `task` subagent run, keyed by child session id. Foreground
/// runs register a `promote_tx` so `ctrl+b` can promote them to background;
/// explicit background runs register with `promoted = true` and no sender.
struct TaskRun {
    parent_id: String,
    promoted: Arc<AtomicBool>,
    promote_tx: Option<oneshot::Sender<()>>,
}

static TASK_RUNS: Lazy<Mutex<HashMap<String, TaskRun>>> = Lazy::new(|| Mutex::new(HashMap::new()));

async fn set_session_run_status(
    state: &Arc<ServerState>,
    session_id: &str,
    status: SessionRunStatus,
) {
    {
        let mut statuses = SESSION_RUN_STATUS.write().await;
        match &status {
            SessionRunStatus::Idle => {
                statuses.remove(session_id);
            }
            _ => {
                statuses.insert(session_id.to_string(), status.clone());
            }
        }
    }

    if let Some(repo) = &state.session_run_repo {
        let owner_pid = std::process::id();
        let result = match &status {
            SessionRunStatus::Idle => repo.mark_idle(session_id, owner_pid).await,
            SessionRunStatus::Busy => repo.mark_running(session_id, owner_pid, "busy").await,
            SessionRunStatus::Queued { .. } => {
                repo.mark_running(session_id, owner_pid, "queued").await
            }
            SessionRunStatus::Retry { .. } => {
                repo.mark_running(session_id, owner_pid, "retry").await
            }
        };
        if let Err(err) = result {
            tracing::warn!(
                %err,
                session_id,
                "failed to persist session run status"
            );
        }
    }

    state.broadcast(
        &serde_json::json!({
            "type": "session.status",
            "sessionID": session_id,
            "status": status,
        })
        .to_string(),
    );
}

async fn session_status(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<HashMap<String, SessionStatusInfo>>> {
    let run_status = SESSION_RUN_STATUS.read().await.clone();
    let mut status: HashMap<String, SessionStatusInfo> = {
        let manager = state.sessions.lock().await;
        let sessions = manager.list();
        sessions
            .into_iter()
            .map(|s| {
                let lifecycle_status = match s.status {
                    opencode_session::SessionStatus::Active => "active",
                    opencode_session::SessionStatus::Completed => "completed",
                    opencode_session::SessionStatus::Archived => "archived",
                    opencode_session::SessionStatus::Compacting => "compacting",
                };
                let run = run_status.get(&s.id).cloned().unwrap_or_default();
                let (status, idle, busy, attempt, message, next, position, depth) = match run {
                    SessionRunStatus::Idle => (
                        lifecycle_status.to_string(),
                        true,
                        false,
                        None,
                        None,
                        None,
                        None,
                        None,
                    ),
                    SessionRunStatus::Busy => (
                        "busy".to_string(),
                        false,
                        true,
                        None,
                        None,
                        None,
                        None,
                        None,
                    ),
                    SessionRunStatus::Queued { position, depth } => (
                        "queued".to_string(),
                        false,
                        true,
                        None,
                        None,
                        None,
                        Some(position),
                        Some(depth),
                    ),
                    SessionRunStatus::Retry {
                        attempt,
                        message,
                        next,
                    } => (
                        "retry".to_string(),
                        false,
                        true,
                        Some(attempt),
                        Some(message),
                        Some(next),
                        None,
                        None,
                    ),
                };
                (
                    s.id.clone(),
                    SessionStatusInfo {
                        status,
                        idle,
                        busy,
                        loading: false,
                        attempt,
                        message,
                        next,
                        position,
                        depth,
                    },
                )
            })
            .collect()
    };

    // Another local server may own an active run for a shared session. Merge
    // its durable marker so every server reports the same running sessions.
    if let Some(repo) = &state.session_run_repo {
        match repo.list_live_runs().await {
            Ok(runs) => {
                for run in runs {
                    if let Some(info) = status.get_mut(&run.session_id) {
                        if info.idle {
                            *info = SessionStatusInfo {
                                status: run.status,
                                idle: false,
                                busy: true,
                                loading: false,
                                attempt: None,
                                message: None,
                                next: None,
                                position: None,
                                depth: None,
                            };
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(%err, "failed to read durable session run statuses");
            }
        }
    }

    // FEAT-104: derive the per-session working indicator after every status
    // source (in-memory + durable merge) is final. A non-idle run is "loading"
    // only when it is not parked awaiting a permission or question anywhere in
    // its session scope (self + descendants).
    let session_ids: Vec<String> = status.keys().cloned().collect();
    for session_id in session_ids {
        let awaiting_input = !pending_permissions_for_session(&state, &session_id)
            .await
            .is_empty()
            || !pending_questions_for_session(&state, &session_id)
                .await
                .is_empty();
        if let Some(info) = status.get_mut(&session_id) {
            info.loading = !info.idle && !awaiting_input;
        }
    }

    Ok(Json(status))
}

#[derive(Debug, Serialize)]
pub struct SessionStatusInfo {
    pub status: String,
    pub idle: bool,
    pub busy: bool,
    pub loading: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct CreateSessionRequest {
    pub parent_id: Option<String>,
    pub title: Option<String>,
    pub permission: Option<PermissionRulesetInput>,
}

#[derive(Debug, Deserialize)]
pub struct CreateSessionQuery {
    pub directory: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PermissionRulesetInput {
    pub allow: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
    pub mode: Option<String>,
}

async fn create_session(
    State(state): State<Arc<ServerState>>,
    Extension(open_code_dir): Extension<OpenCodeDirectory>,
    Query(query): Query<CreateSessionQuery>,
    Json(req): Json<CreateSessionRequest>,
) -> Result<Json<SessionInfo>> {
    let directory = query
        .directory
        .filter(|d| !d.is_empty())
        .or_else(|| open_code_dir.0.clone())
        .unwrap_or_else(|| {
            std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| ".".to_string())
        });
    let session = if let Some(parent_id) = &req.parent_id {
        state
            .sessions
            .lock()
            .await
            .create_child(parent_id)
            .ok_or_else(|| ApiError::SessionNotFound(parent_id.clone()))?
    } else {
        state.sessions.lock().await.create("default", directory)
    };
    state.mark_session_hydrated(&session.id).await;
    persist_sessions_if_enabled(&state).await;
    Ok(Json(session_to_info(&session)))
}

async fn get_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<SessionInfo>> {
    let sessions = state.sessions.lock().await;
    let session = sessions
        .get(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id))?;
    Ok(Json(session_to_info(session)))
}

async fn delete_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let deleted_ids = {
        let mut sessions = state.sessions.lock().await;
        if sessions.get(&id).is_none() {
            return Err(ApiError::SessionNotFound(id.clone()));
        }

        let mut ids = vec![id.clone()];
        collect_descendant_ids(&sessions, &id, &mut ids);
        sessions.delete(&id);
        ids
    };

    state
        .delete_sessions_from_storage(&deleted_ids)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    {
        let mut unhydrated = state.unhydrated_sessions.lock().await;
        for id in &deleted_ids {
            unhydrated.remove(id);
        }
    }

    SESSION_RUN_STATUS.write().await.remove(&id);
    SESSION_QUEUES.lock().await.remove(&id);
    for deleted_id in &deleted_ids {
        reject_pending_questions_for_session(&state, deleted_id).await;
    }
    Ok(Json(serde_json::json!({ "deleted": true })))
}

/// Collect the ids of every descendant session of `parent_id`.
fn collect_descendant_ids(
    sessions: &opencode_session::SessionManager,
    parent_id: &str,
    out: &mut Vec<String>,
) {
    for child in sessions.children(parent_id) {
        out.push(child.id.clone());
        collect_descendant_ids(sessions, &child.id, out);
    }
}

async fn get_session_children(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<SessionInfo>>> {
    let manager = state.sessions.lock().await;
    let children = manager.children(&id);
    Ok(Json(children.into_iter().map(session_to_info).collect()))
}

#[derive(Debug, Serialize)]
pub struct TodoInfo {
    pub id: String,
    pub content: String,
    pub status: String,
    pub priority: String,
}

static TODO_MANAGER: Lazy<opencode_session::TodoManager> =
    Lazy::new(opencode_session::TodoManager::new);

async fn get_session_todos(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<TodoInfo>>> {
    let sessions = state.sessions.lock().await;
    if sessions.get(&id).is_none() {
        return Err(ApiError::SessionNotFound(id));
    }
    drop(sessions);

    let todos = TODO_MANAGER.get(&id).await;
    let items = todos
        .into_iter()
        .enumerate()
        .map(|(idx, todo)| TodoInfo {
            id: format!("{}_{}", id, idx),
            content: todo.content,
            status: todo.status,
            priority: todo.priority,
        })
        .collect();
    Ok(Json(items))
}

#[derive(Debug, Deserialize)]
pub struct ForkSessionRequest {
    #[serde(default)]
    pub message_id: Option<String>,
    /// Vanilla-explicit boundary: `"through"` copies the whole session,
    /// `"before"` copies messages strictly before `message_id`. When absent,
    /// the legacy `Option<message_id>` behaviour is preserved.
    #[serde(default, rename = "type")]
    pub boundary: Option<String>,
}

async fn fork_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<ForkSessionRequest>,
) -> Result<Json<SessionInfo>> {
    let message_id = match req.boundary.as_deref() {
        Some("through") => None,
        Some("before") => req.message_id.clone(),
        _ => req.message_id.clone(),
    };
    state
        .ensure_session_loaded(&id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let forked = state
        .sessions
        .lock()
        .await
        .fork(&id, message_id.as_deref())
        .ok_or_else(|| ApiError::SessionNotFound(id))?;
    state.mark_session_hydrated(&forked.id).await;
    persist_sessions_if_enabled(&state).await;
    Ok(Json(session_to_info(&forked)))
}

async fn share_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<SessionShareInfo>> {
    let mut sessions = state.sessions.lock().await;
    let share_url = format!("https://share.opencode.ai/{}", id);
    sessions
        .share(&id, share_url.clone())
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(SessionShareInfo { url: share_url }))
}

async fn unshare_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let mut sessions = state.sessions.lock().await;
    sessions
        .unshare(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(serde_json::json!({ "unshared": true })))
}

#[derive(Debug, Deserialize)]
pub struct ArchiveSessionRequest {
    pub archive: Option<bool>,
}

async fn archive_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<ArchiveSessionRequest>,
) -> Result<Json<SessionInfo>> {
    let mut sessions = state.sessions.lock().await;
    let info = if req.archive.unwrap_or(true) {
        let updated = sessions
            .set_archived(&id, None)
            .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
        session_to_info(&updated)
    } else {
        let session = sessions
            .get(&id)
            .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
        session_to_info(session)
    };
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(info))
}

#[derive(Debug, Deserialize)]
pub struct SetTitleRequest {
    pub title: String,
}

async fn set_session_title(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<SetTitleRequest>,
) -> Result<Json<SessionInfo>> {
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    session.set_title(&req.title);
    session.mark_title_user_owned();
    let info = session_to_info(session);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(info))
}

async fn set_session_permission(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<PermissionRulesetInput>,
) -> Result<Json<SessionInfo>> {
    let mut sessions = state.sessions.lock().await;
    let updated = sessions
        .set_permission(
            &id,
            opencode_session::PermissionRuleset {
                allow: req.allow.unwrap_or_default(),
                deny: req.deny.unwrap_or_default(),
                mode: req.mode,
            },
        )
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    let info = session_to_info(&updated);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(info))
}

async fn get_session_summary(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Option<SessionSummaryInfo>>> {
    let sessions = state.sessions.lock().await;
    let session = sessions
        .get(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    Ok(Json(session.summary.as_ref().map(|s| SessionSummaryInfo {
        additions: s.additions,
        deletions: s.deletions,
        files: s.files,
    })))
}

#[derive(Debug, Deserialize)]
pub struct SetSummaryRequest {
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
    pub files: Option<u64>,
}

async fn set_session_summary(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<SetSummaryRequest>,
) -> Result<Json<SessionInfo>> {
    let mut sessions = state.sessions.lock().await;
    let updated = sessions
        .set_summary(
            &id,
            opencode_session::SessionSummary {
                additions: req.additions.unwrap_or(0),
                deletions: req.deletions.unwrap_or(0),
                files: req.files.unwrap_or(0),
                diffs: None,
            },
        )
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    let info = session_to_info(&updated);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(info))
}

async fn start_compaction(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    // Manual `/compact` is the only permitted compaction path (BUG-128). It
    // runs the shared compaction kernel directly; ORT never compacts
    // automatically. Previously this only flipped the session status to
    // `compacting` and never compacted anything, while the TUI called a
    // different (non-existent) route, so the command looked broken.
    state
        .ensure_session_loaded(&id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let summary = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&id)
            .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
        opencode_session::prompt::compact_session_history(session)
    };

    let compacted = summary.is_some();
    state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": id,
            "source": "session.compacted",
        })
        .to_string(),
    );
    persist_sessions_if_enabled(&state).await;

    Ok(Json(serde_json::json!({
        "success": compacted,
        "compacted": compacted,
        "summary": summary,
    })))
}

#[derive(Debug, Deserialize)]
pub struct MessagePageQuery {
    pub limit: Option<usize>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub around: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MessagePageInfo {
    pub messages: Vec<MessageInfo>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub has_older: bool,
    pub has_newer: bool,
    pub total_count: u64,
}

#[derive(Debug, Serialize)]
pub struct TimelineEntryInfo {
    pub id: String,
    pub created_at: i64,
    pub preview: String,
}

#[derive(Debug, Deserialize)]
pub struct SendMessageRequest {
    pub content: String,
    pub model: Option<String>,
    pub variant: Option<String>,
    pub stream: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct MessageInfo {
    pub id: String,
    pub session_id: String,
    pub role: String,
    pub parts: Vec<PartInfo>,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub finish: Option<String>,
    pub error: Option<String>,
    /// True while this user message is accepted into the session queue but has
    /// not yet been consumed by a run.
    pub queued: bool,
    pub cost: f64,
    /// Decode tokens/second for this assistant step (`FUTURE-PROOFING-018`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tok_per_s: Option<f64>,
    pub tokens: MessageTokensInfo,
}

#[derive(Debug, Serialize, Default)]
pub struct MessageTokensInfo {
    pub input: u64,
    pub output: u64,
    pub reasoning: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Debug, Serialize)]
pub struct PartInfo {
    pub id: String,
    #[serde(rename = "type")]
    pub part_type: String,
    pub text: Option<String>,
    pub file: Option<MessageFileInfo>,
    pub tool_call: Option<ToolCallInfo>,
    pub tool_result: Option<ToolResultInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synthetic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct MessageFileInfo {
    pub url: String,
    pub filename: String,
    pub mime: String,
}

#[derive(Debug, Serialize)]
pub struct ToolCallInfo {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct ToolResultInfo {
    pub tool_call_id: String,
    pub content: String,
    pub is_error: bool,
}

fn message_role_name(role: &opencode_session::MessageRole) -> &'static str {
    match role {
        opencode_session::MessageRole::User => "user",
        opencode_session::MessageRole::Assistant => "assistant",
        opencode_session::MessageRole::System => "system",
        opencode_session::MessageRole::Tool => "tool",
    }
}

fn part_type_name(part_type: &opencode_session::PartType) -> &'static str {
    match part_type {
        opencode_session::PartType::Text { .. } => "text",
        opencode_session::PartType::ToolCall { .. } => "tool_call",
        opencode_session::PartType::ToolResult { .. } => "tool_result",
        opencode_session::PartType::Reasoning { .. } => "reasoning",
        opencode_session::PartType::File { .. } => "file",
        opencode_session::PartType::StepStart { .. } => "step_start",
        opencode_session::PartType::StepFinish { .. } => "step_finish",
        opencode_session::PartType::Snapshot { .. } => "snapshot",
        opencode_session::PartType::Patch { .. } => "patch",
        opencode_session::PartType::Agent { .. } => "agent",
        opencode_session::PartType::Subtask { .. } => "subtask",
        opencode_session::PartType::Retry { .. } => "retry",
        opencode_session::PartType::Compaction { .. } => "compaction",
    }
}

fn part_to_info(part: &opencode_session::MessagePart) -> PartInfo {
    let (synthetic, ignored) = match &part.part_type {
        opencode_session::PartType::Text {
            synthetic, ignored, ..
        } => (*synthetic, *ignored),
        _ => (None, None),
    };
    PartInfo {
        id: part.id.clone(),
        part_type: part_type_name(&part.part_type).to_string(),
        text: match &part.part_type {
            opencode_session::PartType::Text { text, .. } => Some(text.clone()),
            opencode_session::PartType::Reasoning { text } => Some(text.clone()),
            // Surface the compaction summary so the transcript renders a visible
            // "compacted" block for manual `/compact`.
            opencode_session::PartType::Compaction { summary } => Some(summary.clone()),
            _ => None,
        },
        file: if let opencode_session::PartType::File {
            url,
            filename,
            mime,
        } = &part.part_type
        {
            Some(MessageFileInfo {
                url: url.clone(),
                filename: filename.clone(),
                mime: mime.clone(),
            })
        } else {
            None
        },
        tool_call: if let opencode_session::PartType::ToolCall { id, name, input } = &part.part_type
        {
            Some(ToolCallInfo {
                id: id.clone(),
                name: name.clone(),
                input: input.clone(),
            })
        } else {
            None
        },
        tool_result: if let opencode_session::PartType::ToolResult {
            tool_call_id,
            content,
            is_error,
        } = &part.part_type
        {
            Some(ToolResultInfo {
                tool_call_id: tool_call_id.clone(),
                content: content.clone(),
                is_error: *is_error,
            })
        } else {
            None
        },
        synthetic,
        ignored,
    }
}

fn message_to_info(session_id: &str, message: &opencode_session::SessionMessage) -> MessageInfo {
    let usage = message.usage.clone().unwrap_or_default();
    let model_id = message
        .metadata
        .get("model_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let model_provider = message
        .metadata
        .get("model_provider")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let model = match (model_provider.as_deref(), model_id.as_deref()) {
        (Some(provider), Some(model)) => Some(format!("{}/{}", provider, model)),
        (None, Some(model)) => Some(model.to_string()),
        _ => None,
    };
    let cost = if usage.total_cost > 0.0 {
        usage.total_cost
    } else {
        message
            .metadata
            .get("cost")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
    };

    MessageInfo {
        id: message.id.clone(),
        session_id: session_id.to_string(),
        role: message_role_name(&message.role).to_string(),
        parts: message.parts.iter().map(part_to_info).collect(),
        created_at: message.created_at.timestamp_millis(),
        completed_at: message
            .metadata
            .get("completed_at")
            .and_then(|v| v.as_i64()),
        agent: message
            .metadata
            .get("agent")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        model,
        mode: message
            .metadata
            .get("mode")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        finish: message
            .metadata
            .get("finish_reason")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        error: message
            .metadata
            .get("error")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        queued: is_queued_pending(message),
        cost,
        tok_per_s: message
            .metadata
            .get("perf_tok_per_s")
            .and_then(|v| v.as_f64()),
        tokens: MessageTokensInfo {
            input: usage.input_tokens,
            output: usage.output_tokens,
            reasoning: usage.reasoning_tokens,
            cache_read: usage.cache_read_tokens,
            cache_write: usage.cache_write_tokens,
        },
    }
}

fn session_parts_to_provider_content(
    parts: &[opencode_session::MessagePart],
) -> opencode_provider::Content {
    let has_non_text = parts
        .iter()
        .any(|part| !matches!(part.part_type, opencode_session::PartType::Text { .. }));

    if !has_non_text {
        let text = parts
            .iter()
            .filter_map(|part| match &part.part_type {
                opencode_session::PartType::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        return opencode_provider::Content::Text(text);
    }

    let content_parts = parts
        .iter()
        .filter_map(|part| match &part.part_type {
            opencode_session::PartType::Text { text, .. } => Some(opencode_provider::ContentPart {
                content_type: "text".to_string(),
                text: Some(text.clone()),
                image_url: None,
                tool_use: None,
                tool_result: None,
                cache_control: None,
                filename: None,
                media_type: None,
                provider_options: None,
            }),
            opencode_session::PartType::ToolCall { id, name, input } => {
                Some(opencode_provider::ContentPart {
                    content_type: "tool_use".to_string(),
                    text: None,
                    image_url: None,
                    tool_use: Some(opencode_provider::ToolUse {
                        id: id.clone(),
                        name: name.clone(),
                        input: input.clone(),
                    }),
                    tool_result: None,
                    cache_control: None,
                    filename: None,
                    media_type: None,
                    provider_options: None,
                })
            }
            opencode_session::PartType::ToolResult {
                tool_call_id,
                content,
                is_error,
            } => Some(opencode_provider::ContentPart {
                content_type: "tool_result".to_string(),
                text: None,
                image_url: None,
                tool_use: None,
                tool_result: Some(opencode_provider::ToolResult {
                    tool_use_id: tool_call_id.clone(),
                    content: content.clone(),
                    is_error: Some(*is_error),
                }),
                cache_control: None,
                filename: None,
                media_type: None,
                provider_options: None,
            }),
            opencode_session::PartType::Compaction { summary } => {
                Some(opencode_provider::ContentPart {
                    content_type: "text".to_string(),
                    text: Some(summary.clone()),
                    image_url: None,
                    tool_use: None,
                    tool_result: None,
                    cache_control: None,
                    filename: None,
                    media_type: None,
                    provider_options: None,
                })
            }
            _ => None,
        })
        .collect::<Vec<_>>();

    opencode_provider::Content::Parts(content_parts)
}

fn session_messages_to_provider_messages(
    session_messages: &[opencode_session::SessionMessage],
) -> Vec<opencode_provider::Message> {
    session_messages
        .iter()
        .map(|message| {
            let role = match message.role {
                opencode_session::MessageRole::User => opencode_provider::Role::User,
                opencode_session::MessageRole::Assistant => opencode_provider::Role::Assistant,
                opencode_session::MessageRole::System => opencode_provider::Role::System,
                opencode_session::MessageRole::Tool => opencode_provider::Role::Tool,
            };
            opencode_provider::Message {
                role,
                content: session_parts_to_provider_content(&message.parts),
                cache_control: None,
                provider_options: None,
            }
        })
        .collect()
}

async fn resolve_provider_and_model(
    state: &ServerState,
    request_model: Option<&str>,
    config_model: Option<&str>,
    config_provider: Option<&str>,
) -> Result<(Arc<dyn opencode_provider::Provider>, String, String)> {
    let providers = state.providers.read().unwrap();
    let resolve_from_model = |model: &str| -> Result<(String, String)> {
        providers
            .parse_model_string(model)
            .ok_or_else(|| ApiError::BadRequest(format!("Model not found: {}", model)))
    };

    let (provider_id, model_id) = if let Some(model) = request_model {
        resolve_from_model(model)?
    } else if let Some(model) = config_model {
        if let Some(provider_id) = config_provider {
            (provider_id.to_string(), model.to_string())
        } else {
            resolve_from_model(model)?
        }
    } else if let Some(ollama) = providers.get_provider("ollama").ok() {
        if ollama.get_model("qwen3:30b").is_some() {
            ("ollama".to_string(), "qwen3:30b".to_string())
        } else {
            let first = providers
                .list_models()
                .into_iter()
                .next()
                .ok_or_else(|| ApiError::BadRequest("No providers configured".to_string()))?;
            (first.provider, first.id)
        }
    } else {
        let first = providers
            .list_models()
            .into_iter()
            .next()
            .ok_or_else(|| ApiError::BadRequest("No providers configured".to_string()))?;
        (first.provider, first.id)
    };

    let disabled_providers = load_runtime_config_from_disk()
        .map(|config| config.disabled_providers)
        .unwrap_or_default();
    let provider = providers.get_provider(&provider_id).map_err(|_| {
        ApiError::ProviderError(unavailable_provider_message(
            &provider_id,
            &model_id,
            &disabled_providers,
        ))
    })?;
    if provider.get_model(&model_id).is_none() {
        return Err(ApiError::BadRequest(format!(
            "Model `{}` not found for provider `{}`",
            model_id, provider_id
        )));
    }

    Ok((provider, provider_id, model_id))
}

fn unavailable_provider_message(
    provider_id: &str,
    model_id: &str,
    disabled_providers: &[String],
) -> String {
    if disabled_providers.iter().any(|id| id == provider_id) {
        return format!(
            "Provider '{}' is excluded by `disabled_providers` config (FEAT-109), so model '{}' cannot run. Remove '{}' from the project or fleet config to use it.",
            provider_id, model_id, provider_id
        );
    }
    format!(
        "Provider '{}' is not available for model '{}'. {}",
        provider_id,
        model_id,
        unavailable_provider_hint(provider_id)
    )
}

fn unavailable_provider_hint(provider_id: &str) -> String {
    let env_vars: &[&str] = match provider_id {
        "anthropic" => &["ANTHROPIC_API_KEY"],
        "openai" => &["OPENAI_API_KEY"],
        "deepseek" => &["DEEPSEEK_API_KEY"],
        "sail" => &["SAIL_RESEARCH_API_KEY", "SAIL_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "ollama" => &["OLLAMA_HOST"],
        _ => &[],
    };

    if env_vars.is_empty() {
        return "Configure credentials for this provider and restart the server.".to_string();
    }

    format!(
        "Set {} or configure this provider's API key, then restart the server.",
        env_vars.join(" or ")
    )
}

#[cfg(test)]
mod provider_resolution_tests {
    use super::*;

    #[test]
    fn unavailable_deepseek_provider_message_includes_auth_hint() {
        let message = unavailable_provider_message("deepseek", "deepseek-v4-flash", &[]);

        assert!(message.contains("Provider 'deepseek' is not available"));
        assert!(message.contains("model 'deepseek-v4-flash'"));
        assert!(message.contains("DEEPSEEK_API_KEY"));
    }

    #[test]
    fn unavailable_sail_provider_message_includes_auth_hint() {
        let message = unavailable_provider_message("sail", "zai-org/GLM-5.3", &[]);

        assert!(message.contains("Provider 'sail' is not available"));
        assert!(message.contains("model 'zai-org/GLM-5.3'"));
        assert!(message.contains("SAIL_RESEARCH_API_KEY"));
    }

    #[test]
    fn disabled_provider_message_explains_config_exclusion() {
        let disabled = vec!["deepseek".to_string()];
        let message = unavailable_provider_message("deepseek", "deepseek-flash", &disabled);

        assert!(message.contains("excluded by `disabled_providers` config"));
        assert!(message.contains("deepseek-flash"));
        assert!(!message.contains("DEEPSEEK_API_KEY"));
    }
}

#[cfg(test)]
mod model_hierarchy_validation_tests {
    use super::*;
    use opencode_provider::{
        ChatRequest, ChatResponse, ModelInfo, Provider, ProviderError, ProviderRegistry,
        StreamResult,
    };

    struct StubProvider {
        id: &'static str,
        models: Vec<ModelInfo>,
    }

    #[async_trait::async_trait]
    impl Provider for StubProvider {
        fn id(&self) -> &str {
            self.id
        }

        fn name(&self) -> &str {
            self.id
        }

        fn models(&self) -> Vec<ModelInfo> {
            self.models.clone()
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            self.models.iter().find(|model| model.id == id)
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }
    }

    fn model(provider: &str, id: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            name: id.to_string(),
            provider: provider.to_string(),
            context_window: 8192,
            max_output_tokens: 1024,
            supports_vision: false,
            supports_tools: false,
            cost_per_million_input: 0.0,
            cost_per_million_output: 0.0,
        }
    }

    fn registry() -> ProviderRegistry {
        let mut registry = ProviderRegistry::new();
        registry.register(StubProvider {
            id: "p1",
            models: vec![model("p1", "m1"), model("p1", "m2")],
        });
        registry.register(StubProvider {
            id: "p2",
            models: vec![model("p2", "m3")],
        });
        registry.register(StubProvider {
            id: "excluded",
            models: vec![model("excluded", "m4")],
        });
        registry
    }

    fn config() -> AppConfig {
        AppConfig {
            disabled_providers: vec!["excluded".to_string()],
            ..Default::default()
        }
    }

    #[test]
    fn rejects_duplicates_and_more_than_two_fallbacks() {
        let registry = registry();
        let config = config();

        let err = validate_and_filter_model_hierarchy(
            &config,
            &registry,
            "p1/m1",
            &["p1/m1".to_string()],
        )
        .unwrap_err();
        assert!(err.contains("Duplicate"));

        let err = validate_and_filter_model_hierarchy(
            &config,
            &registry,
            "p1/m1",
            &["p2/m3".to_string(), "p2/m3".to_string()],
        )
        .unwrap_err();
        assert!(err.contains("Duplicate"));

        let err = validate_and_filter_model_hierarchy(
            &config,
            &registry,
            "p1/m1",
            &[
                "p1/m2".to_string(),
                "p2/m3".to_string(),
                "p2/m3".to_string(),
            ],
        )
        .unwrap_err();
        assert!(err.contains("At most 2"));
    }

    #[test]
    fn rejects_unavailable_or_excluded_selected_model() {
        let registry = registry();
        let config = config();

        let err =
            validate_and_filter_model_hierarchy(&config, &registry, "p1/missing", &[]).unwrap_err();
        assert!(err.contains("unavailable"));
        assert!(err.contains("m1") || err.contains("missing"));

        let err = validate_and_filter_model_hierarchy(&config, &registry, "excluded/m4", &[])
            .unwrap_err();
        assert!(err.contains("excluded by `disabled_providers`"));
    }

    #[test]
    fn skips_excluded_and_unavailable_fallbacks_with_warnings() {
        let registry = registry();
        let config = config();

        let (model, kept, warnings) = validate_and_filter_model_hierarchy(
            &config,
            &registry,
            "p1/m1",
            &["excluded/m4".to_string(), "p1/missing".to_string()],
        )
        .unwrap();
        assert_eq!(model, "p1/m1");
        assert!(kept.is_empty());
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("excluded by `disabled_providers`"));
        assert!(warnings[1].contains("unavailable"));

        let (_, kept, warnings) = validate_and_filter_model_hierarchy(
            &config,
            &registry,
            "p1/m1",
            &["excluded/m4".to_string(), "p2/m3".to_string()],
        )
        .unwrap();
        assert_eq!(kept, vec!["p2/m3".to_string()]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("excluded/m4"));
    }
}

#[cfg(test)]
mod session_queue_tests {
    use super::*;
    use opencode_provider::{ChatRequest, ChatResponse, ModelInfo, ProviderError, StreamResult};
    use std::sync::atomic::AtomicUsize;

    /// Provider that is never expected to stream in these queue tests.
    struct NullProvider;

    #[async_trait::async_trait]
    impl opencode_provider::Provider for NullProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            Vec::new()
        }

        fn get_model(&self, _id: &str) -> Option<&ModelInfo> {
            None
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }
    }

    fn null_provider() -> Arc<dyn opencode_provider::Provider> {
        Arc::new(NullProvider)
    }

    /// Provider whose stream blocks until the test releases the gate, so the
    /// first turn stays active and later prompts must queue.
    struct GatedProvider {
        model: ModelInfo,
        gate: Arc<tokio::sync::Semaphore>,
    }

    impl GatedProvider {
        fn new(gate: Arc<tokio::sync::Semaphore>) -> Self {
            Self {
                model: ModelInfo {
                    id: "model".to_string(),
                    name: "Gated Model".to_string(),
                    provider: "test".to_string(),
                    context_window: 8192,
                    max_output_tokens: 1024,
                    supports_vision: false,
                    supports_tools: false,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                gate,
            }
        }
    }

    #[async_trait::async_trait]
    impl opencode_provider::Provider for GatedProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            let permit = self.gate.acquire().await.expect("gate is never closed");
            permit.forget();
            Err(ProviderError::InvalidRequest(
                "stream disabled in test".to_string(),
            ))
        }
    }

    /// First model step blocks on a gate and then emits a `read` tool call; the
    /// next step returns final text. Requests are captured so the regression
    /// test can prove a steered queued prompt reaches the model exactly once.
    struct SteerRegressionProvider {
        model: ModelInfo,
        file_path: String,
        calls: AtomicUsize,
        first_call_gate: Arc<tokio::sync::Semaphore>,
        requests: Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    }

    impl SteerRegressionProvider {
        fn new(
            file_path: String,
            first_call_gate: Arc<tokio::sync::Semaphore>,
            requests: Arc<std::sync::Mutex<Vec<Vec<String>>>>,
        ) -> Self {
            Self {
                model: ModelInfo {
                    id: "steer-model".to_string(),
                    name: "Steer Model".to_string(),
                    provider: "test".to_string(),
                    context_window: 8192,
                    max_output_tokens: 1024,
                    supports_vision: false,
                    supports_tools: true,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                file_path,
                calls: AtomicUsize::new(0),
                first_call_gate,
                requests,
            }
        }
    }

    #[async_trait::async_trait]
    impl opencode_provider::Provider for SteerRegressionProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            if request.system.as_deref() == Some(opencode_core::SESSION_TITLE_PROMPT) {
                return Ok(Box::pin(futures::stream::empty()));
            }
            let texts: Vec<String> = request
                .messages
                .iter()
                .map(|message| match &message.content {
                    opencode_provider::Content::Text(text) => text.clone(),
                    _ => String::new(),
                })
                .collect();
            self.requests.lock().unwrap().push(texts);
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if call == 0 {
                let permit = self
                    .first_call_gate
                    .acquire()
                    .await
                    .expect("gate is never closed");
                permit.forget();
                let events = vec![
                    Ok(opencode_provider::StreamEvent::ToolCallStart {
                        id: "call_read".to_string(),
                        name: "read".to_string(),
                    }),
                    Ok(opencode_provider::StreamEvent::ToolCallEnd {
                        id: "call_read".to_string(),
                        name: "read".to_string(),
                        input: serde_json::json!({ "file_path": self.file_path }),
                    }),
                    Ok(opencode_provider::StreamEvent::Finish),
                ];
                Ok(Box::pin(futures::stream::iter(events)))
            } else {
                let events = vec![
                    Ok(opencode_provider::StreamEvent::TextDelta(
                        "done".to_string(),
                    )),
                    Ok(opencode_provider::StreamEvent::Finish),
                ];
                Ok(Box::pin(futures::stream::iter(events)))
            }
        }
    }

    async fn test_state_with_session() -> (Arc<ServerState>, String) {
        let state = Arc::new(ServerState::new());
        let session = state
            .sessions
            .lock()
            .await
            .create("default", "/tmp/gate001-queue-test");
        (state, session.id)
    }

    #[tokio::test]
    async fn fork_boundary_through_copies_all_and_before_excludes_target() {
        let (state, session_id) = test_state_with_session().await;
        let (first_id, second_id) = {
            let mut sessions = state.sessions.lock().await;
            let session = sessions.get_mut(&session_id).unwrap();
            let first = opencode_session::SessionMessage::user(&session_id, "one");
            let second = opencode_session::SessionMessage::user(&session_id, "two");
            session.messages.push(first.clone());
            session.messages.push(second.clone());
            (first.id, second.id)
        };

        let through = fork_session(
            State(state.clone()),
            Path(session_id.clone()),
            Json(ForkSessionRequest {
                message_id: None,
                boundary: Some("through".to_string()),
            }),
        )
        .await
        .unwrap()
        .0;

        let before = fork_session(
            State(state.clone()),
            Path(session_id.clone()),
            Json(ForkSessionRequest {
                message_id: Some(second_id.clone()),
                boundary: Some("before".to_string()),
            }),
        )
        .await
        .unwrap()
        .0;

        let sessions = state.sessions.lock().await;
        let through_messages = &sessions.get(&through.id).unwrap().messages;
        let before_messages = &sessions.get(&before.id).unwrap().messages;
        assert_eq!(through_messages.len(), 2, "through keeps the whole session");
        assert_eq!(
            before_messages.len(),
            1,
            "before excludes the target message"
        );
        assert_eq!(before_messages[0].get_text(), "one");
        assert_ne!(
            before_messages[0].id, first_id,
            "forked messages must get fresh IDs"
        );
        assert!(through_messages
            .iter()
            .all(|m| m.id != first_id && m.id != second_id && m.session_id == through.id));
        assert!(
            before_messages[0].session_id == before.id,
            "forked messages must belong to the fork session"
        );
        assert!(!before_messages.iter().any(|m| m.id == second_id));
    }

    /// Pretend a run already owns the session so `accept_prompt` never starts a
    /// drain; this keeps the queue bookkeeping deterministic.
    async fn pin_active(session_id: &str) {
        let mut queues = SESSION_QUEUES.lock().await;
        queues.entry(session_id.to_string()).or_default().active = true;
    }

    fn user_message_ids(session: &opencode_session::Session) -> Vec<String> {
        session
            .messages
            .iter()
            .filter(|message| matches!(message.role, opencode_session::MessageRole::User))
            .map(|message| message.id.clone())
            .collect()
    }

    #[tokio::test]
    async fn accept_prompt_materializes_exactly_one_message_per_prompt() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;

        let first = accept_prompt(
            &state,
            &session_id,
            "first".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
        let second = accept_prompt(
            &state,
            &session_id,
            "second".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
        let third = accept_prompt(
            &state,
            &session_id,
            "third".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

        assert!(!first.started && !second.started && !third.started);
        assert_eq!(
            (first.position, second.position, third.position, third.depth),
            (1, 2, 3, 3)
        );

        let ids = {
            let sessions = state.sessions.lock().await;
            let session = sessions.get(&session_id).unwrap();
            let ids = user_message_ids(session);
            assert_eq!(ids.len(), 3, "one materialized user message per prompt");
            assert!(session
                .messages
                .iter()
                .filter(|m| { matches!(m.role, opencode_session::MessageRole::User) })
                .all(|m| {
                    m.metadata
                        .get("queued_pending")
                        .and_then(|value| value.as_bool())
                        == Some(true)
                }));
            ids
        };
        assert_eq!(
            ids.iter().collect::<std::collections::HashSet<_>>().len(),
            3,
            "materialized message IDs must be unique"
        );
        assert!(ids.contains(&first.message_id));
        assert!(ids.contains(&second.message_id));

        // Explicit cancel removes exactly the waiting prompt and its message.
        let cancelled = cancel_queued_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(CancelQueuedPromptRequest {
                message_id: second.message_id.clone(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(cancelled.0["cancelled"], true);

        let sessions = state.sessions.lock().await;
        let remaining = user_message_ids(sessions.get(&session_id).unwrap());
        assert_eq!(remaining.len(), 2);
        assert!(!remaining.contains(&second.message_id));
        assert!(remaining.contains(&first.message_id));
        drop(sessions);
        assert_eq!(
            SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .map(|queue| queue.pending.len()),
            Some(2)
        );
    }

    #[tokio::test]
    async fn concurrent_accepts_do_not_drop_or_duplicate_prompts() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;

        let count = 8usize;
        let mut handles = Vec::new();
        for index in 0..count {
            let state = state.clone();
            let session_id = session_id.clone();
            handles.push(tokio::spawn(async move {
                accept_prompt(
                    &state,
                    &session_id,
                    format!("prompt {index}"),
                    null_provider(),
                    "test".to_string(),
                    "model".to_string(),
                    None,
                    None,
                )
                .await
                .unwrap()
            }));
        }

        let mut accepted = Vec::new();
        for handle in handles {
            accepted.push(handle.await.unwrap());
        }

        let mut positions: Vec<usize> = accepted.iter().map(|item| item.position).collect();
        positions.sort_unstable();
        assert_eq!(
            positions,
            (1..=count).collect::<Vec<_>>(),
            "each accepted prompt gets a distinct FIFO position"
        );

        let sessions = state.sessions.lock().await;
        let ids = user_message_ids(sessions.get(&session_id).unwrap());
        assert_eq!(ids.len(), count, "no accepted prompt may be dropped");
        assert_eq!(
            ids.iter().collect::<std::collections::HashSet<_>>().len(),
            count,
            "no accepted prompt may be materialized twice"
        );
        for item in &accepted {
            assert!(ids.contains(&item.message_id));
        }
    }

    #[tokio::test]
    async fn abort_cancels_active_run_and_clears_queued_prompts() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;

        let active = accept_prompt(
            &state,
            &session_id,
            "active".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
        let waiting = accept_prompt(
            &state,
            &session_id,
            "waiting".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

        ACTIVE_PROMPTS.write().await.insert(
            session_id.clone(),
            Arc::new(opencode_session::SessionPrompt::default()),
        );

        let aborted = abort_active_session_prompt(state.clone(), session_id.clone())
            .await
            .unwrap();
        assert_eq!(aborted.0["aborted"], true);
        assert!(
            aborted.0["cleared_queued"].as_u64().unwrap_or(0) >= 1,
            "abort must report the cleared queued prompt"
        );
        let _ = active;

        let sessions = state.sessions.lock().await;
        let ids = user_message_ids(sessions.get(&session_id).unwrap());
        assert!(
            !ids.contains(&waiting.message_id),
            "queued prompt must be removed so stop is complete"
        );
        drop(sessions);
        assert!(
            SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .is_none_or(|queue| queue.pending.is_empty()),
            "abort must clear the queue"
        );
    }

    #[tokio::test]
    async fn pop_for_steering_clears_marker_and_removes_queue_entry() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;
        let accepted = accept_prompt(
            &state,
            &session_id,
            "waiting".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

        let steer = take_queued_prompt_for_steering(
            state.clone(),
            session_id.clone(),
            "/tmp/gate001-queue-test".to_string(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .expect("compatible prompt should steer");
        assert_eq!(steer.message_id, accepted.message_id);
        assert_eq!(steer.materialized.id, accepted.message_id);
        assert_eq!(
            steer.materialized.get_text(),
            "waiting",
            "steering must carry the canonical materialized prompt text"
        );
        assert!(
            !steer.materialized.metadata.contains_key("queued_pending"),
            "the canonical steer message must not advertise queued"
        );
        assert_eq!(
            SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .map(|queue| queue.pending.len()),
            Some(0)
        );
        let sessions = state.sessions.lock().await;
        let message = sessions
            .get(&session_id)
            .unwrap()
            .messages
            .iter()
            .find(|message| message.id == accepted.message_id)
            .unwrap();
        assert!(
            message.metadata.get("queued_pending").is_none(),
            "steered prompt must stop advertising queued"
        );
        assert_eq!(
            steer.materialized.parts[0].id, message.parts[0].id,
            "steering must preserve the accept-time materialized part id"
        );
    }

    #[tokio::test]
    async fn steered_queued_prompt_is_materialized_once_and_sent_once() {
        let dir = std::env::temp_dir().join(format!("bug113-steer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp workspace");
        let file = dir.join("note.txt");
        std::fs::write(&file, "steer fixture").expect("fixture file");

        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let requests = Arc::new(std::sync::Mutex::new(Vec::<Vec<String>>::new()));
        let provider = Arc::new(SteerRegressionProvider::new(
            file.to_string_lossy().into_owned(),
            gate.clone(),
            requests.clone(),
        ));
        let state = Arc::new(ServerState::new());
        state
            .providers
            .write()
            .unwrap()
            .register_arc(provider.clone());
        let directory = dir.to_string_lossy().into_owned();
        let session_id = state.sessions.lock().await.create("default", &directory).id;

        let request = |message: &str| SessionPromptRequest {
            message: Some(message.to_string()),
            model: Some("test/steer-model".to_string()),
            variant: None,
            agent: Some("build".to_string()),
            command: None,
            arguments: None,
            parts: None,
        };

        let first = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(request("first prompt")),
        )
        .await
        .expect("first prompt accepted");
        assert_eq!(first.0["status"], "started");

        let mut first_call_started = false;
        for _ in 0..500 {
            if provider.calls.load(Ordering::SeqCst) >= 1 {
                first_call_started = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(first_call_started, "first model step should start");

        let queued = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(request("queued prompt")),
        )
        .await
        .expect("queued prompt accepted");
        assert_eq!(queued.0["status"], "queued");
        let queued_message_id = queued.0["message_id"].as_str().unwrap().to_string();

        gate.add_permits(1);
        let mut drained = false;
        for _ in 0..1000 {
            let status_idle = SESSION_RUN_STATUS.read().await.get(&session_id).is_none();
            let queue_empty = SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .map(|queue| queue.pending.is_empty() && !queue.active)
                .unwrap_or(true);
            if status_idle && queue_empty {
                drained = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(drained, "steered turn should drain to idle");

        {
            let sessions = state.sessions.lock().await;
            let session = sessions.get(&session_id).unwrap();
            let queued_messages: Vec<_> = session
                .messages
                .iter()
                .filter(|message| message.id == queued_message_id)
                .collect();
            assert_eq!(
                queued_messages.len(),
                1,
                "the steered prompt must remain one user message"
            );
            let message = queued_messages[0];
            assert_eq!(
                message.role,
                opencode_session::MessageRole::User,
                "steered message must stay a user message"
            );
            assert_eq!(
                message.get_text(),
                "queued prompt",
                "the steered prompt text must appear exactly once"
            );
            let text_parts = message
                .parts
                .iter()
                .filter(|part| matches!(part.part_type, opencode_session::PartType::Text { .. }))
                .count();
            assert_eq!(
                text_parts, 1,
                "steering must not duplicate the accept-time text part"
            );
            assert!(
                !message.metadata.contains_key("queued_pending"),
                "steered message must not keep the queued marker"
            );
            assert_eq!(
                user_message_ids(session).len(),
                2,
                "only the active and queued prompt user messages may exist"
            );
        }

        let requests = requests.lock().unwrap();
        assert!(requests.len() >= 2, "expected a steered provider request");
        let queued_occurrences: usize = requests[1]
            .iter()
            .map(|text| text.matches("queued prompt").count())
            .sum();
        assert_eq!(
            queued_occurrences, 1,
            "the steered prompt must reach the model exactly once: {:?}",
            requests[1]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pop_for_steering_defers_incompatible_prompt() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;
        let accepted = accept_prompt(
            &state,
            &session_id,
            "waiting".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

        let steer = take_queued_prompt_for_steering(
            state.clone(),
            session_id.clone(),
            "/tmp/gate001-queue-test".to_string(),
            "test".to_string(),
            "other-model".to_string(),
            None,
            None,
        )
        .await;
        assert!(steer.is_none());
        assert_eq!(
            SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .map(|queue| queue.pending.len()),
            Some(1)
        );
        let sessions = state.sessions.lock().await;
        let message = sessions
            .get(&session_id)
            .unwrap()
            .messages
            .iter()
            .find(|message| message.id == accepted.message_id)
            .unwrap();
        assert!(message.metadata.get("queued_pending").is_some());
    }

    #[tokio::test]
    async fn pop_then_abort_leaves_no_queued_marker() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;
        let first = accept_prompt(
            &state,
            &session_id,
            "first".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
        let second = accept_prompt(
            &state,
            &session_id,
            "second".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();

        let steer = take_queued_prompt_for_steering(
            state.clone(),
            session_id.clone(),
            "/tmp/gate001-queue-test".to_string(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .expect("first prompt pops");
        assert_eq!(steer.message_id, first.message_id);

        ACTIVE_PROMPTS.write().await.insert(
            session_id.clone(),
            Arc::new(opencode_session::SessionPrompt::default()),
        );
        let _ = abort_active_session_prompt(state.clone(), session_id.clone())
            .await
            .unwrap();

        let sessions = state.sessions.lock().await;
        let session = sessions.get(&session_id).unwrap();
        assert!(
            session
                .messages
                .iter()
                .find(|message| message.id == first.message_id)
                .unwrap()
                .metadata
                .get("queued_pending")
                .is_none(),
            "popped prompt must not keep a marker after abort"
        );
        assert!(
            session
                .messages
                .iter()
                .all(|message| message.id != second.message_id),
            "waiting prompt must be removed by complete stop (BUG-057)"
        );
    }

    #[tokio::test]
    async fn cancel_last_waiting_prompt_clears_queued_status_while_run_active() {
        let (state, session_id) = test_state_with_session().await;
        pin_active(&session_id).await;
        let accepted = accept_prompt(
            &state,
            &session_id,
            "waiting".to_string(),
            null_provider(),
            "test".to_string(),
            "model".to_string(),
            None,
            None,
        )
        .await
        .unwrap();
        assert!(matches!(
            SESSION_RUN_STATUS.read().await.get(&session_id),
            Some(SessionRunStatus::Queued { .. })
        ));

        let _ = cancel_queued_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(CancelQueuedPromptRequest {
                message_id: accepted.message_id,
            }),
        )
        .await
        .unwrap();

        assert!(matches!(
            SESSION_RUN_STATUS.read().await.get(&session_id),
            Some(SessionRunStatus::Busy)
        ));
    }

    #[test]
    fn reconcile_queued_markers_clears_restart_orphans() {
        let mut session = opencode_session::Session::new("proj", ".");
        let message = session.add_user_message_with_id("msg_queued", "queued before restart");
        message
            .metadata
            .insert("queued_pending".to_string(), serde_json::json!(true));

        assert!(crate::server::reconcile_queued_markers(&mut session));
        let message = &session.messages[0];
        assert!(message.metadata.get("queued_pending").is_none());
        assert_eq!(
            message
                .metadata
                .get("queue_reconciled")
                .and_then(|value| value.as_str()),
            Some("unstarted")
        );
    }

    #[test]
    fn merge_session_snapshot_preserves_queued_user_messages() {
        let mut shared = opencode_session::Session::new("proj", ".");
        let queued = shared.add_user_message_with_id("msg_queued", "queued while busy");
        queued
            .metadata
            .insert("queued_pending".to_string(), serde_json::json!(true));
        shared.add_assistant_message();

        let mut snapshot = opencode_session::Session::new("proj", ".");
        snapshot.id = shared.id.clone();
        snapshot.add_assistant_message();

        merge_session_snapshot(&mut shared, snapshot);

        assert_eq!(
            shared
                .messages
                .iter()
                .filter(|message| message.id == "msg_queued")
                .count(),
            1
        );
        assert_eq!(
            shared.messages.last().map(|message| message.id.as_str()),
            Some("msg_queued"),
            "queued prompt stays after the in-flight assistant"
        );
    }

    #[test]
    fn merge_session_snapshot_adopts_generated_title_for_default_placeholder() {
        let mut shared = opencode_session::Session::new("proj", ".");
        let mut snapshot = opencode_session::Session::new("proj", ".");
        snapshot.id = shared.id.clone();
        snapshot.set_title("Flaky login test investigation");

        merge_session_snapshot(&mut shared, snapshot);

        assert_eq!(shared.title, "Flaky login test investigation");
    }

    #[test]
    fn merge_session_snapshot_keeps_user_rename_over_generated_title() {
        let mut shared = opencode_session::Session::new("proj", ".");
        shared.set_title("My own title");
        shared.mark_title_user_owned();

        let mut snapshot = opencode_session::Session::new("proj", ".");
        snapshot.id = shared.id.clone();
        snapshot.set_title("Generated run title");

        merge_session_snapshot(&mut shared, snapshot);

        assert_eq!(shared.title, "My own title");
    }

    #[test]
    fn message_info_marks_accepted_prompts_as_queued() {
        let mut session = opencode_session::Session::new("proj", ".");
        let queued = session.add_user_message_with_id("msg_queued", "queued while busy");
        queued
            .metadata
            .insert("queued_pending".to_string(), serde_json::json!(true));
        session.add_user_message_with_id("msg_ingested", "already ingested");

        assert!(message_to_info(&session.id, &session.messages[0]).queued);
        assert!(!message_to_info(&session.id, &session.messages[1]).queued);
    }

    #[test]
    fn merge_session_snapshot_never_regresses_message_count() {
        let mut shared = opencode_session::Session::new("proj", ".");
        shared.add_user_message_with_id("msg_one", "one");
        let assistant = shared.add_assistant_message();
        assistant.add_text("partial");
        shared.add_user_message_with_id("msg_two", "two");
        let last_id = shared.messages.last().unwrap().id.clone();

        // A stale snapshot cloned before the newest messages appeared.
        let mut stale = opencode_session::Session::new("proj", ".");
        stale.id = shared.id.clone();
        stale.add_user_message_with_id("msg_one", "one");

        merge_session_snapshot(&mut shared, stale);

        assert_eq!(
            shared.messages.len(),
            3,
            "merge must not reduce message count"
        );
        assert_eq!(
            shared.messages.last().unwrap().id,
            last_id,
            "the last message must not revert to an older snapshot"
        );
    }

    #[test]
    fn merge_session_snapshot_appends_new_run_progress() {
        let mut shared = opencode_session::Session::new("proj", ".");
        shared.add_user_message_with_id("msg_one", "one");

        let mut snapshot = opencode_session::Session::new("proj", ".");
        snapshot.id = shared.id.clone();
        snapshot.add_user_message_with_id("msg_one", "one");
        snapshot.add_assistant_message().add_text("answer");

        merge_session_snapshot(&mut shared, snapshot);

        assert_eq!(shared.messages.len(), 2);
        assert_eq!(shared.messages.last().unwrap().get_text(), "answer");
    }

    #[test]
    fn merge_session_snapshot_preserves_terminal_record() {
        let mut shared = opencode_session::Session::new("proj", ".");
        shared.add_user_message_with_id("msg_one", "hi");
        let assistant = shared.add_assistant_message();
        let assistant_id = assistant.id.clone();
        assistant
            .metadata
            .insert("error".to_string(), serde_json::json!("aborted"));
        assistant
            .metadata
            .insert("finish_reason".to_string(), serde_json::json!("aborted"));

        // A stale snapshot of the same assistant message taken before finalize.
        let mut stale = opencode_session::Session::new("proj", ".");
        stale.id = shared.id.clone();
        stale.add_user_message_with_id("msg_one", "hi");
        let stale_assistant = stale.add_assistant_message();
        stale_assistant.id = assistant_id.clone();
        stale_assistant.add_text("partial");

        merge_session_snapshot(&mut shared, stale);

        let merged = shared.get_message(&assistant_id).unwrap();
        assert_eq!(
            merged.metadata.get("error").and_then(|v| v.as_str()),
            Some("aborted"),
            "finalize must survive a stale snapshot"
        );
        assert_eq!(
            merged
                .metadata
                .get("finish_reason")
                .and_then(|v| v.as_str()),
            Some("aborted"),
            "terminal finish reason must survive a stale snapshot"
        );
        assert_eq!(merged.get_text(), "partial", "streamed content is retained");
    }

    #[test]
    fn merge_session_snapshot_advances_streamed_text_without_regressing() {
        let mut shared = opencode_session::Session::new("proj", ".");
        shared.add_user_message_with_id("msg_one", "hi");
        let assistant = shared.add_assistant_message();
        let assistant_id = assistant.id.clone();
        assistant.add_text("hello world");
        let part_id = assistant.parts[0].id.clone();

        let mut snapshot = opencode_session::Session::new("proj", ".");
        snapshot.id = shared.id.clone();
        snapshot.add_user_message_with_id("msg_one", "hi");
        let stale_assistant = snapshot.add_assistant_message();
        stale_assistant.id = assistant_id.clone();
        stale_assistant.add_text("hello");
        stale_assistant.parts[0].id = part_id;

        merge_session_snapshot(&mut shared, snapshot);

        assert_eq!(
            shared.get_message(&assistant_id).unwrap().get_text(),
            "hello world",
            "merge must keep the longer streamed text"
        );
    }

    #[test]
    fn merge_session_snapshot_does_not_resurrect_deleted_message() {
        let mut shared = opencode_session::Session::new("proj", ".");
        shared.add_user_message_with_id("msg_keep", "keep");
        shared.add_user_message_with_id("msg_doomed", "delete me");
        shared.remove_message("msg_doomed");
        assert!(shared.get_message("msg_doomed").is_none());

        let mut snapshot = opencode_session::Session::new("proj", ".");
        snapshot.id = shared.id.clone();
        snapshot.add_user_message_with_id("msg_keep", "keep");
        snapshot.add_user_message_with_id("msg_doomed", "delete me");

        merge_session_snapshot(&mut shared, snapshot);

        assert!(
            shared.get_message("msg_doomed").is_none(),
            "a stale snapshot must not resurrect a deleted message"
        );
        assert!(shared.get_message("msg_keep").is_some());
        assert_eq!(shared.messages.len(), 1);
    }

    #[tokio::test]
    async fn session_prompt_reports_started_then_queued_and_serializes_turns() {
        let state = Arc::new(ServerState::new());
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        state
            .providers
            .write()
            .unwrap()
            .register_arc(Arc::new(GatedProvider::new(gate.clone())));
        let session_id = state
            .sessions
            .lock()
            .await
            .create("default", "/tmp/gate001-e2e")
            .id;

        let request = |message: &str| SessionPromptRequest {
            message: Some(message.to_string()),
            model: Some("test/model".to_string()),
            variant: None,
            agent: None,
            command: None,
            arguments: None,
            parts: None,
        };

        let first = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(request("first")),
        )
        .await
        .unwrap();
        assert_eq!(first.0["status"], "started");
        let first_message_id = first.0["message_id"].as_str().unwrap().to_string();

        // Wait until the first turn is genuinely executing.
        let mut active = false;
        for _ in 0..500 {
            if ACTIVE_PROMPTS.read().await.contains_key(&session_id) {
                active = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(active, "first prompt should begin executing");

        let second = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(request("second")),
        )
        .await
        .unwrap();
        assert_eq!(second.0["status"], "queued");
        assert_eq!(second.0["position"], 1);
        assert_eq!(second.0["depth"], 1);
        let second_message_id = second.0["message_id"].as_str().unwrap().to_string();
        assert_ne!(first_message_id, second_message_id);

        {
            let sessions = state.sessions.lock().await;
            let ids = user_message_ids(sessions.get(&session_id).unwrap());
            assert_eq!(
                ids.len(),
                2,
                "both accepted prompts materialize immediately"
            );
            assert!(ids.contains(&first_message_id));
            assert!(ids.contains(&second_message_id));
        }

        gate.add_permits(8);
        let mut drained = false;
        for _ in 0..500 {
            let status_idle = SESSION_RUN_STATUS.read().await.get(&session_id).is_none();
            let queue_empty = SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .map(|queue| queue.pending.is_empty() && !queue.active)
                .unwrap_or(true);
            if status_idle && queue_empty {
                drained = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(drained, "queue should drain to idle");

        let sessions = state.sessions.lock().await;
        let ids = user_message_ids(sessions.get(&session_id).unwrap());
        assert_eq!(ids.len(), 2, "no prompt may be duplicated or dropped");
        assert!(ids.contains(&first_message_id));
        assert!(ids.contains(&second_message_id));
    }
}

#[cfg(test)]
mod attach_tool_tests {
    use super::*;
    use futures::stream;
    use opencode_provider::{
        ChatRequest, ChatResponse, ModelInfo, ProviderError, StreamEvent, StreamResult,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// First turn emits a `read` tool call, every later turn returns final text.
    /// This exercises the same queued prompt path that `run --attach` uses.
    struct ToolThenTextProvider {
        model: ModelInfo,
        file_path: String,
        calls: AtomicUsize,
    }

    impl ToolThenTextProvider {
        fn new(file_path: String) -> Self {
            Self {
                model: ModelInfo {
                    id: "tool-model".to_string(),
                    name: "Tool Model".to_string(),
                    provider: "test".to_string(),
                    context_window: 8192,
                    max_output_tokens: 1024,
                    supports_vision: false,
                    supports_tools: true,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                file_path,
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl opencode_provider::Provider for ToolThenTextProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("chat() not used".to_string()))
        }

        async fn chat_stream(
            &self,
            request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            // Automatic title generation is an auxiliary call; it must not
            // advance the scripted tool-then-text turn sequence.
            if request.system.as_deref() == Some(opencode_core::SESSION_TITLE_PROMPT) {
                return Ok(Box::pin(stream::empty()));
            }
            let turn = self.calls.fetch_add(1, Ordering::SeqCst);
            let events = if turn == 0 {
                vec![
                    Ok(StreamEvent::ToolCallStart {
                        id: "call_read".to_string(),
                        name: "read".to_string(),
                    }),
                    Ok(StreamEvent::ToolCallEnd {
                        id: "call_read".to_string(),
                        name: "read".to_string(),
                        input: serde_json::json!({ "file_path": self.file_path }),
                    }),
                    Ok(StreamEvent::Finish),
                ]
            } else {
                vec![
                    Ok(StreamEvent::TextDelta(
                        "The file contains: hello attach.".to_string(),
                    )),
                    Ok(StreamEvent::Finish),
                ]
            };
            Ok(Box::pin(stream::iter(events)))
        }
    }

    #[tokio::test]
    async fn prompt_path_executes_tool_and_returns_final_text() {
        let dir = std::env::temp_dir().join(format!("bug068-attach-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp workspace");
        let file = dir.join("note.txt");
        std::fs::write(&file, "hello attach").expect("fixture file");

        let state = Arc::new(ServerState::new());
        state
            .providers
            .write()
            .unwrap()
            .register_arc(Arc::new(ToolThenTextProvider::new(
                file.to_string_lossy().into_owned(),
            )));
        let directory = dir.to_string_lossy().into_owned();
        let session_id = state.sessions.lock().await.create("default", &directory).id;

        let accepted = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(SessionPromptRequest {
                message: Some("Read note.txt and report its contents".to_string()),
                model: Some("test/tool-model".to_string()),
                variant: None,
                agent: Some("build".to_string()),
                command: None,
                arguments: None,
                parts: None,
            }),
        )
        .await
        .expect("prompt accepted");
        assert_eq!(accepted.0["status"], "started");

        let mut finished = false;
        for _ in 0..2000 {
            if SESSION_RUN_STATUS.read().await.get(&session_id).is_none() {
                finished = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(finished, "prompt run should reach idle");

        let sessions = state.sessions.lock().await;
        let session = sessions.get(&session_id).expect("session exists");
        let mut saw_tool_call = false;
        let mut saw_tool_result = false;
        let mut final_text = String::new();
        for message in &session.messages {
            if message.role != opencode_session::MessageRole::Assistant {
                continue;
            }
            for part in &message.parts {
                match &part.part_type {
                    opencode_session::PartType::ToolCall { name, .. } if name == "read" => {
                        saw_tool_call = true;
                    }
                    opencode_session::PartType::ToolResult {
                        content, is_error, ..
                    } if !*is_error => {
                        saw_tool_result = content.contains("hello attach");
                    }
                    opencode_session::PartType::Text { text, .. } => {
                        final_text.push_str(text);
                    }
                    _ => {}
                }
            }
        }

        assert!(saw_tool_call, "the agentic loop must execute the read tool");
        assert!(
            saw_tool_result,
            "the tool result must contain the file contents"
        );
        assert!(
            final_text.contains("hello attach"),
            "the final assistant report must be returned"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

async fn send_message(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> Result<Json<MessageInfo>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    session.add_user_message(&req.content);
    if let Some(variant) = req.variant.as_deref() {
        session
            .metadata
            .insert("model_variant".to_string(), serde_json::json!(variant));
    }
    let assistant_msg = session.add_assistant_message();
    let info = message_to_info(&session_id, assistant_msg);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(info))
}

async fn list_messages(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
) -> Result<Json<Vec<MessageInfo>>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let sessions = state.sessions.lock().await;
    let session = sessions
        .get(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    Ok(Json(
        session
            .messages
            .iter()
            .map(|m| message_to_info(&session_id, m))
            .collect(),
    ))
}

/// Bounded transcript page for TUI paging/timeline jumps (FEAT-101).
///
/// Query: `limit` (default 80, clamped 1..=500), optional `before`/`after`
/// message cursor, or `around=<message_id>` for a timeline jump. Unhydrated
/// sessions read the page directly from SQLite without loading full history.
async fn list_message_page(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
    Query(query): Query<MessagePageQuery>,
) -> Result<Json<MessagePageInfo>> {
    let limit = query.limit.unwrap_or(80).clamp(1, 500);
    {
        let sessions = state.sessions.lock().await;
        if sessions.get(&session_id).is_none() {
            return Err(ApiError::SessionNotFound(session_id.clone()));
        }
    }
    if query.before.is_some() && query.after.is_some() {
        return Err(ApiError::BadRequest(
            "before and after cursors are mutually exclusive".to_string(),
        ));
    }
    let unhydrated = state.unhydrated_sessions.lock().await.contains(&session_id);

    let (messages, before, after, has_older, has_newer, total_count) =
        if !unhydrated || state.message_repo.is_none() {
            let sessions = state.sessions.lock().await;
            let session = sessions
                .get(&session_id)
                .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
            page_messages_in_memory(
                &session.messages,
                limit,
                query.before.as_deref(),
                query.after.as_deref(),
                query.around.as_deref(),
            )?
        } else {
            let repo = state.message_repo.as_ref().expect("checked above");
            let page = if let Some(around) = query.around.as_deref() {
                repo.list_page_around_message(&session_id, around, limit)
                    .await
                    .map_err(|err| ApiError::InternalError(err.to_string()))?
                    .ok_or_else(|| ApiError::NotFound(format!("Message not found: {around}")))?
            } else {
                repo.list_page_for_session(
                    &session_id,
                    limit,
                    query.before.as_deref(),
                    query.after.as_deref(),
                )
                .await
                .map_err(|err| ApiError::InternalError(err.to_string()))?
            };
            (
                page.messages,
                page.before,
                page.after,
                page.has_older,
                page.has_newer,
                page.total_count,
            )
        };
    Ok(Json(MessagePageInfo {
        messages: messages
            .iter()
            .map(|m| {
                let converted: opencode_session::SessionMessage =
                    serde_json::from_value(serde_json::to_value(m).unwrap_or_default())
                        .unwrap_or_else(|_| {
                            opencode_session::SessionMessage::assistant(&session_id)
                        });
                message_to_info(&session_id, &converted)
            })
            .collect(),
        before,
        after,
        has_older,
        has_newer,
        total_count,
    }))
}

fn page_messages_in_memory(
    messages: &[opencode_session::SessionMessage],
    limit: usize,
    before: Option<&str>,
    after: Option<&str>,
    around: Option<&str>,
) -> std::result::Result<
    (
        Vec<opencode_types::SessionMessage>,
        Option<String>,
        Option<String>,
        bool,
        bool,
        u64,
    ),
    ApiError,
> {
    let converted: Vec<opencode_types::SessionMessage> = messages
        .iter()
        .filter_map(|m| serde_json::from_value(serde_json::to_value(m).ok()?).ok())
        .collect();
    let total = converted.len() as u64;
    let cursor_key = |m: &opencode_types::SessionMessage| -> String {
        format!("{}:{}", m.created_at.timestamp_millis(), m.id)
    };
    let matches_cursor = |m: &opencode_types::SessionMessage, raw: &str| -> bool {
        raw.split_once(':').is_some_and(|(ts, id)| {
            ts.parse::<i64>()
                .ok()
                .is_some_and(|ts| ts == m.created_at.timestamp_millis() && id == m.id)
        })
    };
    let page: Vec<opencode_types::SessionMessage>;
    let has_older;
    let has_newer;
    if let Some(around_id) = around {
        let Some(idx) = converted.iter().position(|m| m.id == around_id) else {
            return Err(ApiError::NotFound(format!(
                "Message not found: {around_id}"
            )));
        };
        let target_before = limit / 2;
        let start = idx.saturating_sub(target_before);
        let end = (start + limit).min(converted.len());
        let start = end.saturating_sub(limit);
        has_older = start > 0;
        has_newer = end < converted.len();
        page = converted[start..end].to_vec();
    } else if let Some(raw) = before {
        let Some(idx) = converted.iter().position(|m| matches_cursor(m, raw)) else {
            return Err(ApiError::BadRequest(format!(
                "invalid message cursor: {raw}"
            )));
        };
        let end = idx;
        let start = end.saturating_sub(limit);
        has_older = start > 0;
        has_newer = end > 0;
        page = converted[start..end].to_vec();
    } else if let Some(raw) = after {
        let Some(idx) = converted.iter().position(|m| matches_cursor(m, raw)) else {
            return Err(ApiError::BadRequest(format!(
                "invalid message cursor: {raw}"
            )));
        };
        let start = idx.saturating_add(1);
        let end = (start + limit).min(converted.len());
        has_older = end > 0;
        has_newer = end < converted.len();
        page = converted[start..end].to_vec();
    } else {
        let start = converted.len().saturating_sub(limit);
        has_older = start > 0;
        has_newer = false;
        page = converted[start..].to_vec();
    }
    if page.is_empty() {
        return Ok((page, None, None, false, false, total));
    }
    let before = page.first().map(cursor_key);
    let after = page.last().map(cursor_key);
    Ok((page, before, after, has_older, has_newer, total))
}

async fn list_timeline(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
) -> Result<Json<Vec<TimelineEntryInfo>>> {
    {
        let sessions = state.sessions.lock().await;
        if sessions.get(&session_id).is_none() {
            return Err(ApiError::SessionNotFound(session_id.clone()));
        }
    }
    let unhydrated = state.unhydrated_sessions.lock().await.contains(&session_id);
    if !unhydrated || state.message_repo.is_none() {
        let sessions = state.sessions.lock().await;
        let session = sessions
            .get(&session_id)
            .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
        return Ok(Json(
            session
                .messages
                .iter()
                .filter(|m| m.role == opencode_session::MessageRole::User)
                .map(|m| {
                    let raw: String = m.get_text().chars().take(160).collect();
                    TimelineEntryInfo {
                        id: m.id.clone(),
                        created_at: m.created_at.timestamp_millis(),
                        preview: raw.replace('\n', " "),
                    }
                })
                .collect(),
        ));
    }
    let repo = state.message_repo.as_ref().expect("checked above");
    let entries = repo
        .list_user_prompt_index(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    Ok(Json(
        entries
            .into_iter()
            .map(|entry| TimelineEntryInfo {
                id: entry.id,
                created_at: entry.created_at,
                preview: entry.preview,
            })
            .collect(),
    ))
}

async fn delete_message(
    State(state): State<Arc<ServerState>>,
    Path((session_id, msg_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    session.remove_message(&msg_id);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

#[derive(Debug, Deserialize)]
pub struct AddPartRequest {
    #[serde(rename = "type")]
    pub part_type: String,
    pub text: Option<String>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub tool_input: Option<serde_json::Value>,
    pub content: Option<String>,
    pub is_error: Option<bool>,
}

fn build_message_part(req: AddPartRequest, msg_id: &str) -> Result<opencode_session::MessagePart> {
    let part_type = match req.part_type.as_str() {
        "text" => opencode_session::PartType::Text {
            text: req.text.ok_or_else(|| {
                ApiError::BadRequest("Field `text` is required for text parts".to_string())
            })?,
            synthetic: None,
            ignored: None,
        },
        "reasoning" => opencode_session::PartType::Reasoning {
            text: req.text.ok_or_else(|| {
                ApiError::BadRequest("Field `text` is required for reasoning parts".to_string())
            })?,
        },
        "tool_call" => opencode_session::PartType::ToolCall {
            id: req.tool_call_id.ok_or_else(|| {
                ApiError::BadRequest(
                    "Field `tool_call_id` is required for tool_call parts".to_string(),
                )
            })?,
            name: req.tool_name.ok_or_else(|| {
                ApiError::BadRequest(
                    "Field `tool_name` is required for tool_call parts".to_string(),
                )
            })?,
            input: req.tool_input.unwrap_or_else(|| serde_json::json!({})),
        },
        "tool_result" => opencode_session::PartType::ToolResult {
            tool_call_id: req.tool_call_id.ok_or_else(|| {
                ApiError::BadRequest(
                    "Field `tool_call_id` is required for tool_result parts".to_string(),
                )
            })?,
            content: req.content.ok_or_else(|| {
                ApiError::BadRequest(
                    "Field `content` is required for tool_result parts".to_string(),
                )
            })?,
            is_error: req.is_error.unwrap_or(false),
        },
        unsupported => {
            return Err(ApiError::BadRequest(format!(
                "Unsupported part type: {}",
                unsupported
            )));
        }
    };

    Ok(opencode_session::MessagePart {
        id: format!("prt_{}", uuid::Uuid::new_v4().simple()),
        part_type,
        created_at: chrono::Utc::now(),
        message_id: Some(msg_id.to_string()),
    })
}

async fn add_message_part(
    State(state): State<Arc<ServerState>>,
    Path((session_id, msg_id)): Path<(String, String)>,
    Json(req): Json<AddPartRequest>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    let message = session
        .get_message_mut(&msg_id)
        .ok_or_else(|| ApiError::NotFound(format!("Message not found: {}", msg_id)))?;

    let part = build_message_part(req, &msg_id)?;
    let part_id = part.id.clone();
    message.parts.push(part);
    session.touch();
    drop(sessions);
    persist_sessions_if_enabled(&state).await;

    Ok(Json(serde_json::json!({
        "added": true,
        "session_id": session_id,
        "message_id": msg_id,
        "part_id": part_id,
    })))
}

async fn delete_part(
    State(state): State<Arc<ServerState>>,
    Path((session_id, msg_id, part_id)): Path<(String, String, String)>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    let message = session
        .get_message_mut(&msg_id)
        .ok_or_else(|| ApiError::NotFound(format!("Message not found: {}", msg_id)))?;

    let before = message.parts.len();
    message.parts.retain(|part| part.id != part_id);
    if message.parts.len() == before {
        return Err(ApiError::NotFound(format!("Part not found: {}", part_id)));
    }
    session.touch();
    drop(sessions);
    persist_sessions_if_enabled(&state).await;

    Ok(Json(serde_json::json!({
        "deleted": true,
        "session_id": session_id,
        "message_id": msg_id,
        "part_id": part_id,
    })))
}

#[derive(Debug, Serialize, Clone)]
pub struct StreamEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Default)]
struct PendingToolCall {
    name: Option<String>,
    input: String,
}

async fn send_sse_event(
    tx: &mpsc::Sender<std::result::Result<Event, Infallible>>,
    name: &str,
    payload: StreamEvent,
) {
    if let Ok(event) = Event::default().event(name).json_data(payload) {
        let _ = tx.send(Ok(event)).await;
    }
}

async fn stream_message(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> std::result::Result<Sse<impl Stream<Item = std::result::Result<Event, Infallible>>>, ApiError>
{
    let config = CONFIG_STATE.read().await;
    let (provider, provider_id, model_id) =
        resolve_provider_and_model(&state, req.model.as_deref(), config.model.as_deref(), None)
            .await?;
    drop(config);

    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let (history, msg_id, selected_variant, title_source, session_directory) = {
        let mut sessions = state.sessions.lock().await;
        let session = sessions
            .get_mut(&session_id)
            .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;

        session.add_user_message(&req.content);
        let title_source = opencode_session::session_title_source(session);
        let session_directory = session.directory.clone();
        let history = session.messages.clone();
        let selected_variant = req.variant.clone().or_else(|| {
            session
                .metadata
                .get("model_variant")
                .and_then(|value| value.as_str())
                .map(|value| value.to_string())
        });
        if let Some(variant) = req.variant.as_deref() {
            session
                .metadata
                .insert("model_variant".to_string(), serde_json::json!(variant));
        }
        session.metadata.insert(
            "model_provider".to_string(),
            serde_json::json!(provider_id.clone()),
        );
        session
            .metadata
            .insert("model_id".to_string(), serde_json::json!(model_id.clone()));

        let assistant_msg = session.add_assistant_message();
        (
            history,
            assistant_msg.id.clone(),
            selected_variant,
            title_source,
            session_directory,
        )
    };

    // Generate the title off the streaming path. Use the small/utility model
    // when one is available, otherwise the session's own model.
    if let Some(title_text) = title_source {
        let stream_config = load_config(FsPath::new(&session_directory)).ok();
        let (title_provider, title_model_id) = resolve_title_model(
            &state,
            &provider_id,
            &session_directory,
            stream_config
                .as_ref()
                .and_then(|config| config.small_model.as_deref()),
        )
        .unwrap_or_else(|| (provider.clone(), model_id.clone()));
        spawn_title_upgrade(
            state.clone(),
            session_id.clone(),
            title_provider,
            title_model_id,
            title_text,
        );
    }

    let provider_messages = session_messages_to_provider_messages(&history);
    let variant = selected_variant.clone();
    let temperature = temperature_for_model(&model_id).or(Some(0.7));
    let top_p = top_p_for_model(&model_id);
    let max_tokens = max_tokens_for_variant(4096, variant.as_deref());
    let mut provider_options = std::collections::HashMap::new();
    opencode_provider::inject_session_headers(&mut provider_options, &provider_id, &session_id);
    let request = opencode_provider::ChatRequest {
        model: model_id.clone(),
        messages: provider_messages,
        max_tokens: Some(max_tokens),
        temperature,
        top_p,
        system: None,
        tools: None,
        stream: Some(true),
        variant,
        provider_options: if provider_options.is_empty() {
            None
        } else {
            Some(provider_options)
        },
    };

    let (tx, rx) = mpsc::channel::<std::result::Result<Event, Infallible>>(128);
    let stream_state = state.clone();
    let stream_session_id = session_id.clone();
    let stream_msg_id = msg_id.clone();

    tokio::spawn(async move {
        send_sse_event(
            &tx,
            "message_start",
            StreamEvent {
                event_type: "message_start".to_string(),
                content: None,
                message_id: Some(stream_msg_id.clone()),
                done: None,
                tool_call_id: None,
                tool_name: None,
                input: None,
                prompt_tokens: None,
                completion_tokens: None,
                error: None,
            },
        )
        .await;

        let mut final_text = String::new();
        let mut pending_tool_calls: HashMap<String, PendingToolCall> = HashMap::new();
        let mut stream_failed: Option<String> = None;

        match provider.chat_stream(request).await {
            Ok(mut provider_stream) => {
                while let Some(item) = provider_stream.next().await {
                    match item {
                        Ok(opencode_provider::StreamEvent::TextDelta(delta)) => {
                            if delta.is_empty() {
                                continue;
                            }
                            final_text.push_str(&delta);
                            send_sse_event(
                                &tx,
                                "message_delta",
                                StreamEvent {
                                    event_type: "message_delta".to_string(),
                                    content: Some(delta),
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: None,
                                    tool_name: None,
                                    input: None,
                                    prompt_tokens: None,
                                    completion_tokens: None,
                                    error: None,
                                },
                            )
                            .await;
                        }
                        Ok(opencode_provider::StreamEvent::ToolCallStart { id, name }) => {
                            pending_tool_calls.entry(id.clone()).or_default().name =
                                Some(name.clone());
                            send_sse_event(
                                &tx,
                                "tool_call_start",
                                StreamEvent {
                                    event_type: "tool_call_start".to_string(),
                                    content: None,
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: Some(id),
                                    tool_name: Some(name),
                                    input: None,
                                    prompt_tokens: None,
                                    completion_tokens: None,
                                    error: None,
                                },
                            )
                            .await;
                        }
                        Ok(opencode_provider::StreamEvent::ToolCallDelta { id, input }) => {
                            pending_tool_calls
                                .entry(id.clone())
                                .or_default()
                                .input
                                .push_str(&input);
                            send_sse_event(
                                &tx,
                                "tool_call_delta",
                                StreamEvent {
                                    event_type: "tool_call_delta".to_string(),
                                    content: None,
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: Some(id),
                                    tool_name: None,
                                    input: Some(input),
                                    prompt_tokens: None,
                                    completion_tokens: None,
                                    error: None,
                                },
                            )
                            .await;
                        }
                        Ok(opencode_provider::StreamEvent::ToolCallEnd { id, name, input }) => {
                            let call = pending_tool_calls.entry(id.clone()).or_default();
                            call.name = Some(name.clone());
                            call.input = input.to_string();
                            send_sse_event(
                                &tx,
                                "tool_call_end",
                                StreamEvent {
                                    event_type: "tool_call_end".to_string(),
                                    content: None,
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: Some(id),
                                    tool_name: Some(name),
                                    input: Some(input.to_string()),
                                    prompt_tokens: None,
                                    completion_tokens: None,
                                    error: None,
                                },
                            )
                            .await;
                        }
                        Ok(opencode_provider::StreamEvent::Usage {
                            prompt_tokens,
                            completion_tokens,
                            ..
                        }) => {
                            send_sse_event(
                                &tx,
                                "usage",
                                StreamEvent {
                                    event_type: "usage".to_string(),
                                    content: None,
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: None,
                                    tool_name: None,
                                    input: None,
                                    prompt_tokens: Some(prompt_tokens),
                                    completion_tokens: Some(completion_tokens),
                                    error: None,
                                },
                            )
                            .await;
                        }
                        Ok(opencode_provider::StreamEvent::Done) => break,
                        Ok(opencode_provider::StreamEvent::Error(err)) => {
                            stream_failed = Some(err.clone());
                            send_sse_event(
                                &tx,
                                "error",
                                StreamEvent {
                                    event_type: "error".to_string(),
                                    content: None,
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: None,
                                    tool_name: None,
                                    input: None,
                                    prompt_tokens: None,
                                    completion_tokens: None,
                                    error: Some(err),
                                },
                            )
                            .await;
                            break;
                        }
                        Err(err) => {
                            let error_message = err.to_string();
                            stream_failed = Some(error_message.clone());
                            send_sse_event(
                                &tx,
                                "error",
                                StreamEvent {
                                    event_type: "error".to_string(),
                                    content: None,
                                    message_id: Some(stream_msg_id.clone()),
                                    done: None,
                                    tool_call_id: None,
                                    tool_name: None,
                                    input: None,
                                    prompt_tokens: None,
                                    completion_tokens: None,
                                    error: Some(error_message),
                                },
                            )
                            .await;
                            break;
                        }
                        Ok(_) => {}
                    }
                }
            }
            Err(err) => {
                let error_message = err.to_string();
                stream_failed = Some(error_message.clone());
                send_sse_event(
                    &tx,
                    "error",
                    StreamEvent {
                        event_type: "error".to_string(),
                        content: None,
                        message_id: Some(stream_msg_id.clone()),
                        done: None,
                        tool_call_id: None,
                        tool_name: None,
                        input: None,
                        prompt_tokens: None,
                        completion_tokens: None,
                        error: Some(error_message),
                    },
                )
                .await;
            }
        }

        {
            let mut sessions = stream_state.sessions.lock().await;
            if let Some(session) = sessions.get_mut(&stream_session_id) {
                if let Some(message) = session.get_message_mut(&stream_msg_id) {
                    if !final_text.is_empty() {
                        message.add_text(final_text);
                    }
                    for (id, pending) in pending_tool_calls {
                        let name = pending.name.unwrap_or_else(|| "unknown_tool".to_string());
                        let parsed_input =
                            serde_json::from_str::<serde_json::Value>(&pending.input)
                                .unwrap_or_else(|_| serde_json::json!({ "raw": pending.input }));
                        let call_id = if id.is_empty() {
                            format!("call_{}", uuid::Uuid::new_v4().simple())
                        } else {
                            id
                        };
                        message.add_tool_call(call_id, name, parsed_input);
                    }
                    if let Some(error) = stream_failed {
                        if message.parts.is_empty() {
                            message.add_text(format!("Stream error: {}", error));
                        }
                    }
                }
                session.touch();
            }
        }
        persist_sessions_if_enabled(&stream_state).await;

        send_sse_event(
            &tx,
            "message_end",
            StreamEvent {
                event_type: "message_end".to_string(),
                content: None,
                message_id: Some(stream_msg_id),
                done: Some(true),
                tool_call_id: None,
                tool_name: None,
                input: None,
                prompt_tokens: None,
                completion_tokens: None,
                error: None,
            },
        )
        .await;
    });

    Ok(Sse::new(ReceiverStream::new(rx)))
}

#[derive(Debug, Deserialize)]
pub struct SessionPromptRequest {
    pub message: Option<String>,
    pub model: Option<String>,
    pub variant: Option<String>,
    pub agent: Option<String>,
    pub command: Option<String>,
    pub arguments: Option<String>,
    /// Explicit prompt parts (file attachments from the CLI, or text parts).
    /// File parts carry a `file://` URL on a shared filesystem or an inline
    /// `data:` URL for a remote target; see `opencode_session::PartInput`.
    #[serde(default)]
    pub parts: Option<Vec<opencode_session::PartInput>>,
}

#[derive(Debug)]
struct AcceptedPrompt {
    message_id: String,
    position: usize,
    depth: usize,
    started: bool,
}

async fn session_prompt(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<SessionPromptRequest>,
) -> Result<Json<serde_json::Value>> {
    let parts = req.parts.clone().unwrap_or_default();
    let prompt_text = if let Some(message) = req.message.as_deref() {
        message.to_string()
    } else if let Some(command) = req.command.as_deref() {
        req.arguments
            .as_deref()
            .map(|args| format!("/{command} {args}"))
            .unwrap_or_else(|| format!("/{command}"))
    } else {
        let joined = parts
            .iter()
            .filter_map(|part| match part {
                opencode_session::PartInput::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        if joined.trim().is_empty() {
            return Err(ApiError::BadRequest(
                "Either `message`, `command`, or a text part must be provided".to_string(),
            ));
        }
        joined
    };

    state
        .ensure_session_loaded(&id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let recorded_model = {
        let sessions = state.sessions.lock().await;
        let Some(session) = sessions.get(&id) else {
            return Err(ApiError::SessionNotFound(id));
        };
        session_recorded_model(session)
    };

    let config = CONFIG_STATE.read().await;
    // A resumed session must continue on the model it last ran on. Clients that
    // pass an explicit model (the TUI, `run --model`) still win; when a client
    // omits it (for example `run --continue`), fall back to the session's own
    // recorded model before the workspace/config default.
    let requested_model = req.model.as_deref().or(recorded_model.as_deref());
    let (provider, provider_id, model_id) =
        resolve_provider_and_model(&state, requested_model, config.model.as_deref(), None).await?;
    drop(config);

    let accepted = accept_prompt_with_parts(
        &state,
        &id,
        prompt_text,
        provider,
        provider_id.clone(),
        model_id.clone(),
        req.variant.clone(),
        req.agent.clone(),
        parts,
    )
    .await?;

    Ok(Json(acceptance_response(
        &accepted,
        &provider_id,
        &model_id,
        req.variant.as_deref(),
    )))
}

fn acceptance_response(
    accepted: &AcceptedPrompt,
    provider_id: &str,
    model_id: &str,
    variant: Option<&str>,
) -> serde_json::Value {
    let mut value = serde_json::json!({
        "status": if accepted.started { "started" } else { "queued" },
        "message_id": accepted.message_id,
        "model": format!("{}/{}", provider_id, model_id),
        "variant": variant,
    });
    if !accepted.started {
        value["position"] = serde_json::json!(accepted.position);
        value["depth"] = serde_json::json!(accepted.depth);
    }
    value
}

/// Accept one prompt: materialize its user message into shared session state
/// under a stable ID, then append it to the per-session FIFO queue. The first
/// accepted prompt for an idle session starts the drain loop immediately.
#[allow(clippy::too_many_arguments)]
async fn accept_prompt(
    state: &Arc<ServerState>,
    session_id: &str,
    prompt_text: String,
    provider: Arc<dyn opencode_provider::Provider>,
    provider_id: String,
    model_id: String,
    variant: Option<String>,
    agent: Option<String>,
) -> Result<AcceptedPrompt> {
    accept_prompt_with_parts(
        state,
        session_id,
        prompt_text,
        provider,
        provider_id,
        model_id,
        variant,
        agent,
        Vec::new(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn accept_prompt_with_parts(
    state: &Arc<ServerState>,
    session_id: &str,
    prompt_text: String,
    provider: Arc<dyn opencode_provider::Provider>,
    provider_id: String,
    model_id: String,
    variant: Option<String>,
    agent: Option<String>,
    parts: Vec<opencode_session::PartInput>,
) -> Result<AcceptedPrompt> {
    state
        .ensure_session_loaded(session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let message_id = format!("msg_{}", Uuid::new_v4());
    let (position, depth, started) = {
        let mut queues = SESSION_QUEUES.lock().await;
        let queue = queues.entry(session_id.to_string()).or_default();
        if queue.pending.len() >= SESSION_QUEUE_LIMIT {
            return Err(ApiError::BadRequest(format!(
                "Session prompt queue is full (limit {})",
                SESSION_QUEUE_LIMIT
            )));
        }

        queue.next_seq += 1;
        let seq = queue.next_seq;

        {
            let mut sessions = state.sessions.lock().await;
            let Some(session) = sessions.get_mut(session_id) else {
                return Err(ApiError::SessionNotFound(session_id.to_string()));
            };
            let message = session.add_user_message_with_id(message_id.clone(), prompt_text.clone());
            message
                .metadata
                .insert("queued_pending".to_string(), serde_json::json!(true));
            message
                .metadata
                .insert("admitted_seq".to_string(), serde_json::json!(seq));
        }

        queue.pending.push_back(PendingPrompt {
            message_id: message_id.clone(),
            prompt_text,
            parts,
            provider,
            provider_id,
            model_id,
            variant,
            agent,
        });
        let depth = queue.pending.len();
        let started = !queue.active;
        if started {
            queue.active = true;
        }
        (depth, depth, started)
    };

    debug_assert_queue_invariant(state, session_id).await;

    let status = if started {
        SessionRunStatus::Busy
    } else {
        SessionRunStatus::Queued { position, depth }
    };
    set_session_run_status(state, session_id, status).await;
    state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": session_id,
            "source": "prompt.queued",
        })
        .to_string(),
    );
    persist_sessions_if_enabled(state).await;

    if started {
        let drain_state = state.clone();
        let drain_session = session_id.to_string();
        tokio::spawn(async move {
            drain_session_queue(drain_state, drain_session).await;
        });
    }

    Ok(AcceptedPrompt {
        message_id,
        position,
        depth,
        started,
    })
}

/// Serial per-session drain loop: runs exactly one turn at a time in FIFO order
/// until the queue is empty, then marks the session idle.
///
/// A whole run has **no wall-clock budget by default**, matching opencode
/// vanilla: a run continues until the model stops, the provider fails, or the
/// user aborts it. `OPENCODE_RUN_TIMEOUT_MS` opts into a hard backstop for
/// unattended/autonomous runs; `0` (the default) leaves the run unbounded.
const DEFAULT_RUN_TIMEOUT_MS: u64 = 0;

fn run_timeout_budget() -> Option<Duration> {
    let ms = std::env::var("OPENCODE_RUN_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_RUN_TIMEOUT_MS);
    (ms > 0).then(|| Duration::from_millis(ms))
}

enum RunOutcome {
    Completed,
    Aborted,
    TimedOut,
    Panicked,
}

/// Force a run that ended without a terminal state (abort, panic, or timeout)
/// into a durable, provider-valid terminal state, clear its active-run
/// bookkeeping, and persist. This is what guarantees `drain_session_queue`
/// cannot leave a session stuck `busy` forever (BUG-043).
async fn finalize_run_without_terminal(
    state: &Arc<ServerState>,
    session_id: &str,
    finish_reason: &str,
    error: &str,
) {
    {
        let mut active = ACTIVE_PROMPTS.write().await;
        active.remove(session_id);
    }

    let touched = {
        let mut sessions = state.sessions.lock().await;
        match sessions.get_mut(session_id) {
            Some(session) => {
                opencode_session::SessionPrompt::finalize_incomplete_turn(
                    session,
                    finish_reason,
                    error,
                );
                session.touch();
                Some(())
            }
            None => None,
        }
    };

    if touched.is_some() {
        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": session_id,
                "source": "prompt.finalized",
            })
            .to_string(),
        );
    }
    persist_sessions_if_enabled(state).await;
}

/// Cheap content fingerprint used to detect in-flight assistant output changes
/// (streamed text/reasoning and tool calls) between snapshots, so persistence
/// can flush the current chunk without rewriting the whole session on every
/// stream delta.
fn session_content_fingerprint(session: &opencode_session::Session) -> (usize, usize, usize) {
    use opencode_session::PartType;
    let mut parts = 0usize;
    let mut bytes = 0usize;
    for message in &session.messages {
        parts += message.parts.len();
        for part in &message.parts {
            bytes += match &part.part_type {
                PartType::Text { text, .. } => text.len(),
                PartType::Reasoning { text } => text.len(),
                _ => 1,
            };
        }
    }
    (session.messages.len(), parts, bytes)
}

/// Minimum interval between time-throttled persistence flushes of in-flight
/// assistant output. New messages always persist immediately.
const STREAM_PERSIST_INTERVAL: Duration = Duration::from_millis(1000);

async fn drain_session_queue(state: Arc<ServerState>, session_id: String) {
    loop {
        let (mut next, mut run_cancel, stray) = {
            let mut queues = SESSION_QUEUES.lock().await;
            let Some(queue) = queues.get_mut(&session_id) else {
                return;
            };
            if queue.stopping {
                // BUG-057: abort asked for a complete stop. Discard anything
                // that arrived during the abort grace and end the drain instead
                // of starting another turn.
                let stray: Vec<String> = queue
                    .pending
                    .drain(..)
                    .map(|pending| pending.message_id)
                    .collect();
                queue.active = false;
                queue.stopping = false;
                queue.run_cancel = None;
                (None, None, stray)
            } else {
                match queue.pending.pop_front() {
                    Some(pending) => {
                        // Register the run token in the same lock as the pop so
                        // abort either sees the token or prevents the pop.
                        let token = opencode_tool::CancellationToken::new();
                        queue.run_cancel = Some(token.clone());
                        clear_queued_pending_marker_locked(
                            &state,
                            &session_id,
                            &pending.message_id,
                        )
                        .await;
                        (Some(pending), Some(token), Vec::new())
                    }
                    None => {
                        queue.active = false;
                        queue.run_cancel = None;
                        (None, None, Vec::new())
                    }
                }
            }
        };

        if !stray.is_empty() {
            {
                let mut sessions = state.sessions.lock().await;
                if let Some(session) = sessions.get_mut(&session_id) {
                    for message_id in &stray {
                        session.remove_message(message_id);
                    }
                    session.touch();
                }
            }
            state.broadcast(
                &serde_json::json!({
                    "type": "session.updated",
                    "sessionID": session_id,
                    "source": "prompt.abort_cleared_queue",
                })
                .to_string(),
            );
        }

        let Some(pending) = next.take() else {
            if !stray.is_empty() {
                let persist_state = state.clone();
                tokio::spawn(async move {
                    persist_sessions_if_enabled(&persist_state).await;
                });
            }
            set_session_run_status(&state, &session_id, SessionRunStatus::Idle).await;
            return;
        };
        let run_cancel = run_cancel.take().expect("popped prompt has run token");

        // Ownership left the waiting queue at the pop: the marker is cleared
        // above, so `queued_pending` now means exactly "waiting in queue".
        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": session_id,
                "source": "prompt.consumed",
            })
            .to_string(),
        );
        debug_assert_queue_invariant(&state, &session_id).await;

        // A run-scoped cancel token that abort can trigger. Selecting the run
        // future against it lets abort drop a run parked on an await that does
        // not observe the prompt token, instead of leaving it wedged (BUG-043).

        use futures::FutureExt as _;
        let run = std::panic::AssertUnwindSafe(run_prompt_turn(
            state.clone(),
            session_id.clone(),
            pending,
            run_cancel.clone(),
        ))
        .catch_unwind();
        let mut run = Box::pin(run);

        let outcome = match run_timeout_budget() {
            Some(budget) => tokio::select! {
                _ = run_cancel.cancelled() => RunOutcome::Aborted,
                _ = tokio::time::sleep(budget) => RunOutcome::TimedOut,
                result = &mut run => match result {
                    Ok(()) => RunOutcome::Completed,
                    Err(_) => RunOutcome::Panicked,
                },
            },
            None => tokio::select! {
                _ = run_cancel.cancelled() => RunOutcome::Aborted,
                result = &mut run => match result {
                    Ok(()) => RunOutcome::Completed,
                    Err(_) => RunOutcome::Panicked,
                },
            },
        };
        // Dropping the run future cancels it at its current await point.
        drop(run);

        {
            let mut queues = SESSION_QUEUES.lock().await;
            if let Some(queue) = queues.get_mut(&session_id) {
                queue.run_cancel = None;
            }
        }

        match outcome {
            RunOutcome::Completed => {}
            RunOutcome::Aborted => {
                finalize_run_without_terminal(&state, &session_id, "aborted", "aborted").await;
            }
            RunOutcome::TimedOut => {
                tracing::error!(session = %session_id, "prompt run exceeded the run budget");
                finalize_run_without_terminal(
                    &state,
                    &session_id,
                    "error",
                    "run exceeded its time budget",
                )
                .await;
            }
            RunOutcome::Panicked => {
                tracing::error!(session = %session_id, "prompt run panicked");
                finalize_run_without_terminal(
                    &state,
                    &session_id,
                    "error",
                    "internal error (run panicked)",
                )
                .await;
            }
        }
    }
}

/// Whether a message is a queued-but-not-yet-consumed user prompt.
fn is_queued_pending(message: &opencode_session::SessionMessage) -> bool {
    message
        .metadata
        .get("queued_pending")
        .and_then(|value| value.as_bool())
        == Some(true)
}

/// Clear a queued marker in the shared session once ownership leaves the
/// waiting queue. Must be called while `SESSION_QUEUES` is held so the marker
/// never appears without a queue entry to another queue transition.
async fn clear_queued_pending_marker_locked(
    state: &Arc<ServerState>,
    session_id: &str,
    message_id: &str,
) {
    let mut sessions = state.sessions.lock().await;
    if let Some(session) = sessions.get_mut(session_id) {
        if let Some(message) = session.get_message_mut(message_id) {
            if message.metadata.remove("queued_pending").is_some() {
                session.touch();
            }
        }
    }
}

/// Debug-only ownership check: every `queued_pending` marker must correspond to
/// a waiting queue entry (SM-1/SM-3). Active prompts clear the marker at pop.
async fn debug_assert_queue_invariant(state: &Arc<ServerState>, session_id: &str) {
    #[cfg(debug_assertions)]
    {
        let pending_ids: HashSet<String> = {
            let queues = SESSION_QUEUES.lock().await;
            queues
                .get(session_id)
                .map(|queue| queue.pending.iter().map(|p| p.message_id.clone()).collect())
                .unwrap_or_default()
        };
        let sessions = state.sessions.lock().await;
        if let Some(session) = sessions.get(session_id) {
            for message in &session.messages {
                if is_queued_pending(message) {
                    debug_assert!(
                        pending_ids.contains(&message.id),
                        "queued_pending marker without a queue entry: {}",
                        message.id
                    );
                }
            }
        }
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = (state, session_id);
    }
}

/// Take the next queued prompt for step-boundary steering if it targets the
/// same provider/model/variant/agent as the active run. Two-phase pop (resolve
/// mentions first, pop second) so a resolution failure leaves it queued.
async fn take_queued_prompt_for_steering(
    state: Arc<ServerState>,
    session_id: String,
    directory: String,
    active_provider: String,
    active_model: String,
    active_variant: Option<String>,
    active_agent: Option<String>,
) -> Option<opencode_session::SteerInput> {
    let candidate = {
        let queues = SESSION_QUEUES.lock().await;
        let front = queues.get(&session_id)?.pending.front()?;
        if front.provider_id != active_provider
            || front.model_id != active_model
            || front.variant != active_variant
            || front.agent != active_agent
        {
            return None;
        }
        front.clone()
    };

    let (subagent_mentions, non_subagent_mentions) = agent_mention_names(&directory);
    let mut parts = match opencode_session::resolve_prompt_parts(
        &candidate.prompt_text,
        FsPath::new(&directory),
        &subagent_mentions,
        &non_subagent_mentions,
    )
    .await
    {
        Ok(parts) => parts,
        Err(_) => return None,
    };
    for explicit in candidate.parts {
        if matches!(explicit, opencode_session::PartInput::Text { .. }) {
            continue;
        }
        if let opencode_session::PartInput::File {
            url: ref existing, ..
        } = explicit
        {
            if parts.iter().any(|part| {
                matches!(part, opencode_session::PartInput::File { url, .. } if url == existing)
            }) {
                continue;
            }
        }
        parts.push(explicit);
    }

    let (message_id, depth, materialized) = {
        let mut queues = SESSION_QUEUES.lock().await;
        let queue = queues.get_mut(&session_id)?;
        if queue.pending.front().map(|front| &front.message_id) != Some(&candidate.message_id) {
            return None;
        }
        // BUG-113: hand the runner the canonical accept-time materialized user
        // message (exact id and part ids) while clearing its queued marker, so
        // steering reuses it instead of materializing a duplicate text part.
        let materialized = {
            let mut sessions = state.sessions.lock().await;
            let session = sessions.get_mut(&session_id)?;
            let message = session.get_message_mut(&candidate.message_id)?;
            let was_marked = message.metadata.remove("queued_pending").is_some();
            let materialized = message.clone();
            if was_marked {
                session.touch();
            }
            materialized
        };
        let popped = queue.pending.pop_front()?;
        let depth = queue.pending.len();
        (popped.message_id, depth, materialized)
    };

    let status = if depth == 0 {
        SessionRunStatus::Busy
    } else {
        SessionRunStatus::Queued { position: 1, depth }
    };
    set_session_run_status(&state, &session_id, status).await;
    state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": session_id,
            "source": "prompt.steered",
        })
        .to_string(),
    );
    debug_assert_queue_invariant(&state, &session_id).await;

    Some(opencode_session::SteerInput {
        message_id,
        materialized,
        parts,
        model: Some(opencode_session::prompt::ModelRef {
            provider_id: candidate.provider_id,
            model_id: candidate.model_id,
        }),
        agent: candidate.agent,
        variant: candidate.variant,
    })
}

fn part_text_len(part_type: &opencode_session::PartType) -> usize {
    use opencode_session::PartType;
    match part_type {
        PartType::Text { text, .. } => text.len(),
        PartType::Reasoning { text } => text.len(),
        _ => 0,
    }
}

/// Adopt the snapshot's copy of a part unless it would regress streamed output.
fn advance_part(
    existing: &mut opencode_session::MessagePart,
    snapshot: &opencode_session::MessagePart,
) {
    use opencode_session::PartType;
    let both_streamed = matches!(
        (&existing.part_type, &snapshot.part_type),
        (PartType::Text { .. }, PartType::Text { .. })
            | (PartType::Reasoning { .. }, PartType::Reasoning { .. })
    );
    if both_streamed && part_text_len(&snapshot.part_type) < part_text_len(&existing.part_type) {
        return;
    }
    existing.part_type = snapshot.part_type.clone();
}

/// Merge message metadata without dropping a newer terminal record.
fn merge_message_metadata(
    existing: &mut HashMap<String, serde_json::Value>,
    snapshot: &HashMap<String, serde_json::Value>,
) {
    // A run that consumed a queued prompt removes this marker; its absence in
    // the snapshot is authoritative, so let the snapshot clear it.
    if !snapshot.contains_key("queued_pending") {
        existing.remove("queued_pending");
    }

    let has_terminal_record = existing.contains_key("error");
    for (key, value) in snapshot {
        // Once a message carries a terminal record (finalize/abort), a stale
        // snapshot must not overwrite it with an earlier, non-terminal value.
        if has_terminal_record && (key == "error" || key == "finish_reason") {
            continue;
        }
        existing.insert(key.clone(), value.clone());
    }
}

/// Advance `existing` in place to at least the progress held by `snapshot`.
///
/// Both messages share an id. The snapshot is a copy taken by the run, so
/// neither side is guaranteed to be newer: the snapshot may carry more streamed
/// text, while `existing` may carry a terminal record written after the
/// snapshot was taken. Keep the union of progress.
fn merge_message_progress(
    existing: &mut opencode_session::SessionMessage,
    snapshot: &opencode_session::SessionMessage,
) {
    let mut part_index: HashMap<String, usize> = existing
        .parts
        .iter()
        .enumerate()
        .map(|(position, part)| (part.id.clone(), position))
        .collect();

    for part in &snapshot.parts {
        match part_index.get(&part.id) {
            Some(&position) => advance_part(&mut existing.parts[position], part),
            None => {
                part_index.insert(part.id.clone(), existing.parts.len());
                existing.parts.push(part.clone());
            }
        }
    }

    merge_message_metadata(&mut existing.metadata, &snapshot.metadata);
    if existing.usage.is_none() {
        existing.usage = snapshot.usage.clone();
    }
}

/// Merge a runner snapshot into the shared session without regressing it.
///
/// The snapshot is derived from a clone taken at run start, so it may be
/// missing messages produced by other writers (a queued prompt, another
/// server, a finalize record) and it may hold older copies of messages the
/// shared state has since advanced or removed. The shared session is
/// authoritative: a snapshot may only add new messages or advance existing
/// ones, never roll state back (BUG-043, BUG-047, BUG-051).
fn merge_session_snapshot(
    existing: &mut opencode_session::Session,
    snapshot: opencode_session::Session,
) {
    let deleted = existing.deleted_message_ids();

    // Queued-but-unobserved prompts sit after the in-flight assistant message;
    // keep them aside so run progress is inserted ahead of them.
    let mut queued: Vec<opencode_session::SessionMessage> = Vec::new();
    let mut merged: Vec<opencode_session::SessionMessage> =
        Vec::with_capacity(existing.messages.len());
    for message in existing.messages.drain(..) {
        if is_queued_pending(&message) {
            queued.push(message);
        } else {
            merged.push(message);
        }
    }

    let mut index: HashMap<String, usize> = merged
        .iter()
        .enumerate()
        .map(|(position, message)| (message.id.clone(), position))
        .collect();

    let mut snapshot_ids: HashSet<String> = HashSet::with_capacity(snapshot.messages.len());
    for message in &snapshot.messages {
        snapshot_ids.insert(message.id.clone());
        if let Some(&position) = index.get(&message.id) {
            merge_message_progress(&mut merged[position], message);
            continue;
        }
        if deleted.contains(&message.id) {
            continue;
        }
        index.insert(message.id.clone(), merged.len());
        merged.push(message.clone());
    }

    for message in queued {
        if !snapshot_ids.contains(&message.id) {
            merged.push(message);
        }
    }

    existing.messages = merged;

    // The shared session stays authoritative for a title that already exists,
    // but a run-generated title must be able to upgrade the creation placeholder.
    // Adopt the snapshot title only while the shared title is still the default
    // placeholder; once it is non-default (a generated title already applied or a
    // user rename that landed while the run was in flight) the shared value wins.
    if existing.is_default_title()
        && !snapshot.is_default_title()
        && !snapshot.title.trim().is_empty()
    {
        existing.title = snapshot.title;
    }

    // The shared session stays authoritative for identity and title, so only
    // adopt run-produced state the shared view may not have yet.
    if snapshot.summary.is_some() {
        existing.summary = snapshot.summary;
    }
    if snapshot.usage.is_some() {
        existing.usage = snapshot.usage;
    }
    for (key, value) in snapshot.metadata {
        if key == "title_auto" || key == "deleted_message_ids" {
            continue;
        }
        existing.metadata.entry(key).or_insert(value);
    }
    // Never let a stale snapshot move the session's freshness backwards, or the
    // storage freshness guard would reject the newer shared state.
    existing.time.updated = existing.time.updated.max(snapshot.time.updated);
    existing.time.created = existing.time.created.min(snapshot.time.created);
}

async fn apply_session_snapshot(
    state: &Arc<ServerState>,
    session_id: &str,
    snapshot: opencode_session::Session,
) {
    let mut sessions = state.sessions.lock().await;
    if let Some(existing) = sessions.get_mut(session_id) {
        merge_session_snapshot(existing, snapshot);
    } else {
        sessions.update(snapshot);
    }
}

/// FEAT-046: resolve a `task` subagent for the calling session.
///
/// Registry-driven: unknown (or non-subagent) names fail without creating a
/// session. Enforces the configurable `subagent_depth` (reference default `1`)
/// by walking the caller's `parent_id` chain. The subagent's configured model
/// wins over the parent model.
async fn resolve_task_subagent(
    state: &Arc<ServerState>,
    parent_id: &str,
    directory: &str,
    name: &str,
) -> std::result::Result<opencode_tool::ResolvedSubagent, opencode_tool::ToolError> {
    let config = load_config(std::path::Path::new(directory)).ok();
    let registry = AgentRegistry::from_optional_config(config.as_ref());
    let subagent = registry.resolve_subagent(name).ok_or_else(|| {
        opencode_tool::ToolError::ExecutionError(format!(
            "Unknown agent type: {} is not a valid agent type",
            name
        ))
    })?;

    let max_depth = config
        .as_ref()
        .map(|config| config.subagent_depth_limit())
        .unwrap_or(1);
    let depth = {
        let sessions = state.sessions.lock().await;
        let mut depth = 0u32;
        let mut cursor = sessions
            .get(parent_id)
            .and_then(|session| session.parent_id.clone());
        while let Some(id) = cursor {
            depth += 1;
            if depth > 64 {
                break;
            }
            cursor = sessions
                .get(&id)
                .and_then(|session| session.parent_id.clone());
        }
        depth
    };
    if depth >= max_depth {
        return Err(opencode_tool::ToolError::ExecutionError(format!(
            "Subagent depth limit reached ({}). Increase \"subagent_depth\" to allow nested subagents.",
            max_depth
        )));
    }

    Ok(opencode_tool::ResolvedSubagent {
        name: subagent.name.clone(),
        model: subagent
            .model
            .as_ref()
            .map(|model| format!("{}:{}", model.provider_id, model.model_id)),
        permits_task: subagent.permits_permission("task"),
        permits_todowrite: subagent.permits_permission("todowrite"),
    })
}

/// FEAT-045: create the real, persisted child session a `task` call targets.
/// Sets `parent_id` (via [`SessionManager::create_child`]), the reference title
/// `"<description> (@<agent> subagent)"`, and records the agent/model so the
/// child prompt and later surfacing can resolve them. FEAT-046 makes the
/// `subagent_depth` guard config-driven and derives the child session's
/// permission overlay from the parent session plus default `todowrite`/`task`
/// denies.
async fn create_child_subagent_session(
    state: Arc<ServerState>,
    parent_id: String,
    agent: String,
    title: Option<String>,
    model: Option<String>,
    disabled_tools: Vec<String>,
    default_provider_id: &str,
    default_model_id: &str,
) -> std::result::Result<String, opencode_tool::ToolError> {
    let directory = {
        let sessions = state.sessions.lock().await;
        sessions
            .get(&parent_id)
            .map(|session| session.directory.clone())
    };
    let config = directory
        .as_deref()
        .and_then(|directory| load_config(std::path::Path::new(directory)).ok());
    let max_depth = config
        .as_ref()
        .map(|config| config.subagent_depth_limit())
        .unwrap_or(1);
    let registry = AgentRegistry::from_optional_config(config.as_ref());

    let mut sessions = state.sessions.lock().await;

    let parent_permission = sessions
        .get(&parent_id)
        .and_then(|session| session.permission.clone())
        .map(|overlay| crate::agentic::ruleset_from_session(&overlay))
        .unwrap_or_default();

    // Count the calling session's ancestors; a root session may spawn
    // `subagent_depth` levels, matching the reference default of 1.
    let mut depth = 0u32;
    let mut cursor = sessions.get(&parent_id).and_then(|s| s.parent_id.clone());
    while let Some(id) = cursor {
        depth += 1;
        if depth > 64 {
            break;
        }
        cursor = sessions.get(&id).and_then(|s| s.parent_id.clone());
    }
    if depth >= max_depth {
        return Err(opencode_tool::ToolError::ExecutionError(format!(
            "Subagent depth limit reached ({}). Increase \"subagent_depth\" to allow nested subagents.",
            max_depth
        )));
    }

    let derived_permission = registry.resolve_subagent(&agent).map(|subagent| {
        opencode_agent::derive_subagent_session_permission(&parent_permission, subagent)
    });

    let Some(child) = sessions.create_child(&parent_id) else {
        return Err(opencode_tool::ToolError::ExecutionError(format!(
            "Parent session not found: {}",
            parent_id
        )));
    };
    let child_id = child.id.clone();
    let reference_title = format!(
        "{} (@{} subagent)",
        title.as_deref().unwrap_or("Task"),
        agent
    );
    let model_ref =
        model.unwrap_or_else(|| format!("{}:{}", default_provider_id, default_model_id));
    if let Some(child) = sessions.get_mut(&child_id) {
        child.title = reference_title;
        child
            .metadata
            .insert("agent".to_string(), serde_json::json!(&agent));
        child.metadata.insert(
            "subagent_description".to_string(),
            serde_json::json!(title.as_deref().unwrap_or("Task")),
        );
        child.metadata.insert(
            "subagent_parent_id".to_string(),
            serde_json::json!(&parent_id),
        );
        child
            .metadata
            .insert("model".to_string(), serde_json::json!(&model_ref));
        child.metadata.insert(
            "subagent_disabled_tools".to_string(),
            serde_json::json!(disabled_tools),
        );
        if let Some(derived_permission) = &derived_permission {
            child.metadata.insert(
                "subagent_permission".to_string(),
                serde_json::json!(derived_permission),
            );
            let mut overlay = child.permission.clone().unwrap_or_default();
            for rule in derived_permission
                .iter()
                .filter(|rule| rule.action == opencode_permission::PermissionAction::Deny)
            {
                if !overlay.deny.contains(&rule.permission) {
                    overlay.deny.push(rule.permission.clone());
                }
            }
            child.permission = Some(overlay);
        }
    }
    drop(sessions);
    state.mark_session_hydrated(&child_id).await;
    persist_sessions_if_enabled(&state).await;
    Ok(child_id)
}

/// FEAT-045: run one prompt turn against a real child (`task`) session and
/// return the child's final assistant text. The child is prompted through the
/// canonical [`opencode_session::SessionPrompt`] path so its messages are
/// persisted like any other session; the caller's `task` tool then wraps the
/// returned text in the `<task ...>` output.
async fn prompt_child_subagent(
    state: Arc<ServerState>,
    child_id: String,
    prompt: String,
    provider: Arc<dyn opencode_provider::Provider>,
    default_provider_id: &str,
    default_model_id: &str,
) -> std::result::Result<String, opencode_tool::ToolError> {
    let mut child = {
        let sessions = state.sessions.lock().await;
        sessions.get(&child_id).cloned().ok_or_else(|| {
            opencode_tool::ToolError::ExecutionError(format!(
                "Unknown subagent session: {}. Start without task_id first.",
                child_id
            ))
        })?
    };

    let agent_name = child
        .metadata
        .get("agent")
        .and_then(|value| value.as_str())
        .map(str::to_string);

    let (provider_id, model_id) = child
        .metadata
        .get("model")
        .and_then(|value| value.as_str())
        .and_then(|raw| raw.split_once(':').or_else(|| raw.split_once('/')))
        .map(|(provider, model)| (provider.to_string(), model.to_string()))
        .unwrap_or_else(|| {
            (
                default_provider_id.to_string(),
                default_model_id.to_string(),
            )
        });

    let supports_tools = provider
        .get_model(&model_id)
        .map(|model| model.supports_tools)
        .unwrap_or(true);
    let resolved = crate::agentic::resolve_agentic_context(
        &child.directory,
        agent_name,
        &model_id,
        &provider_id,
        supports_tools,
    )
    .await;

    // FEAT-046: apply the parent-derived subagent permission ruleset to the
    // child's tool set (default `todowrite`/`task` denies unless the subagent
    // already permits them).
    let mut resolved = resolved;
    let derived_rules: opencode_permission::PermissionRuleset = child
        .metadata
        .get("subagent_permission")
        .and_then(|value| {
            serde_json::from_value::<opencode_permission::PermissionRuleset>(value.clone()).ok()
        })
        .unwrap_or_default();
    if !derived_rules.is_empty() {
        let tool_names: Vec<String> = resolved
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .collect();
        let disabled = opencode_permission::disabled(&tool_names, &derived_rules);
        resolved.tools.retain(|tool| !disabled.contains(&tool.name));
    }
    // BUG-111: child tool permission asks must evaluate the subagent's agent
    // rules plus its derived session ruleset, matching vanilla's
    // `Permission.merge(agent.permission, session.permission)`.
    let child_agent_rules =
        crate::agentic::merged_ruleset(&resolved.agent.permission, &derived_rules);

    child
        .metadata
        .insert("agent".to_string(), serde_json::json!(&resolved.agent_name));
    child.metadata.insert(
        "model_provider".to_string(),
        serde_json::json!(&provider_id),
    );
    child
        .metadata
        .insert("model_id".to_string(), serde_json::json!(&model_id));

    configure_lsp_for_directory(&state.lsp_registry, FsPath::new(&child.directory)).await;
    let child_config = load_config(FsPath::new(&child.directory)).ok();
    let mut runner_builder = opencode_session::SessionPrompt::new(Arc::new(RwLock::new(
        opencode_session::SessionStateManager::new(),
    )))
    .with_lsp_registry(state.lsp_registry.clone())
    // BUG-111: subagent permission asks must park and surface exactly like the
    // main prompt instead of auto-approving through a missing callback.
    .with_ask_callback(permission_callback_for(
        state.clone(),
        child_id.clone(),
        child_agent_rules,
    ))
    // BUG-056: subagent runs must park on a `question` exactly like the main
    // prompt, so the ask becomes a real blocking tool result instead of a
    // no-callback error that lets the turn continue.
    .with_ask_question_callback(question_callback_for(state.clone(), child_id.clone()))
    .with_workspace_intelligence_policy(workspace_intelligence_policy(child_config.as_ref()));
    if let Some((title_provider, title_model_id)) = resolve_title_model(
        &state,
        &provider_id,
        &child.directory,
        child_config
            .as_ref()
            .and_then(|config| config.small_model.as_deref()),
    ) {
        runner_builder = runner_builder.with_title_model(title_provider, title_model_id);
    }
    let runner = runner_builder;
    let input = opencode_session::PromptInput {
        session_id: child_id.clone(),
        message_id: None,
        model: Some(opencode_session::prompt::ModelRef {
            provider_id: provider_id.clone(),
            model_id: model_id.clone(),
        }),
        agent: Some(resolved.agent_name.clone()),
        no_reply: false,
        system: None,
        variant: None,
        parts: vec![opencode_session::PartInput::Text { text: prompt }],
        tools: None,
    };

    runner
        .prompt_with_update_hook(
            input,
            &mut child,
            provider,
            Some(resolved.system_prompt.clone()),
            resolved.dynamic_context.clone(),
            resolved.tools.clone(),
            resolved.params.clone(),
            None,
        )
        .await
        .map_err(|error| opencode_tool::ToolError::ExecutionError(error.to_string()))?;

    apply_session_snapshot(&state, &child_id, child.clone()).await;
    persist_sessions_if_enabled(&state).await;

    let output = child
        .messages
        .iter()
        .rev()
        .find(|message| matches!(message.role, opencode_session::MessageRole::Assistant))
        .map(|message| message.get_text())
        .unwrap_or_default();

    Ok(output)
}

/// Cancels a [`CancellationToken`] when dropped unless disarmed. Used to stop a
/// detached foreground child run when the awaiting tool future is dropped (e.g.
/// the parent turn is aborted), while leaving a promoted run alive.
struct AbortOnDrop {
    token: opencode_tool::CancellationToken,
    armed: bool,
}

impl AbortOnDrop {
    fn new(token: opencode_tool::CancellationToken) -> Self {
        Self { token, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.token.cancel();
        }
    }
}

/// Render the reference `<task ...>` wrapper for a synthetic background result
/// injected into the parent session.
fn render_background_task_message(
    session_id: &str,
    state: &str,
    summary: &str,
    text: &str,
) -> String {
    let tag = if state == "error" {
        "task_error"
    } else {
        "task_result"
    };
    format!(
        "<task id=\"{}\" state=\"{}\">\n<summary>{}</summary>\n<{}>\n{}\n</{}>\n</task>",
        session_id, state, summary, tag, text, tag
    )
}

/// Append a synthetic completion/error message to the parent session so the
/// parent agent sees the background task result on its next turn (FEAT-048).
async fn inject_background_result(
    state: &Arc<ServerState>,
    parent_id: &str,
    child_id: &str,
    state_label: &str,
    summary: &str,
    text: &str,
) {
    let rendered = render_background_task_message(child_id, state_label, summary, text);
    {
        let mut sessions = state.sessions.lock().await;
        let Some(parent) = sessions.get_mut(parent_id) else {
            return;
        };
        let mut message = opencode_session::SessionMessage::user(parent_id.to_string(), rendered);
        if let Some(part) = message.parts.first_mut() {
            if let opencode_session::PartType::Text { synthetic, .. } = &mut part.part_type {
                *synthetic = Some(true);
            }
        }
        message
            .metadata
            .insert("synthetic".to_string(), serde_json::json!(true));
        message
            .metadata
            .insert("task_id".to_string(), serde_json::json!(child_id));
        message.metadata.insert(
            "background_task_state".to_string(),
            serde_json::json!(state_label),
        );
        parent.messages.push(message);
        parent.touch();
    }
    state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": parent_id,
            "source": "task.background_result",
        })
        .to_string(),
    );
    persist_sessions_if_enabled(state).await;
}

/// FEAT-048: run a `task` subagent in a detached task. When `promoted` is set
/// (explicit background, or `ctrl+b` on a foreground run), inject the result into
/// the parent on completion/failure. Foreground waiters receive the raw result
/// over `result_tx`; promoted/abandoned waiters simply drop the receiver.
#[allow(clippy::too_many_arguments)]
async fn run_child_task(
    state: Arc<ServerState>,
    parent_id: String,
    child_id: String,
    description: String,
    prompt: String,
    provider: Arc<dyn opencode_provider::Provider>,
    default_provider_id: String,
    default_model_id: String,
    abort: opencode_tool::CancellationToken,
    result_tx: oneshot::Sender<std::result::Result<String, opencode_tool::ToolError>>,
    promoted: Arc<AtomicBool>,
) {
    let outcome = tokio::select! {
        // Prefer cancellation deterministically: if the token is already
        // cancelled, the child must not run (and must not inject a result into
        // the parent) even if the prompt future would fail or finish quickly.
        biased;
        _ = abort.cancelled() => {
            TASK_RUNS.lock().await.remove(&child_id);
            return;
        }
        result = prompt_child_subagent(
            state.clone(),
            child_id.clone(),
            prompt,
            provider,
            &default_provider_id,
            &default_model_id,
        ) => result,
    };

    if promoted.load(Ordering::SeqCst) {
        match &outcome {
            Ok(text) => {
                inject_background_result(
                    &state,
                    &parent_id,
                    &child_id,
                    "completed",
                    &format!("Background task completed: {}", description),
                    text,
                )
                .await;
            }
            Err(error) => {
                inject_background_result(
                    &state,
                    &parent_id,
                    &child_id,
                    "error",
                    &format!("Background task failed: {}", description),
                    &error.to_string(),
                )
                .await;
            }
        }
    }

    let _ = result_tx.send(outcome);
    TASK_RUNS.lock().await.remove(&child_id);
}

fn inspect_session_status_label(status: &opencode_session::SessionStatus) -> &'static str {
    match status {
        opencode_session::SessionStatus::Active => "active",
        opencode_session::SessionStatus::Completed => "completed",
        opencode_session::SessionStatus::Archived => "archived",
        opencode_session::SessionStatus::Compacting => "compacting",
    }
}

fn inspect_message_role_label(role: &opencode_session::MessageRole) -> &'static str {
    match role {
        opencode_session::MessageRole::User => "user",
        opencode_session::MessageRole::Assistant => "assistant",
        opencode_session::MessageRole::System => "system",
        opencode_session::MessageRole::Tool => "tool",
    }
}

fn inspect_message_is_queued(message: &opencode_session::SessionMessage) -> bool {
    message
        .metadata
        .get("queued_pending")
        .and_then(|value| value.as_bool())
        == Some(true)
}

fn inspect_truncate(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// One-line, bounded preview of a message part, used by the read-only
/// cross-session inspection surface (FEAT-026).
fn inspect_part_preview(part: &opencode_session::MessagePart) -> Option<String> {
    use opencode_session::PartType;
    const MAX: usize = 200;
    match &part.part_type {
        PartType::Text { text, .. } => {
            if text.trim().is_empty() {
                None
            } else {
                Some(inspect_truncate(text, MAX))
            }
        }
        PartType::Reasoning { text } => {
            if text.trim().is_empty() {
                None
            } else {
                Some(format!("thinking: {}", inspect_truncate(text, MAX)))
            }
        }
        PartType::ToolCall { name, input, .. } => Some(format!(
            "[tool call] {} {}",
            name,
            inspect_truncate(&input.to_string(), MAX)
        )),
        PartType::ToolResult {
            content, is_error, ..
        } => {
            let label = if *is_error {
                "[tool error]"
            } else {
                "[tool result]"
            };
            Some(format!("{} {}", label, inspect_truncate(content, MAX)))
        }
        PartType::File { filename, .. } => Some(format!("[file] {}", filename)),
        PartType::Patch { filepath, .. } => Some(format!("[patch] {}", filepath)),
        PartType::Subtask {
            description,
            status,
            ..
        } => Some(format!(
            "[subtask:{}] {}",
            status,
            inspect_truncate(description, MAX)
        )),
        PartType::Retry { count, reason } => Some(format!(
            "[retry {}] {}",
            count,
            inspect_truncate(reason, MAX)
        )),
        PartType::Agent { name, status } => Some(format!("[agent {}: {}]", name, status)),
        PartType::Compaction { summary } => {
            if summary.trim().is_empty() {
                None
            } else {
                Some(format!("compaction: {}", inspect_truncate(summary, MAX)))
            }
        }
        PartType::StepStart { .. } | PartType::StepFinish { .. } | PartType::Snapshot { .. } => {
            None
        }
    }
}

fn inspect_message_previews(message: &opencode_session::SessionMessage) -> Vec<String> {
    message
        .parts
        .iter()
        .filter_map(inspect_part_preview)
        .collect()
}

/// Select one session by exact id, slug, or title, then by unique substring.
/// Mirrors the CLI `session inspect` resolution order.
fn resolve_inspectable_session<'a>(
    sessions: &[&'a opencode_session::Session],
    target: &str,
) -> std::result::Result<&'a opencode_session::Session, opencode_tool::ToolError> {
    let target_lower = target.to_lowercase();
    if let Some(session) = sessions
        .iter()
        .copied()
        .find(|session| session.id == target)
    {
        return Ok(session);
    }
    if let Some(session) = sessions
        .iter()
        .copied()
        .find(|session| session.slug == target)
    {
        return Ok(session);
    }
    if let Some(session) = sessions
        .iter()
        .copied()
        .find(|session| session.title.to_lowercase() == target_lower)
    {
        return Ok(session);
    }

    let matches: Vec<&opencode_session::Session> = sessions
        .iter()
        .copied()
        .filter(|session| {
            session.id.to_lowercase().contains(&target_lower)
                || session.slug.to_lowercase().contains(&target_lower)
                || session.title.to_lowercase().contains(&target_lower)
        })
        .collect();

    match matches.as_slice() {
        [single] => Ok(single),
        [] => Err(opencode_tool::ToolError::ExecutionError(format!(
            "No session in this workspace matches `{}`",
            target
        ))),
        _ => Err(opencode_tool::ToolError::ExecutionError(format!(
            "Session `{}` is ambiguous; matches: {}",
            target,
            matches
                .iter()
                .map(|session| session.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// Resolve a read-only cross-session inspection request against the server's
/// in-memory sessions, scoped to the caller's workspace.
///
/// Sessions from other workspaces are excluded by default (fail-closed): a
/// session is visible only when its `workspace_identity` matches the caller's.
/// The explicit cross-workspace override is defined by FEAT-057 and is
/// intentionally not implemented here.
async fn inspect_session_for_tool(
    state: &Arc<ServerState>,
    current_workspace: Option<String>,
    request: opencode_tool::SessionInspectRequest,
) -> std::result::Result<opencode_tool::SessionInspectResponse, opencode_tool::ToolError> {
    use opencode_tool::{
        SessionInspectRequest, SessionInspectResponse, SessionSummaryData, SessionTranscriptData,
        SessionTranscriptMessageData,
    };

    // Cross-session inspect reads live messages; hydrate the resolved target
    // when it was metadata-only from lazy startup (FEAT-101).
    if let SessionInspectRequest::Read { id, .. } = &request {
        let target_id = {
            let manager = state.sessions.lock().await;
            let visible: Vec<&opencode_session::Session> = manager
                .list()
                .into_iter()
                .filter(|session| session.workspace_identity == current_workspace)
                .collect();
            resolve_inspectable_session(&visible, id)
                .ok()
                .map(|session| session.id.clone())
        };
        if let Some(target_id) = target_id {
            state
                .ensure_session_loaded(&target_id)
                .await
                .map_err(|err| opencode_tool::ToolError::ExecutionError(err.to_string()))?;
        }
    }

    let manager = state.sessions.lock().await;
    let visible: Vec<&opencode_session::Session> = manager
        .list()
        .into_iter()
        .filter(|session| session.workspace_identity == current_workspace)
        .collect();

    match request {
        SessionInspectRequest::List { query, limit } => {
            let needle = query.map(|query| query.to_lowercase());
            let mut sessions: Vec<&opencode_session::Session> = visible
                .into_iter()
                .filter(|session| match &needle {
                    Some(needle) => {
                        session.title.to_lowercase().contains(needle)
                            || session.id.to_lowercase().contains(needle)
                            || session.slug.to_lowercase().contains(needle)
                    }
                    None => true,
                })
                .collect();
            sessions.sort_by(|a, b| b.time.updated.cmp(&a.time.updated));
            let total = sessions.len();
            let summaries: Vec<SessionSummaryData> = sessions
                .into_iter()
                .take(limit)
                .map(|session| SessionSummaryData {
                    id: session.id.clone(),
                    title: session.title.clone(),
                    status: inspect_session_status_label(&session.status).to_string(),
                    updated: session.time.updated,
                    directory: session.directory.clone(),
                })
                .collect();
            Ok(SessionInspectResponse::List {
                sessions: summaries,
                total,
            })
        }
        SessionInspectRequest::Read { id, limit, offset } => {
            let target = resolve_inspectable_session(&visible, &id)?;
            let messages: Vec<&opencode_session::SessionMessage> = target
                .messages
                .iter()
                .filter(|message| !inspect_message_is_queued(message))
                .collect();
            let total = messages.len();
            let slice: Vec<SessionTranscriptMessageData> = messages
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|message| SessionTranscriptMessageData {
                    role: inspect_message_role_label(&message.role).to_string(),
                    created: message.created_at.timestamp_millis(),
                    previews: inspect_message_previews(message),
                })
                .collect();
            let returned = slice.len();
            Ok(SessionInspectResponse::Read(SessionTranscriptData {
                id: target.id.clone(),
                title: target.title.clone(),
                status: inspect_session_status_label(&target.status).to_string(),
                directory: target.directory.clone(),
                total,
                offset,
                returned,
                messages: slice,
            }))
        }
    }
}

#[cfg(test)]
mod session_inspect_tests {
    use super::*;
    use opencode_tool::{SessionInspectRequest, SessionInspectResponse, ToolError};

    /// Seed two sessions in distinct workspaces; returns (a_id, b_id, workspace_a).
    async fn seed(state: &Arc<ServerState>) -> (String, String, String) {
        let mut manager = state.sessions.lock().await;
        let workspace_a =
            opencode_session::Session::canonical_workspace_identity("/tmp/feat026-ws-a").unwrap();

        let a = manager.create("proj", "/tmp/feat026-ws-a");
        {
            let session = manager.get_mut(&a.id).expect("session a exists");
            session.add_user_message("hello from a");
            session.add_assistant_message().add_text("reply from a");
        }

        let b = manager.create("proj", "/tmp/feat026-ws-b");
        manager
            .get_mut(&b.id)
            .expect("session b exists")
            .add_user_message("hello from b");

        (a.id, b.id, workspace_a)
    }

    #[tokio::test]
    async fn list_excludes_other_workspaces() {
        let state = Arc::new(ServerState::new());
        let (a_id, _b_id, workspace_a) = seed(&state).await;

        let response = inspect_session_for_tool(
            &state,
            Some(workspace_a),
            SessionInspectRequest::List {
                query: None,
                limit: 20,
            },
        )
        .await
        .expect("list succeeds");

        match response {
            SessionInspectResponse::List { sessions, total } => {
                assert_eq!(total, 1, "only the same-workspace session is visible");
                assert_eq!(sessions.len(), 1);
                assert_eq!(sessions[0].id, a_id);
            }
            _ => panic!("expected a list response"),
        }
    }

    #[tokio::test]
    async fn read_rejects_other_workspace() {
        let state = Arc::new(ServerState::new());
        let (_a_id, b_id, workspace_a) = seed(&state).await;

        let error = inspect_session_for_tool(
            &state,
            Some(workspace_a),
            SessionInspectRequest::Read {
                id: b_id,
                limit: 10,
                offset: 0,
            },
        )
        .await
        .expect_err("cross-workspace read must fail closed");

        assert!(matches!(error, ToolError::ExecutionError(_)));
    }

    #[tokio::test]
    async fn read_paginates_same_workspace_transcript() {
        let state = Arc::new(ServerState::new());
        let (a_id, _b_id, workspace_a) = seed(&state).await;

        let response = inspect_session_for_tool(
            &state,
            Some(workspace_a),
            SessionInspectRequest::Read {
                id: a_id.clone(),
                limit: 1,
                offset: 0,
            },
        )
        .await
        .expect("same-workspace read succeeds");

        match response {
            SessionInspectResponse::Read(data) => {
                assert_eq!(data.id, a_id);
                assert_eq!(data.total, 2);
                assert_eq!(data.returned, 1);
                assert_eq!(data.messages.len(), 1);
                assert!(!data.messages[0].previews.is_empty());
            }
            _ => panic!("expected a read response"),
        }
    }
}

#[cfg(test)]
mod manual_compaction_tests {
    use super::*;

    #[tokio::test]
    async fn manual_compaction_route_compacts_history() {
        let state = Arc::new(ServerState::new());
        let id = {
            let mut sessions = state.sessions.lock().await;
            let created = sessions.create("proj", "/tmp/bug128-manual-compact");
            let session = sessions
                .get_mut(&created.id)
                .expect("created session exists");
            for i in 0..3 {
                session.add_user_message(format!("old user {i}"));
                session
                    .add_assistant_message()
                    .add_text(format!("old reply {i}"));
            }
            session.add_user_message("latest prompt");
            created.id
        };

        let Json(response) = start_compaction(State(Arc::clone(&state)), Path(id.clone()))
            .await
            .expect("manual compaction route should succeed");
        assert_eq!(response["compacted"], true, "response: {response}");
        assert_eq!(response["success"], true, "response: {response}");
        assert!(response["summary"].as_str().is_some());

        let sessions = state.sessions.lock().await;
        let session = sessions.get(&id).expect("session still exists");
        assert!(
            session
                .messages
                .iter()
                .flat_map(|m| m.parts.iter())
                .any(|p| matches!(p.part_type, opencode_session::PartType::Compaction { .. })),
            "manual /compact must insert a visible Compaction part"
        );
        assert!(session.time.compacting.is_some());
    }
}

/// Names of registered agents, split into `task`-capable subagents and the
/// rest (primaries and hidden agents). FEAT-049 uses this to resolve
/// `@agent-name` mentions in a prompt: subagent names route through the task
/// path, other registered names are rejected with a clear error, and unknown
/// tokens stay plain text.
/// Resolve the workspace-intelligence capability-profile policy from config.
///
/// No `workspaceIntelligence` section keeps the built-in Qwen experiment
/// profile (prior behavior). An explicit empty profile list disables workspace
/// intelligence. Invalid profiles are dropped and logged; when none remain the
/// generic provider is used.
pub(crate) fn workspace_intelligence_policy(
    config: Option<&opencode_config::Config>,
) -> opencode_scopemux::WorkspaceIntelligencePolicy {
    use opencode_scopemux::WorkspaceIntelligencePolicy;
    let map_config = config
        .and_then(|config| config.workspace_intelligence.as_ref())
        .and_then(|settings| settings.map.clone());
    let policy = match config.and_then(|config| config.workspace_intelligence.as_ref()) {
        Some(settings) if !settings.profiles.is_empty() => {
            let policy = WorkspaceIntelligencePolicy::new(settings.profiles.clone());
            for (name, reason) in policy.rejected() {
                tracing::warn!(
                    profile = %name,
                    reason = %reason,
                    "rejected workspace-intelligence profile"
                );
            }
            policy
        }
        Some(_) => WorkspaceIntelligencePolicy::generic_only(),
        None => WorkspaceIntelligencePolicy::qwen_experiment(),
    };
    policy.with_map_config(map_config)
}

fn agent_mention_names(directory: &str) -> (Vec<String>, Vec<String>) {
    let config = load_config(FsPath::new(directory)).ok();
    let registry = AgentRegistry::from_optional_config(config.as_ref());
    let mut subagents = Vec::new();
    let mut non_subagents = Vec::new();
    for agent in registry.list_all() {
        if agent.is_subagent_capable() {
            subagents.push(agent.name.clone());
        } else {
            non_subagents.push(agent.name.clone());
        }
    }
    (subagents, non_subagents)
}

async fn run_prompt_turn(
    state: Arc<ServerState>,
    session_id: String,
    pending: PendingPrompt,
    run_cancel: opencode_tool::CancellationToken,
) {
    set_session_run_status(&state, &session_id, SessionRunStatus::Busy).await;

    let task_state = state.clone();
    let mut session = {
        let sessions = task_state.sessions.lock().await;
        let Some(session) = sessions.get(&session_id).cloned() else {
            return;
        };
        session
    };

    // FEAT-110: build the ordered failover chain (selected model + up to two
    // configured `fallback_models`). The wrapper only switches on request-start
    // provider failures; see `opencode_provider::should_fallback`.
    let primary_provider = pending.provider.clone();
    let (provider, fallback_switch): (
        Arc<dyn opencode_provider::Provider>,
        Option<Arc<std::sync::Mutex<Option<opencode_provider::FallbackSwitch>>>>,
    ) = {
        let fallback_refs = load_config(FsPath::new(&session.directory))
            .ok()
            .map(|config| config.fallback_models)
            .unwrap_or_default();
        if fallback_refs.is_empty() {
            (primary_provider, None)
        } else {
            let providers = state.providers.read().unwrap();
            let mut candidates = Vec::new();
            for model_ref in fallback_refs.iter().take(opencode_provider::MAX_FALLBACKS) {
                let Some((provider_id, model_id)) = providers.parse_model_string(model_ref) else {
                    tracing::warn!(
                        model_ref,
                        "fallback model ref could not be parsed; skipping"
                    );
                    continue;
                };
                let Ok(candidate_provider) = providers.get_provider(&provider_id) else {
                    tracing::warn!(
                        provider_id,
                        model_ref,
                        "fallback provider is unavailable; skipping"
                    );
                    continue;
                };
                if candidate_provider.get_model(&model_id).is_none() {
                    tracing::warn!(
                        provider_id,
                        model_id,
                        model_ref,
                        "fallback model is unavailable; skipping"
                    );
                    continue;
                }
                candidates.push(opencode_provider::FallbackCandidate {
                    provider: candidate_provider,
                    model_id,
                });
            }
            if candidates.is_empty() {
                (primary_provider, None)
            } else {
                let wrapper = opencode_provider::FallbackProvider::new(
                    primary_provider,
                    pending.model_id.clone(),
                    candidates,
                    session_id.clone(),
                );
                let handle = wrapper.switch_handle();
                (
                    Arc::new(wrapper) as Arc<dyn opencode_provider::Provider>,
                    Some(handle),
                )
            }
        }
    };
    let task_variant = pending.variant.clone();
    let task_agent = pending.agent.clone();
    let task_model = pending.model_id.clone();
    let task_provider = pending.provider_id.clone();
    let prompt_text = pending.prompt_text.clone();
    let pending_message_id = pending.message_id.clone();
    let explicit_parts = pending.parts.clone();

    // Queued-but-not-yet-active prompts are visible in shared session state so
    // every client can render them, but they must not reach the model as
    // unanswered history for this turn. Keep only the materialized message this
    // turn consumes; the shared-state merge re-appends the still-queued ones.
    session.messages.retain(|message| {
        message.id == pending_message_id
            || message
                .metadata
                .get("queued_pending")
                .and_then(|value| value.as_bool())
                != Some(true)
    });

    // Resolve the agentic request context (agent identity, system prompt,
    // environment block, tool set, LLM params) so coding-session requests
    // behave like the reference agent instead of bare chat. BUG-004.
    let supports_tools = provider
        .get_model(&task_model)
        .map(|model| model.supports_tools)
        .unwrap_or(true);
    let resolved = crate::agentic::resolve_agentic_context(
        &session.directory,
        task_agent.clone(),
        &task_model,
        &task_provider,
        supports_tools,
    )
    .await;
    let agent_rules: opencode_permission::PermissionRuleset = resolved.agent.permission.clone();

    if let Some(variant) = task_variant.as_deref() {
        session
            .metadata
            .insert("model_variant".to_string(), serde_json::json!(variant));
    } else {
        session.metadata.remove("model_variant");
    }
    session.metadata.insert(
        "model_provider".to_string(),
        serde_json::json!(&task_provider),
    );
    session
        .metadata
        .insert("model_id".to_string(), serde_json::json!(&task_model));
    session
        .metadata
        .insert("agent".to_string(), serde_json::json!(&resolved.agent_name));

    let (update_tx, mut update_rx) =
        tokio::sync::mpsc::unbounded_channel::<opencode_session::SessionUpdate>();
    let update_state = task_state.clone();
    // When abort fires, `drain_session_queue` drops this run future to satisfy
    // the hard-cancel guarantee (BUG-043), which detaches this update task. Any
    // deltas still buffered in the channel were produced before the interrupt;
    // forwarding them would append "thinking" to the transcript after the session
    // already reported halted. Gate on the run token so a cancelled run stops
    // emitting streaming appends (vanilla interrupt parity).
    let update_cancel = run_cancel.clone();
    let update_task = tokio::spawn(async move {
        // BUG-047: persist turn progress as it is produced, so a stalled,
        // aborted, or exited run keeps its progress and can be resumed from the
        // latest chunk. New messages persist immediately; in-flight content
        // (streamed text/reasoning, tool calls) persists on a short throttle.
        let mut last_fingerprint = (usize::MAX, usize::MAX, usize::MAX);
        // Structural shape (message count, part count) tracked independently of
        // the persistence fingerprint so a part boundary is broadcast exactly
        // once instead of on every snapshot until the next persistence flush.
        let mut last_structural = (usize::MAX, usize::MAX);
        let mut last_persist = tokio::time::Instant::now() - STREAM_PERSIST_INTERVAL;
        while let Some(update) = update_rx.recv().await {
            if update_cancel.is_cancelled() {
                // The turn was hard-cancelled (BUG-057): drop the pre-interrupt
                // backlog (both deltas and stale snapshots) so a cancelled run
                // cannot append "thinking" or resurrect non-terminal state
                // after the abort finalizes.
                break;
            }
            let snapshot = match update {
                opencode_session::SessionUpdate::Snapshot(snapshot) => *snapshot,
                opencode_session::SessionUpdate::Delta(delta) => {
                    // Token-rate append: forward it to the TUI without touching
                    // the full-session state or triggering a refetch. The TUI
                    // appends it in place, matching vanilla's `message.part.delta`.
                    update_state.broadcast(
                        &serde_json::json!({
                            "type": "message.part.delta",
                            "sessionID": delta.session_id,
                            "messageID": delta.message_id,
                            "field": delta.field,
                            "offset": delta.offset,
                            "delta": delta.delta,
                        })
                        .to_string(),
                    );
                    continue;
                }
            };
            let snapshot_id = snapshot.id.clone();
            let fingerprint = session_content_fingerprint(&snapshot);
            let message_count_changed = fingerprint.0 != last_fingerprint.0;
            let structural_changed = (fingerprint.0, fingerprint.1) != last_structural;
            last_structural = (fingerprint.0, fingerprint.1);
            apply_session_snapshot(&update_state, &snapshot_id, snapshot).await;
            // Only structural changes (new/removed messages or parts) need the
            // TUI to refetch. A snapshot that merely grew existing text is
            // covered by the `message.part.delta` events above, so broadcasting
            // `session.updated` for it would restore the full-refetch storm that
            // made streaming feel slow (BUG-027) for no benefit.
            if structural_changed {
                update_state.broadcast(
                    &serde_json::json!({
                        "type": "session.updated",
                        "sessionID": snapshot_id,
                        "source": "prompt.stream",
                    })
                    .to_string(),
                );
            }
            if message_count_changed
                || (fingerprint != last_fingerprint
                    && last_persist.elapsed() >= STREAM_PERSIST_INTERVAL)
            {
                last_fingerprint = fingerprint;
                last_persist = tokio::time::Instant::now();
                persist_sessions_if_enabled(&update_state).await;
            }
        }
    });
    let update_hook: opencode_session::SessionUpdateHook = Arc::new(move |update| {
        let _ = update_tx.send(update);
    });

    let permission_callback =
        permission_callback_for(task_state.clone(), session_id.clone(), agent_rules.clone());
    // BUG-056: one factory for the question callback, so every runner that can
    // execute the `question` tool (main prompt and `task` subagents) blocks on
    // the ask instead of erroring and continuing the turn.
    let question_callback = question_callback_for(task_state.clone(), session_id.clone());

    // FEAT-045: real, persisted child sessions for the `task` tool. The server
    // owns the session manager and provider, so it supplies the create/prompt
    // callbacks here; `SessionPrompt` otherwise falls back to the in-memory
    // `task_*` subsession map.
    let child_create_state = task_state.clone();
    let child_parent_id = session_id.clone();
    let child_create_provider_id = task_provider.clone();
    let child_create_model_id = task_model.clone();
    let create_subsession_callback: opencode_tool::CreateSubsessionCallback =
        Arc::new(move |agent, title, model, disabled_tools| {
            let state = child_create_state.clone();
            let parent_id = child_parent_id.clone();
            let default_provider_id = child_create_provider_id.clone();
            let default_model_id = child_create_model_id.clone();
            Box::pin(async move {
                create_child_subagent_session(
                    state,
                    parent_id,
                    agent,
                    title,
                    model,
                    disabled_tools,
                    &default_provider_id,
                    &default_model_id,
                )
                .await
            })
        });

    let child_prompt_state = task_state.clone();
    let child_prompt_provider = provider.clone();
    let child_prompt_provider_id = task_provider.clone();
    let child_prompt_model_id = task_model.clone();
    // FEAT-048: foreground `task` runs execute in a detached task so `ctrl+b` can
    // promote them to the background. The awaiting tool call receives the result
    // when the run finishes normally, or `Backgrounded` when promoted; a promoted
    // run injects its completion into the parent itself.
    let prompt_subsession_callback: opencode_tool::PromptSubsessionCallback =
        Arc::new(move |child_id, prompt| {
            let state = child_prompt_state.clone();
            let provider = child_prompt_provider.clone();
            let default_provider_id = child_prompt_provider_id.clone();
            let default_model_id = child_prompt_model_id.clone();
            Box::pin(async move {
                let (parent_id, description) = {
                    let sessions = state.sessions.lock().await;
                    let Some(child) = sessions.get(&child_id) else {
                        return Err(opencode_tool::ToolError::ExecutionError(format!(
                            "Unknown subagent session: {}. Start without task_id first.",
                            child_id
                        )));
                    };
                    let parent_id = child.parent_id.clone().unwrap_or_default();
                    let description = child
                        .metadata
                        .get("subagent_description")
                        .and_then(|value| value.as_str())
                        .unwrap_or("Task")
                        .to_string();
                    (parent_id, description)
                };
                if parent_id.is_empty() {
                    return Err(opencode_tool::ToolError::ExecutionError(format!(
                        "Subagent session {} has no parent session",
                        child_id
                    )));
                }

                let promoted = Arc::new(AtomicBool::new(false));
                let (result_tx, result_rx) = oneshot::channel();
                let (promote_tx, promote_rx) = oneshot::channel();
                TASK_RUNS.lock().await.insert(
                    child_id.clone(),
                    TaskRun {
                        parent_id: parent_id.clone(),
                        promoted: promoted.clone(),
                        promote_tx: Some(promote_tx),
                    },
                );

                let abort = opencode_tool::CancellationToken::new();
                let mut abort_guard = AbortOnDrop::new(abort.clone());

                let run_state = state.clone();
                let run_child_id = child_id.clone();
                let run_parent_id = parent_id.clone();
                let run_provider = provider.clone();
                let run_default_provider_id = default_provider_id.clone();
                let run_default_model_id = default_model_id.clone();
                let run_promoted = promoted.clone();
                tokio::spawn(async move {
                    run_child_task(
                        run_state,
                        run_parent_id,
                        run_child_id,
                        description,
                        prompt,
                        run_provider,
                        run_default_provider_id,
                        run_default_model_id,
                        abort,
                        result_tx,
                        run_promoted,
                    )
                    .await;
                });

                tokio::select! {
                    _ = promote_rx => {
                        abort_guard.disarm();
                        promoted.store(true, Ordering::SeqCst);
                        Ok(opencode_tool::SubsessionPromptOutcome::Backgrounded)
                    }
                    result = result_rx => match result {
                        Ok(Ok(text)) => Ok(opencode_tool::SubsessionPromptOutcome::Completed(text)),
                        Ok(Err(error)) => Err(error),
                        Err(_) => Err(opencode_tool::ToolError::ExecutionError(format!(
                            "Subagent run ended before producing a result: {}",
                            child_id
                        ))),
                    },
                }
            })
        });

    // FEAT-048: explicit `background: true` runner. Always injects the result
    // into the parent when the child finishes.
    let background_subsession_callback: opencode_tool::BackgroundSubsessionCallback = {
        let background_state = task_state.clone();
        let background_provider = provider.clone();
        let background_provider_id = task_provider.clone();
        let background_model_id = task_model.clone();
        Arc::new(move |request| {
            let state = background_state.clone();
            let provider = background_provider.clone();
            let default_provider_id = background_provider_id.clone();
            let default_model_id = background_model_id.clone();
            Box::pin(async move {
                let opencode_tool::BackgroundSubsessionRequest {
                    parent_session_id,
                    child_session_id,
                    agent: _,
                    description,
                    prompt,
                    abort,
                } = request;

                let promoted = Arc::new(AtomicBool::new(true));
                let (result_tx, _result_rx) = oneshot::channel();
                TASK_RUNS.lock().await.insert(
                    child_session_id.clone(),
                    TaskRun {
                        parent_id: parent_session_id.clone(),
                        promoted: promoted.clone(),
                        promote_tx: None,
                    },
                );

                let run_state = state.clone();
                let run_child_id = child_session_id.clone();
                let run_parent_id = parent_session_id.clone();
                let run_provider = provider.clone();
                let run_default_provider_id = default_provider_id.clone();
                let run_default_model_id = default_model_id.clone();
                let run_promoted = promoted.clone();
                tokio::spawn(async move {
                    run_child_task(
                        run_state,
                        run_parent_id,
                        run_child_id,
                        description,
                        prompt,
                        run_provider,
                        run_default_provider_id,
                        run_default_model_id,
                        abort,
                        result_tx,
                        run_promoted,
                    )
                    .await;
                });

                Ok(())
            })
        })
    };

    let session_inspect_callback: opencode_tool::SessionInspectCallback = {
        let inspect_state = task_state.clone();
        let inspect_workspace = session.workspace_identity.clone().or_else(|| {
            opencode_session::Session::canonical_workspace_identity(&session.directory)
        });
        Arc::new(move |request| {
            let state = inspect_state.clone();
            let workspace = inspect_workspace.clone();
            Box::pin(async move { inspect_session_for_tool(&state, workspace, request).await })
        })
    };

    // FEAT-046: registry-driven subagent resolution. The server owns the agent
    // registry, project config, and session chain, so it answers the `task`
    // tool's subagent lookup, subagent-depth check, and model/capability
    // resolution before any child session is created.
    let resolve_subagent_callback: opencode_tool::ResolveSubagentCallback = {
        let resolve_state = task_state.clone();
        let resolve_parent_id = session_id.clone();
        let resolve_directory = session.directory.clone();
        Arc::new(move |name| {
            let state = resolve_state.clone();
            let parent_id = resolve_parent_id.clone();
            let directory = resolve_directory.clone();
            Box::pin(
                async move { resolve_task_subagent(&state, &parent_id, &directory, &name).await },
            )
        })
    };

    // FEAT-048: background subagents are experimental; default off. Enabled by
    // `OPENCODE_EXPERIMENTAL_BACKGROUND_SUBAGENTS=true` or
    // `experimental.background_subagents` in config.
    let workspace_config = load_config(FsPath::new(&session.directory)).ok();
    // FUTURE-PROOFING-018: resolve the continuous performance telemetry switch
    // (config `perfTelemetry.enabled` overridden by `OPENCODE_PERF_TELEMETRY`).
    let perf_enabled = workspace_config
        .as_ref()
        .and_then(|config| config.perf_telemetry.as_ref())
        .and_then(|perf| perf.enabled);
    opencode_util::perf::configure(perf_enabled);
    let experimental_background_subagents = workspace_config
        .as_ref()
        .map(|config| config.experimental_background_subagents())
        .unwrap_or(false);
    let wi_policy = workspace_intelligence_policy(workspace_config.as_ref());
    opencode_scopemux::configure_workspace_map(&session.directory, &wi_policy);

    configure_lsp_for_directory(&state.lsp_registry, FsPath::new(&session.directory)).await;
    let mut prompt_runner_builder = opencode_session::SessionPrompt::new(Arc::new(RwLock::new(
        opencode_session::SessionStateManager::new(),
    )))
    .with_lsp_registry(state.lsp_registry.clone())
    .with_ask_callback(permission_callback)
    .with_ask_question_callback(question_callback)
    .with_create_subsession_callback(create_subsession_callback)
    .with_prompt_subsession_callback(prompt_subsession_callback)
    .with_background_subsession_callback(background_subsession_callback)
    .with_experimental_background_subagents(experimental_background_subagents)
    .with_resolve_subagent_callback(resolve_subagent_callback)
    .with_workspace_intelligence_policy(wi_policy)
    .with_session_inspect_callback(session_inspect_callback);
    if let Some((title_provider, title_model_id)) = resolve_title_model(
        &state,
        provider.id(),
        &session.directory,
        workspace_config
            .as_ref()
            .and_then(|config| config.small_model.as_deref()),
    ) {
        prompt_runner_builder =
            prompt_runner_builder.with_title_model(title_provider, title_model_id);
    }
    let prompt_runner = Arc::new(prompt_runner_builder);
    ACTIVE_PROMPTS
        .write()
        .await
        .insert(session_id.clone(), prompt_runner.clone());
    // FEAT-049: resolve `@agent-name` mentions. `@explore`/`@general` become an
    // `Agent` part that routes the turn to that subagent; mentioning a
    // non-subagent agent fails clearly; other `@` tokens stay as prompt text.
    let (subagent_mentions, non_subagent_mentions) = agent_mention_names(&session.directory);
    let parts = match opencode_session::resolve_prompt_parts(
        &prompt_text,
        FsPath::new(&session.directory),
        &subagent_mentions,
        &non_subagent_mentions,
    )
    .await
    {
        Ok(parts) => parts,
        Err(error) => {
            let assistant = session.add_assistant_message();
            assistant
                .metadata
                .insert("error".to_string(), serde_json::json!(error.to_string()));
            assistant
                .metadata
                .insert("finish_reason".to_string(), serde_json::json!("error"));
            assistant.add_text(error.to_string());
            apply_session_snapshot(&task_state, &session_id, session.clone()).await;
            task_state.broadcast(
                &serde_json::json!({
                    "type": "session.updated",
                    "sessionID": session_id,
                    "source": "prompt.mention_error",
                })
                .to_string(),
            );
            persist_sessions_if_enabled(&task_state).await;
            return;
        }
    };

    // CLI file attachments (and other explicit non-text parts) are appended to
    // the text-derived parts. Text parts are already represented by the resolved
    // prompt text, so only non-text parts are added; file URLs that also arrived
    // via an `@mention` are deduped.
    let mut parts = parts;
    for explicit in explicit_parts {
        if let opencode_session::PartInput::Text { .. } = explicit {
            continue;
        }
        if let opencode_session::PartInput::File { url, .. } = &explicit {
            let already_present = parts.iter().any(|existing| {
                matches!(existing, opencode_session::PartInput::File { url: existing_url, .. } if existing_url == url)
            });
            if already_present {
                continue;
            }
        }
        parts.push(explicit);
    }

    let input = opencode_session::PromptInput {
        session_id: session_id.clone(),
        message_id: Some(pending_message_id.clone()),
        model: Some(opencode_session::prompt::ModelRef {
            provider_id: task_provider.clone(),
            model_id: task_model.clone(),
        }),
        agent: Some(resolved.agent_name.clone()),
        no_reply: false,
        system: None,
        variant: task_variant.clone(),
        parts,
        tools: None,
    };

    let handoff_state = task_state.clone();
    let handoff_session = session_id.clone();
    let handoff_directory = session.directory.clone();
    let handoff_provider = task_provider.clone();
    let handoff_model = task_model.clone();
    let handoff_variant = task_variant.clone();
    let handoff_agent = task_agent.clone();
    let queue_handoff: opencode_session::QueueHandoff = Arc::new(move || {
        let state = handoff_state.clone();
        let session_id = handoff_session.clone();
        let directory = handoff_directory.clone();
        let provider_id = handoff_provider.clone();
        let model_id = handoff_model.clone();
        let variant = handoff_variant.clone();
        let agent = handoff_agent.clone();
        Box::pin(async move {
            take_queued_prompt_for_steering(
                state,
                session_id,
                directory,
                provider_id,
                model_id,
                variant,
                agent,
            )
            .await
        })
    });

    if let Err(error) = prompt_runner
        .prompt_with_update_hook_and_handoff(
            input,
            &mut session,
            provider,
            Some(resolved.system_prompt.clone()),
            resolved.dynamic_context.clone(),
            resolved.tools.clone(),
            resolved.params.clone(),
            Some(update_hook),
            Some(queue_handoff),
        )
        .await
    {
        tracing::error!(
            session_id = %session_id,
            provider_id = %task_provider,
            model_id = %task_model,
            %error,
            "session prompt failed"
        );
        let assistant = session.add_assistant_message();
        assistant
            .metadata
            .insert("error".to_string(), serde_json::json!(error.to_string()));
        assistant
            .metadata
            .insert("finish_reason".to_string(), serde_json::json!("error"));
        assistant.metadata.insert(
            "model_provider".to_string(),
            serde_json::json!(&task_provider),
        );
        assistant
            .metadata
            .insert("model_id".to_string(), serde_json::json!(&task_model));
        if let Some(agent) = task_agent.as_deref() {
            assistant
                .metadata
                .insert("agent".to_string(), serde_json::json!(agent));
        }
        assistant.add_text(format!("Provider error: {}", error));
    }
    // FEAT-110: surface which provider failed and which one continued the run.
    if let Some(handle) = &fallback_switch {
        if let Some(switch) = handle.lock().unwrap().clone() {
            tracing::warn!(
                session_id = %session_id,
                from_provider = %switch.from_provider,
                from_model = %switch.from_model,
                to_provider = %switch.to_provider,
                to_model = %switch.to_model,
                reason = %switch.reason,
                "provider fallback used"
            );
            session.metadata.insert(
                "last_fallback".to_string(),
                serde_json::json!({
                    "from_provider": switch.from_provider,
                    "from_model": switch.from_model,
                    "to_provider": switch.to_provider,
                    "to_model": switch.to_model,
                    "reason": switch.reason,
                }),
            );
            task_state.broadcast(
                &serde_json::json!({
                    "type": "session.fallback",
                    "sessionID": session_id,
                    "fromProvider": switch.from_provider,
                    "fromModel": switch.from_model,
                    "toProvider": switch.to_provider,
                    "toModel": switch.to_model,
                    "reason": switch.reason,
                })
                .to_string(),
            );
        }
    }
    {
        let mut active_prompts = ACTIVE_PROMPTS.write().await;
        if active_prompts
            .get(&session_id)
            .is_some_and(|active| Arc::ptr_eq(active, &prompt_runner))
        {
            active_prompts.remove(&session_id);
        }
    }
    let _ = update_task.await;

    apply_session_snapshot(&task_state, &session_id, session).await;
    task_state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": session_id,
            "source": "prompt.final",
        })
        .to_string(),
    );
    persist_sessions_if_enabled(&task_state).await;
}

async fn abort_prompt(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    abort_active_session_prompt(state, id).await
}

/// FEAT-105: controlled force-close for an active root TUI session.
///
/// Cancels any active run/queued prompts through the existing abort path,
/// broadcasts `tui.exit` for the exact session so the owning TUI takes its
/// normal Ctrl-D exit path, and arms a bounded fallback server shutdown in case
/// the TUI misses the event. Persisted session data is never deleted.
async fn close_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    {
        let sessions = state.sessions.lock().await;
        let Some(session) = sessions.get(&id) else {
            return Err(ApiError::SessionNotFound(id));
        };
        if session.parent_id.is_some() {
            return Err(ApiError::BadRequest(
                "Only root sessions can be closed".to_string(),
            ));
        }
    }

    let first_request = {
        let mut closing = state.tui_close_sessions.lock().await;
        closing.insert(id.clone())
    };

    if let Err(error) = abort_active_session_prompt(state.clone(), id.clone()).await {
        if first_request {
            state.tui_close_sessions.lock().await.remove(&id);
        }
        return Err(error);
    }

    if first_request {
        state.broadcast(
            &serde_json::json!({
                "type": "tui.exit",
                "sessionID": id,
            })
            .to_string(),
        );

        let grace = state.resolve_tui_close_grace().await;
        let fallback_state = state.clone();
        let fallback_session_id = id.clone();
        tokio::spawn(async move {
            let mut cancel = fallback_state.tui_close_cancel.subscribe();
            tokio::select! {
                _ = tokio::time::sleep(grace) => {}
                _ = cancel.wait_for(|cancelled| *cancelled) => return,
            }
            tracing::warn!(
                session_id = %fallback_session_id,
                "tui.exit was not honored within the close grace; forcing server shutdown"
            );
            shutdown_plugins().await;
            let hook = fallback_state.tui_close_shutdown_hook.lock().await.clone();
            if let Some(hook) = hook {
                hook();
            }
        });
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "closing": true,
        "session_id": id,
    })))
}

/// FEAT-048: promote a running foreground `task` subagent of `id` to the
/// background (`ctrl+b`). Returns `{ "promoted": bool }`; `false` when no
/// promotable foreground task is running for that session.
async fn promote_session_background(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    {
        let sessions = state.sessions.lock().await;
        if sessions.get(&id).is_none() {
            return Err(ApiError::SessionNotFound(id));
        }
    }

    let promoted = {
        let mut runs = TASK_RUNS.lock().await;
        let target = runs
            .iter_mut()
            .find(|(_, run)| run.parent_id == id && run.promote_tx.is_some());
        match target {
            Some((_, run)) => {
                if let Some(sender) = run.promote_tx.take() {
                    run.promoted.store(true, Ordering::SeqCst);
                    let _ = sender.send(());
                    true
                } else {
                    false
                }
            }
            None => false,
        }
    };

    if promoted {
        state.broadcast(
            &serde_json::json!({
                "type": "task.background",
                "sessionID": id,
            })
            .to_string(),
        );
    }

    Ok(Json(serde_json::json!({ "promoted": promoted })))
}

async fn abort_active_session_prompt(
    state: Arc<ServerState>,
    id: String,
) -> Result<Json<serde_json::Value>> {
    {
        let sessions = state.sessions.lock().await;
        if sessions.get(&id).is_none() {
            return Err(ApiError::SessionNotFound(id));
        }
    }

    let prompt_runner = ACTIVE_PROMPTS.read().await.get(&id).cloned();
    // BUG-057: stop means stop completely. Under one queue lock, mark the
    // drain as stopping (so it cannot pop another prompt while the abort grace
    // elapses), capture the active run token, and drain every waiting queued
    // prompt. Doing this before cancelling the active run closes the race where
    // cooperative cancellation finishes the run and the drain immediately
    // starts the queued follow-up ("interrupted" yet still thinking).
    let (run_cancel, cleared_queued, had_active_queue) = {
        let mut queues = SESSION_QUEUES.lock().await;
        match queues.get_mut(&id) {
            Some(queue) => {
                let removed: Vec<String> = queue
                    .pending
                    .drain(..)
                    .map(|pending| pending.message_id)
                    .collect();
                let cancel = queue.run_cancel.clone();
                let active = queue.active;
                if active || cancel.is_some() || !removed.is_empty() {
                    queue.stopping = true;
                }
                (cancel, removed, active)
            }
            None => (None, Vec::new(), false),
        }
    };
    let had_run_token = run_cancel.is_some();

    if !cleared_queued.is_empty() {
        {
            let mut sessions = state.sessions.lock().await;
            if let Some(session) = sessions.get_mut(&id) {
                for message_id in &cleared_queued {
                    session.remove_message(message_id);
                }
                session.touch();
            }
        }
        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": id,
                "source": "prompt.abort_cleared_queue",
            })
            .to_string(),
        );
    }

    let active_cancelled = if let Some(prompt_runner) = prompt_runner {
        prompt_runner.cancel(&id).await;
        // The prompt token is the cooperative path: tools observe it and a bash
        // tool kills its process tree from that branch. Give that unwinding a
        // moment before the hard cancel below drops the run future; otherwise a
        // spawned child process can outlive the interrupt and keep mutating
        // files (BUG-064).
        tokio::time::sleep(ABORT_HARD_CANCEL_GRACE).await;
        true
    } else {
        false
    };

    // Also cancel the run-scoped token that `drain_session_queue` selects on, so
    // a run parked on an await that ignores the prompt token is dropped and
    // finalized rather than left wedged (BUG-043).
    if let Some(cancel) = run_cancel {
        cancel.cancel();
    }

    // A pending question blocks inside its tool call, where the prompt loop does
    // not observe the cancel token. Resolve those waiters explicitly so abort
    // unblocks the session instead of leaving it wedged on the question.
    reject_pending_questions_for_session(&state, &id).await;

    if !cleared_queued.is_empty() {
        debug_assert_queue_invariant(&state, &id).await;
        let persist_state = state.clone();
        tokio::spawn(async move {
            persist_sessions_if_enabled(&persist_state).await;
        });
    }

    if !had_active_queue && !active_cancelled && !had_run_token && !cleared_queued.is_empty() {
        set_session_run_status(&state, &id, SessionRunStatus::Idle).await;
    }

    let aborted =
        active_cancelled || had_run_token || had_active_queue || !cleared_queued.is_empty();
    Ok(Json(serde_json::json!({
        "aborted": aborted,
        "cleared_queued": cleared_queued.len(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct CancelQueuedPromptRequest {
    pub message_id: String,
}

/// Explicitly cancel one waiting (accepted-but-not-active) prompt. Removes the
/// prompt from the queue and deletes its materialized user message.
async fn cancel_queued_prompt(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<CancelQueuedPromptRequest>,
) -> Result<Json<serde_json::Value>> {
    {
        let sessions = state.sessions.lock().await;
        if sessions.get(&id).is_none() {
            return Err(ApiError::SessionNotFound(id));
        }
    }

    let removed = {
        let mut queues = SESSION_QUEUES.lock().await;
        match queues.get_mut(&id) {
            Some(queue) => match queue
                .pending
                .iter()
                .position(|pending| pending.message_id == req.message_id)
            {
                Some(position) => {
                    queue.pending.remove(position);
                    true
                }
                None => false,
            },
            None => false,
        }
    };

    if removed {
        {
            let mut sessions = state.sessions.lock().await;
            if let Some(session) = sessions.get_mut(&id) {
                session.remove_message(&req.message_id);
            }
        }
        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": id,
                "source": "prompt.cancelled",
            })
            .to_string(),
        );
        // Removing the last waiting prompt must not leave `queued` status behind
        // while the active run continues (SM-6 / BUG-079 fix-plan item 4).
        let status = {
            let queues = SESSION_QUEUES.lock().await;
            queues.get(&id).map(|queue| {
                // When the drain is active without a run token, the head of
                // `pending` is the prompt the drain is about to pop (not a
                // waiting prompt). Exclude it so cancelling the last genuinely
                // waiting prompt returns to `busy` instead of lying `queued`.
                let waiting = if queue.active && queue.run_cancel.is_none() {
                    queue.pending.len().saturating_sub(1)
                } else {
                    queue.pending.len()
                };
                if waiting == 0 {
                    if queue.active || queue.run_cancel.is_some() {
                        SessionRunStatus::Busy
                    } else {
                        SessionRunStatus::Idle
                    }
                } else {
                    SessionRunStatus::Queued {
                        position: 1,
                        depth: waiting,
                    }
                }
            })
        };
        if let Some(status) = status {
            set_session_run_status(&state, &id, status).await;
        }
        debug_assert_queue_invariant(&state, &id).await;
        persist_sessions_if_enabled(&state).await;
    }

    Ok(Json(serde_json::json!({ "cancelled": removed })))
}

async fn abort_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    abort_active_session_prompt(state, id).await
}

#[derive(Debug, Deserialize)]
pub struct UpdateSessionTimeRequest {
    pub archived: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSessionRequest {
    pub title: Option<String>,
    pub time: Option<UpdateSessionTimeRequest>,
}

async fn update_session(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<UpdateSessionRequest>,
) -> Result<Json<SessionInfo>> {
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;

    if let Some(title) = req.title {
        session.set_title(title);
        session.mark_title_user_owned();
    }
    if let Some(time) = req.time {
        if let Some(archived) = time.archived {
            session.set_archived(Some(archived));
        }
    }
    let info = session_to_info(session);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;
    Ok(Json(info))
}

async fn get_message(
    State(state): State<Arc<ServerState>>,
    Path((session_id, msg_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let sessions = state.sessions.lock().await;
    let session = sessions
        .get(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    let message = session
        .get_message(&msg_id)
        .ok_or_else(|| ApiError::NotFound(format!("Message not found: {}", msg_id)))?;

    let info = serde_json::json!({
        "id": message.id,
        "sessionID": session_id,
        "role": message_role_name(&message.role),
        "createdAt": message.created_at.timestamp_millis(),
    });
    Ok(Json(serde_json::json!({
        "info": info,
        "parts": message.parts.clone(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct UpdatePartRequest {
    pub part: serde_json::Value,
}

async fn update_part(
    State(state): State<Arc<ServerState>>,
    Path((session_id, msg_id, part_id)): Path<(String, String, String)>,
    Json(req): Json<UpdatePartRequest>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&session_id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&session_id)
        .ok_or_else(|| ApiError::SessionNotFound(session_id.clone()))?;
    let message = session
        .get_message_mut(&msg_id)
        .ok_or_else(|| ApiError::NotFound(format!("Message not found: {}", msg_id)))?;

    let mut part: opencode_session::MessagePart = serde_json::from_value(req.part)
        .map_err(|e| ApiError::BadRequest(format!("Invalid part payload: {}", e)))?;
    if part.id != part_id {
        return Err(ApiError::BadRequest(format!(
            "Part id mismatch: body has {}, path has {}",
            part.id, part_id
        )));
    }
    part.message_id = Some(msg_id.clone());

    let updated_part = {
        let target = message
            .parts
            .iter_mut()
            .find(|existing| existing.id == part_id)
            .ok_or_else(|| ApiError::NotFound(format!("Part not found: {}", part_id)))?;
        *target = part.clone();
        target.clone()
    };
    session.touch();
    drop(sessions);
    persist_sessions_if_enabled(&state).await;

    Ok(Json(serde_json::json!({
        "updated": true,
        "part": updated_part,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ExecuteShellRequest {
    pub command: String,
    pub workdir: Option<String>,
}

async fn execute_shell(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<ExecuteShellRequest>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    session.add_user_message(format!("$ {}", req.command));
    let assistant = session.add_assistant_message();
    assistant.add_text(format!("Shell command queued: {}", req.command));
    let assistant_id = assistant.id.clone();
    drop(sessions);
    persist_sessions_if_enabled(&state).await;

    Ok(Json(serde_json::json!({
        "executed": true,
        "command": req.command,
        "workdir": req.workdir,
        "message_id": assistant_id,
    })))
}

#[derive(Debug, Deserialize)]
pub struct TextPartInput {
    #[serde(rename = "type")]
    pub part_type: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PromptAsyncRequest {
    pub message: Option<String>,
    pub parts: Option<Vec<TextPartInput>>,
    pub model: Option<serde_json::Value>,
}

fn text_from_parts(parts: &[TextPartInput]) -> String {
    parts
        .iter()
        .filter_map(|p| {
            if p.part_type.as_deref() == Some("text") {
                p.text.as_deref()
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

async fn prompt_async(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<PromptAsyncRequest>,
) -> Result<Json<serde_json::Value>> {
    let prompt_text = req
        .message
        .clone()
        .or_else(|| {
            req.parts
                .as_ref()
                .map(|p| text_from_parts(p))
                .filter(|text| !text.is_empty())
        })
        .unwrap_or_default();

    if prompt_text.trim().is_empty() {
        return Err(ApiError::BadRequest("Prompt text is required".to_string()));
    }

    {
        let sessions = state.sessions.lock().await;
        if sessions.get(&id).is_none() {
            return Err(ApiError::SessionNotFound(id));
        }
    }

    // `prompt_async` is an alias of the canonical queued path: it enqueues real
    // execution and never reports `queued` without running. The old
    // message-append stub is gone.
    let config = CONFIG_STATE.read().await;
    let (provider, provider_id, model_id) =
        resolve_provider_and_model(&state, None, config.model.as_deref(), None).await?;
    drop(config);

    let accepted = accept_prompt(
        &state,
        &id,
        prompt_text,
        provider,
        provider_id.clone(),
        model_id.clone(),
        None,
        None,
    )
    .await?;

    Ok(Json(acceptance_response(
        &accepted,
        &provider_id,
        &model_id,
        None,
    )))
}

#[derive(Debug, Deserialize)]
pub struct InitSessionRequest {
    pub force: Option<bool>,
}

async fn init_session(
    Path(_id): Path<String>,
    Json(_req): Json<InitSessionRequest>,
) -> Result<Json<serde_json::Value>> {
    Ok(Json(
        serde_json::json!({ "initialized": true, "message": "Session initialized successfully" }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct SummarizeSessionRequest {
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
}

async fn summarize_session(
    Path(_id): Path<String>,
    Json(_req): Json<SummarizeSessionRequest>,
) -> Result<Json<serde_json::Value>> {
    Ok(Json(
        serde_json::json!({ "summarized": true, "message": "Session summarized successfully" }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ExecuteCommandRequest {
    pub command: String,
    pub arguments: Option<String>,
    pub model: Option<String>,
    pub agent: Option<String>,
}

async fn execute_command(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<ExecuteCommandRequest>,
) -> Result<Json<serde_json::Value>> {
    state
        .ensure_session_loaded(&id)
        .await
        .map_err(|err| ApiError::InternalError(err.to_string()))?;
    let mut sessions = state.sessions.lock().await;
    let session = sessions
        .get_mut(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id.clone()))?;
    let text = req
        .arguments
        .as_deref()
        .map(|args| format!("/{cmd} {args}", cmd = req.command))
        .unwrap_or_else(|| format!("/{}", req.command));
    session.add_user_message(text);
    let assistant = session.add_assistant_message();
    assistant.add_text(format!("Command queued: {}", req.command));
    let assistant_id = assistant.id.clone();
    let arguments = req
        .arguments
        .as_deref()
        .map(|value| {
            value
                .split_whitespace()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    sessions.publish_command_executed(&req.command, &id, arguments, &assistant_id);
    drop(sessions);
    persist_sessions_if_enabled(&state).await;

    Ok(Json(serde_json::json!({
        "executed": true,
        "command": req.command,
        "arguments": req.arguments,
        "model": req.model,
        "agent": req.agent,
        "message_id": assistant_id,
    })))
}

async fn get_session_diff(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<FileDiffInfo>>> {
    let sessions = state.sessions.lock().await;
    let session = sessions
        .get(&id)
        .ok_or_else(|| ApiError::SessionNotFound(id))?;
    let diffs = session
        .summary
        .as_ref()
        .and_then(|summary| summary.diffs.as_ref())
        .map(|items| {
            items
                .iter()
                .map(|diff| FileDiffInfo {
                    path: diff.path.clone(),
                    additions: diff.additions,
                    deletions: diff.deletions,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(Json(diffs))
}

#[derive(Debug, Serialize)]
pub struct FileDiffInfo {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
}

fn provider_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_providers))
        .route("/auth", get(get_provider_auth))
        .route("/{id}/oauth/authorize", post(oauth_authorize))
        .route("/{id}/oauth/callback", post(oauth_callback))
}

#[derive(Debug, Serialize)]
pub struct ProviderListResponse {
    pub all: Vec<ProviderInfo>,
    #[serde(rename = "default")]
    pub default_model: HashMap<String, String>,
    pub connected: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub models: Vec<ModelInfo>,
}

#[derive(Debug, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
}

static MODEL_VARIANT_LOOKUP: OnceCell<HashMap<String, HashMap<String, Vec<String>>>> =
    OnceCell::const_new();

async fn load_models_dev_data() -> ModelsData {
    let cache_path = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("opencode")
        .join("models.json");

    if let Ok(content) = tokio::fs::read_to_string(&cache_path).await {
        if let Ok(parsed) = serde_json::from_str::<ModelsData>(&content) {
            return parsed;
        }
    }

    let registry = ModelsRegistry::default();
    match tokio::time::timeout(Duration::from_secs(2), registry.get()).await {
        Ok(data) => data,
        Err(_) => HashMap::new(),
    }
}

fn build_model_variant_lookup(data: ModelsData) -> HashMap<String, HashMap<String, Vec<String>>> {
    data.into_iter()
        .map(|(provider_id, provider)| {
            let model_map = provider
                .models
                .into_iter()
                .map(|(model_id, model)| {
                    let mut variants = model
                        .variants
                        .as_ref()
                        .map(|items| items.keys().cloned().collect::<Vec<_>>())
                        .unwrap_or_default();
                    if variants.is_empty() {
                        variants = synthetic_variant_names(&provider_id, &model);
                    }
                    variants.sort();
                    (model_id, variants)
                })
                .collect::<HashMap<_, _>>();
            (provider_id, model_map)
        })
        .collect()
}

fn synthetic_variant_names(provider_id: &str, model: &ModelsDevInfo) -> Vec<String> {
    if !model.reasoning {
        return Vec::new();
    }

    let provider = provider_id.to_ascii_lowercase();
    let model_id = model.id.to_ascii_lowercase();

    // The direct DeepSeek API advertises effort `low`/`high`/`max` (default
    // `high`) on both current models. The OpenCode gateways forward those
    // DeepSeek models, so they keep the DeepSeek policy; DeepSeek models routed
    // through any other provider keep that provider's policy. Names come from
    // the canonical DeepSeek catalog, not a local copy.
    if provider == "deepseek" || (provider.starts_with("opencode") && model_id.contains("deepseek"))
    {
        return opencode_provider::deepseek::DEEPSEEK_REASONING_EFFORTS
            .iter()
            .map(|effort| (*effort).to_string())
            .collect();
    }

    let is_anthropic = provider.contains("anthropic") || model_id.contains("claude");
    if is_anthropic {
        return vec!["high".to_string(), "max".to_string()];
    }

    let is_google =
        provider.contains("google") || provider.contains("vertex") || model_id.contains("gemini");
    if is_google {
        return vec!["high".to_string(), "max".to_string()];
    }

    vec!["low".to_string(), "medium".to_string(), "high".to_string()]
}

fn max_tokens_for_variant(default_max_tokens: u64, variant: Option<&str>) -> u64 {
    match variant.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if v == "none" || v == "minimal" => 1024,
        Some(v) if v == "low" => 2048,
        Some(v) if v == "medium" => 4096,
        Some(v) if v == "high" => 8192,
        Some(v) if v == "max" || v == "xhigh" => 16384,
        _ => default_max_tokens,
    }
}

async fn get_model_variant_lookup() -> &'static HashMap<String, HashMap<String, Vec<String>>> {
    MODEL_VARIANT_LOOKUP
        .get_or_init(|| async {
            let data = load_models_dev_data().await;
            build_model_variant_lookup(data)
        })
        .await
}

fn variants_for_model(
    lookup: &HashMap<String, HashMap<String, Vec<String>>>,
    provider_id: &str,
    model_id: &str,
) -> Vec<String> {
    lookup
        .get(provider_id)
        .and_then(|models| models.get(model_id))
        .cloned()
        .unwrap_or_default()
}

fn is_v1_catalog_provider(provider_id: &str) -> bool {
    if opencode_provider::is_provider_temporarily_hidden(provider_id) {
        return false;
    }
    matches!(
        provider_id,
        "ollama"
            | "openai"
            | "opencode-go"
            | "anthropic"
            | "deepseek"
            | "openrouter"
            | "novita-ai"
            | "sail"
    )
}

#[cfg(test)]
mod provider_catalog_tests {
    use super::is_v1_catalog_provider;

    #[test]
    fn product_default_provider_is_selectable() {
        assert!(is_v1_catalog_provider("opencode-go"));
    }

    #[test]
    fn sail_provider_is_selectable() {
        assert!(is_v1_catalog_provider("sail"));
    }

    #[test]
    fn temporarily_hidden_provider_is_not_selectable() {
        assert!(!is_v1_catalog_provider("openrouter"));
    }
}

async fn list_providers(State(state): State<Arc<ServerState>>) -> Json<ProviderListResponse> {
    let variant_lookup = get_model_variant_lookup().await;
    let models = state.providers.read().unwrap().list_models();
    let mut provider_map: HashMap<String, Vec<ModelInfo>> = HashMap::new();
    for m in models {
        let provider_id = m.provider.clone();
        if !is_v1_catalog_provider(&provider_id) {
            continue;
        }
        let model_id = m.id.clone();
        let variants = variants_for_model(variant_lookup, &provider_id, &model_id);
        provider_map
            .entry(provider_id.clone())
            .or_default()
            .push(ModelInfo {
                id: model_id,
                name: m.name,
                provider: provider_id,
                variants,
            });
    }
    let all: Vec<ProviderInfo> = provider_map
        .into_iter()
        .map(|(id, models)| ProviderInfo {
            id: id.clone(),
            name: id,
            models,
        })
        .collect();
    let connected: Vec<String> = all.iter().map(|p| p.id.clone()).collect();
    let default_model: HashMap<String, String> = all
        .iter()
        .filter_map(|p| p.models.first().map(|m| (p.id.clone(), m.id.clone())))
        .collect();
    Json(ProviderListResponse {
        all,
        default_model,
        connected,
    })
}

#[derive(Debug, Serialize)]
pub struct AuthMethodInfo {
    pub index: usize,
    #[serde(rename = "type")]
    pub method_type: String,
    pub name: String,
    pub description: String,
}

async fn get_provider_auth(
    State(_state): State<Arc<ServerState>>,
) -> Json<HashMap<String, Vec<AuthMethodInfo>>> {
    let Some(loader) = get_plugin_loader() else {
        return Json(HashMap::new());
    };
    let methods = ProviderAuth::methods(loader).await;
    let result = methods
        .into_iter()
        .map(|(provider, values)| {
            let mapped = values
                .into_iter()
                .enumerate()
                .map(|(index, method)| AuthMethodInfo {
                    index,
                    method_type: method.method_type.clone(),
                    name: method.label,
                    description: method.method_type,
                })
                .collect::<Vec<_>>();
            (provider, mapped)
        })
        .collect::<HashMap<_, _>>();
    Json(result)
}

#[derive(Debug, Deserialize)]
pub struct OAuthAuthorizeRequest {
    pub method: usize,
}

#[derive(Debug, Serialize)]
pub struct OAuthAuthorizeResponse {
    pub url: String,
    #[serde(rename = "method")]
    pub method_type: String,
    pub instructions: String,
}

async fn oauth_authorize(
    State(_state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<OAuthAuthorizeRequest>,
) -> Result<Json<OAuthAuthorizeResponse>> {
    let loader = get_plugin_loader()
        .ok_or_else(|| ApiError::NotFound("no plugin loader initialized".to_string()))?;
    let authorization = ProviderAuth::authorize(loader, &id, req.method, None)
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(OAuthAuthorizeResponse {
        url: authorization.url,
        method_type: match authorization.method {
            AuthMethodType::Auto => "auto".to_string(),
            AuthMethodType::Code => "code".to_string(),
        },
        instructions: authorization.instructions,
    }))
}

#[derive(Debug, Deserialize)]
pub struct OAuthCallbackRequest {
    pub method: usize,
    pub code: Option<String>,
}

async fn oauth_callback(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<OAuthCallbackRequest>,
) -> Result<Json<bool>> {
    let loader = get_plugin_loader()
        .ok_or_else(|| ApiError::NotFound("no plugin loader initialized".to_string()))?;
    ProviderAuth::new(state.auth_manager.clone())
        .callback(loader, &id, req.code.as_deref())
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    // Refresh auth loader state after callback and apply custom-fetch proxy changes immediately.
    if let Some(bridge) = loader.auth_bridge(&id).await {
        let stored_auth = state
            .auth_manager
            .get(&id)
            .await
            .and_then(|auth| serde_json::to_value(auth).ok());
        match bridge.load(stored_auth).await {
            Ok(load_result) => {
                crate::server::sync_custom_fetch_proxy(&id, bridge, load_result.has_custom_fetch);
            }
            Err(error) => {
                crate::server::sync_custom_fetch_proxy(&id, bridge, false);
                tracing::warn!(
                    provider = %id,
                    %error,
                    "failed to refresh plugin auth loader after oauth callback"
                );
            }
        }
    }

    state
        .refresh_providers()
        .await
        .map_err(|e| ApiError::InternalError(e.to_string()))?;

    Ok(Json(true))
}

fn config_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(get_config).patch(patch_config))
        .route("/providers", get(get_config_providers))
        .route(
            "/model",
            patch(set_model_selection).delete(reset_model_selection),
        )
        .route("/model-hierarchy", patch(set_model_hierarchy))
}

fn validate_and_filter_model_hierarchy(
    config: &AppConfig,
    providers: &opencode_provider::ProviderRegistry,
    model: &str,
    fallback_models: &[String],
) -> std::result::Result<(String, Vec<String>, Vec<String>), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("Model hierarchy requires a selected model".to_string());
    }
    if fallback_models.len() > opencode_provider::MAX_FALLBACKS {
        return Err(format!(
            "At most {} fallback models are allowed",
            opencode_provider::MAX_FALLBACKS
        ));
    }
    let mut seen = std::collections::HashSet::new();
    seen.insert(model.to_string());
    for fallback in fallback_models {
        let fallback = fallback.trim();
        if fallback.is_empty() {
            return Err("Fallback model cannot be empty".to_string());
        }
        if !seen.insert(fallback.to_string()) {
            return Err(format!(
                "Duplicate model in fallback hierarchy: '{fallback}'"
            ));
        }
    }

    let check_available = |model_ref: &str| -> std::result::Result<(), String> {
        let (provider_id, model_id) = providers
            .parse_model_string(model_ref)
            .ok_or_else(|| format!("Invalid model reference '{model_ref}'"))?;
        if config
            .disabled_providers
            .iter()
            .any(|id| id == &provider_id)
        {
            return Err(format!(
                "Provider '{provider_id}' is excluded by `disabled_providers` config"
            ));
        }
        let provider = providers
            .get_provider(&provider_id)
            .map_err(|_| format!("Provider '{provider_id}' is unavailable"))?;
        if provider.get_model(&model_id).is_none() {
            return Err(format!(
                "Model '{model_id}' is unavailable for provider '{provider_id}'"
            ));
        }
        Ok(())
    };

    check_available(model)?;
    let mut kept = Vec::new();
    let mut warnings = Vec::new();
    for fallback in fallback_models {
        let fallback = fallback.trim();
        match check_available(fallback) {
            Ok(()) => kept.push(fallback.to_string()),
            Err(reason) => warnings.push(format!("Skipped fallback '{fallback}': {reason}")),
        }
    }
    Ok((model.to_string(), kept, warnings))
}

#[derive(Debug, Deserialize)]
struct SetModelHierarchyRequest {
    model: String,
    #[serde(default)]
    fallback_models: Vec<String>,
}

/// Persist the selected model + up to two fallbacks (FEAT-111). Duplicates and
/// over-limit chains are rejected; excluded/unavailable fallbacks are skipped
/// and returned as warnings. The selected model itself must be available.
async fn set_model_hierarchy(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<SetModelHierarchyRequest>,
) -> Result<Json<serde_json::Value>> {
    let cwd = current_project_dir()?;
    let config = load_config(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))?;
    let (model, fallback_models, warnings) = {
        let providers = state.providers.read().unwrap();
        validate_and_filter_model_hierarchy(
            &config,
            &providers,
            &request.model,
            &request.fallback_models,
        )
        .map_err(ApiError::BadRequest)?
    };
    let path = save_model_hierarchy(&cwd, &model, &fallback_models)
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    let updated = load_config(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))?;
    *CONFIG_STATE.write().await = updated.clone();
    state
        .refresh_providers()
        .await
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    state.broadcast(
        &serde_json::json!({
            "type": "config.updated",
        })
        .to_string(),
    );
    let mut effective_chain = vec![model.clone()];
    effective_chain.extend(fallback_models.iter().cloned());
    Ok(Json(serde_json::json!({
        "saved": true,
        "model": model,
        "fallback_models": fallback_models,
        "warnings": warnings,
        "path": path.to_string_lossy(),
        "effective_chain": effective_chain,
    })))
}

static CONFIG_STATE: Lazy<RwLock<AppConfig>> = Lazy::new(|| RwLock::new(AppConfig::default()));

async fn get_config(State(_state): State<Arc<ServerState>>) -> Result<Json<AppConfig>> {
    let config = load_runtime_config_from_disk()?;
    *CONFIG_STATE.write().await = config.clone();
    Ok(Json(config))
}

async fn patch_config(
    State(state): State<Arc<ServerState>>,
    Json(patch): Json<AppConfig>,
) -> Result<Json<AppConfig>> {
    let cwd = current_project_dir()?;
    update_config(&cwd, &patch).map_err(|error| ApiError::InternalError(error.to_string()))?;
    let updated = load_config(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))?;
    *CONFIG_STATE.write().await = updated.clone();
    state
        .refresh_providers()
        .await
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    state.broadcast(
        &serde_json::json!({
            "type": "config.updated",
        })
        .to_string(),
    );
    Ok(Json(updated))
}

#[derive(Debug, Deserialize)]
struct SetModelRequest {
    model: String,
}

/// Writes the explicit workspace default model to the tracked `opencode.jsonc`.
async fn set_model_selection(
    State(state): State<Arc<ServerState>>,
    Json(request): Json<SetModelRequest>,
) -> Result<Json<serde_json::Value>> {
    let cwd = current_project_dir()?;
    let path = set_project_model_selection(&cwd, &request.model)
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    let updated = load_config(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))?;
    *CONFIG_STATE.write().await = updated.clone();
    state
        .refresh_providers()
        .await
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    state.broadcast(
        &serde_json::json!({
            "type": "config.updated",
        })
        .to_string(),
    );
    Ok(Json(serde_json::json!({
        "updated": true,
        "model": request.model,
        "path": path.to_string_lossy(),
    })))
}

/// Clears the tracked workspace default model pin from `opencode.jsonc` so the
/// product default (or the next config source) becomes effective again.
async fn reset_model_selection(
    State(state): State<Arc<ServerState>>,
) -> Result<Json<serde_json::Value>> {
    let cwd = current_project_dir()?;
    let path = reset_project_model_selection(&cwd)
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    let updated = load_config(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))?;
    *CONFIG_STATE.write().await = updated.clone();
    state
        .refresh_providers()
        .await
        .map_err(|error| ApiError::InternalError(error.to_string()))?;
    state.broadcast(
        &serde_json::json!({
            "type": "config.updated",
        })
        .to_string(),
    );
    Ok(Json(serde_json::json!({
        "reset": path.is_some(),
        "path": path.map(|value| value.to_string_lossy().to_string()),
    })))
}

#[derive(Debug, Serialize)]
pub struct ConfigProvidersResponse {
    pub providers: Vec<ProviderInfo>,
    #[serde(rename = "default")]
    pub default_model: HashMap<String, String>,
    pub setup: ProviderSetupInfo,
}

async fn get_config_providers(
    State(state): State<Arc<ServerState>>,
) -> Json<ConfigProvidersResponse> {
    let (config, model_source) = load_runtime_config_with_source().unwrap_or_default();
    let variant_lookup = get_model_variant_lookup().await;
    let models = state.providers.read().unwrap().list_models();
    let mut provider_map: HashMap<String, Vec<ModelInfo>> = HashMap::new();
    for m in models {
        let provider_id = m.provider.clone();
        if !is_v1_catalog_provider(&provider_id) {
            continue;
        }
        let model_id = m.id.clone();
        let variants = variants_for_model(variant_lookup, &provider_id, &model_id);
        provider_map
            .entry(provider_id.clone())
            .or_default()
            .push(ModelInfo {
                id: model_id,
                name: m.name,
                provider: provider_id,
                variants,
            });
    }
    let providers: Vec<ProviderInfo> = provider_map
        .into_iter()
        .map(|(id, models)| ProviderInfo {
            id: id.clone(),
            name: id,
            models,
        })
        .collect();
    let default_model: HashMap<String, String> = providers
        .iter()
        .filter_map(|p| p.models.first().map(|m| (p.id.clone(), m.id.clone())))
        .collect();
    Json(ConfigProvidersResponse {
        providers,
        default_model,
        setup: effective_provider_setup(&state, &config, model_source.as_deref()).await,
    })
}

fn mcp_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(get_mcp_status).post(add_mcp_server))
        .route("/{name}/auth", post(start_mcp_auth).delete(remove_mcp_auth))
        .route("/{name}/auth/callback", post(mcp_auth_callback))
        .route("/{name}/auth/authenticate", post(mcp_authenticate))
        .route("/{name}/connect", post(connect_mcp))
        .route("/{name}/disconnect", post(disconnect_mcp))
        .route("/{name}/logs", get(get_mcp_logs))
        .route("/{name}/restart", post(restart_mcp))
}

#[derive(Debug, Serialize)]
pub struct McpStatusInfo {
    pub name: String,
    pub status: String,
    pub tools: usize,
    pub resources: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

static MCP_OAUTH_MANAGER: std::sync::OnceLock<McpOAuthManager> = std::sync::OnceLock::new();

fn get_mcp_oauth_manager() -> &'static McpOAuthManager {
    MCP_OAUTH_MANAGER.get_or_init(McpOAuthManager::new)
}

impl From<McpServerInfoStruct> for McpStatusInfo {
    fn from(info: McpServerInfoStruct) -> Self {
        Self {
            name: info.name,
            status: info.status,
            tools: info.tools,
            resources: info.resources,
            error: info.error,
        }
    }
}

async fn get_mcp_status(
    State(_state): State<Arc<ServerState>>,
) -> Json<HashMap<String, McpStatusInfo>> {
    let manager = get_mcp_oauth_manager();
    if let Err(error) = sync_mcp_from_disk(manager).await {
        tracing::warn!(%error, "failed to sync MCP servers from config");
    }
    let servers = manager.list_servers().await;
    let mut result = HashMap::new();
    for server in servers {
        result.insert(server.name.clone(), McpStatusInfo::from(server));
    }
    Json(result)
}

#[derive(Debug, Deserialize)]
pub struct AddMcpRequest {
    pub name: String,
    pub config: McpConfigInput,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum McpCommandInput {
    String(String),
    Array(Vec<String>),
}

#[derive(Debug, Deserialize)]
pub struct McpConfigInput {
    #[serde(rename = "type")]
    pub server_type: Option<String>,
    pub command: Option<McpCommandInput>,
    pub args: Option<Vec<String>>,
    pub env: Option<HashMap<String, String>>,
    pub environment: Option<HashMap<String, String>>,
    pub url: Option<String>,
    pub enabled: Option<bool>,
    pub timeout: Option<u64>,
    pub oauth: Option<serde_json::Value>,
    pub client_id: Option<String>,
    pub authorization_url: Option<String>,
}

async fn add_mcp_server(
    State(_state): State<Arc<ServerState>>,
    Json(req): Json<AddMcpRequest>,
) -> Result<Json<HashMap<String, McpStatusInfo>>> {
    let manager = get_mcp_oauth_manager();
    let (runtime, enabled) = parse_runtime_from_request(req.config)?;
    manager.add_server(req.name.clone(), runtime, enabled).await;
    if enabled {
        manager
            .connect(&req.name)
            .await
            .map_err(mcp_error_to_api_error)?;
    }

    let servers = manager.list_servers().await;
    let mut result = HashMap::new();
    for server in servers {
        result.insert(server.name.clone(), McpStatusInfo::from(server));
    }
    Ok(Json(result))
}

async fn start_mcp_auth(Path(name): Path<String>) -> Result<Json<serde_json::Value>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    let state = manager
        .start_oauth(&name)
        .await
        .map_err(mcp_error_to_api_error)?;

    Ok(Json(serde_json::json!({
        "authorization_url": state.authorization_url,
        "client_id": state.client_id,
        "status": state.status
    })))
}

#[derive(Debug, Deserialize)]
pub struct McpAuthCallbackRequest {
    pub code: String,
}

async fn mcp_auth_callback(
    Path(name): Path<String>,
    Json(req): Json<McpAuthCallbackRequest>,
) -> Result<Json<McpStatusInfo>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    let server_info = manager
        .handle_callback(&name, &req.code)
        .await
        .map_err(mcp_error_to_api_error)?;

    Ok(Json(McpStatusInfo::from(server_info)))
}

async fn mcp_authenticate(Path(name): Path<String>) -> Result<Json<McpStatusInfo>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    let server_info = manager
        .authenticate(&name)
        .await
        .map_err(mcp_error_to_api_error)?;

    Ok(Json(McpStatusInfo::from(server_info)))
}

async fn remove_mcp_auth(Path(name): Path<String>) -> Result<Json<serde_json::Value>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    manager.remove_oauth(&name).await;
    Ok(Json(serde_json::json!({ "success": true })))
}

async fn connect_mcp(
    State(_state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> Result<Json<bool>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    manager
        .connect(&name)
        .await
        .map_err(mcp_error_to_api_error)?;
    Ok(Json(true))
}

async fn disconnect_mcp(
    State(_state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> Result<Json<bool>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    manager
        .disconnect(&name)
        .await
        .map_err(mcp_error_to_api_error)?;
    Ok(Json(true))
}

#[derive(Debug, Serialize)]
pub struct McpLogsResponse {
    pub name: String,
    pub logs: Vec<McpServerLogEntry>,
}

async fn get_mcp_logs(Path(name): Path<String>) -> Result<Json<McpLogsResponse>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    let logs = manager
        .get_logs(&name)
        .await
        .map_err(mcp_error_to_api_error)?;

    Ok(Json(McpLogsResponse { name, logs }))
}

#[derive(Debug, Serialize)]
pub struct McpRestartResponse {
    pub success: bool,
    pub server: McpStatusInfo,
}

async fn restart_mcp(
    State(_state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> Result<Json<McpRestartResponse>> {
    let manager = get_mcp_oauth_manager();
    ensure_mcp_server_registered(manager, &name).await?;
    let server = manager
        .restart(&name)
        .await
        .map_err(mcp_error_to_api_error)?;

    Ok(Json(McpRestartResponse {
        success: true,
        server: server.into(),
    }))
}

fn mcp_error_to_api_error(error: McpOAuthError) -> ApiError {
    match error {
        McpOAuthError::ServerNotFound(name) => {
            ApiError::NotFound(format!("MCP server not found: {}", name))
        }
        McpOAuthError::OAuthNotSupported(name) => {
            ApiError::BadRequest(format!("MCP server does not support OAuth: {}", name))
        }
        McpOAuthError::OAuthInProgress => ApiError::BadRequest("OAuth already in progress".into()),
        McpOAuthError::OAuthFailed(message) => ApiError::BadRequest(message),
        McpOAuthError::RuntimeError(message) => ApiError::BadRequest(message),
    }
}

fn parse_runtime_from_request(config: McpConfigInput) -> Result<(McpRuntimeConfig, bool)> {
    let enabled = config.enabled.unwrap_or(true);
    let is_remote = matches!(config.server_type.as_deref(), Some("remote")) || config.url.is_some();

    if is_remote {
        let url = config
            .url
            .ok_or_else(|| ApiError::BadRequest("MCP remote config requires `url`".to_string()))?;
        let oauth_enabled = !matches!(config.oauth, Some(serde_json::Value::Bool(false)));
        return Ok((
            McpRuntimeConfig::Remote(RemoteMcpConfig {
                url,
                oauth_enabled,
                client_id: config.client_id,
                authorization_url: config.authorization_url,
            }),
            enabled,
        ));
    }

    let (command, args) = parse_command_and_args(config.command, config.args.unwrap_or_default())?;
    Ok((
        McpRuntimeConfig::Local(LocalMcpConfig {
            command,
            args,
            env: config.env.or(config.environment),
            timeout: config.timeout,
        }),
        enabled,
    ))
}

fn parse_command_and_args(
    command: Option<McpCommandInput>,
    extra_args: Vec<String>,
) -> Result<(String, Vec<String>)> {
    match command {
        Some(McpCommandInput::String(cmd)) => {
            if cmd.trim().is_empty() {
                return Err(ApiError::BadRequest(
                    "MCP local config `command` cannot be empty".to_string(),
                ));
            }
            Ok((cmd, extra_args))
        }
        Some(McpCommandInput::Array(parts)) => {
            let mut iter = parts.into_iter();
            let cmd = iter
                .next()
                .ok_or_else(|| {
                    ApiError::BadRequest(
                        "MCP local config `command` array cannot be empty".to_string(),
                    )
                })?
                .trim()
                .to_string();
            if cmd.is_empty() {
                return Err(ApiError::BadRequest(
                    "MCP local config `command` cannot be empty".to_string(),
                ));
            }
            let mut args: Vec<String> = iter.collect();
            args.extend(extra_args);
            Ok((cmd, args))
        }
        None => Err(ApiError::BadRequest(
            "MCP local config requires `command`".to_string(),
        )),
    }
}

fn parse_runtime_from_loaded_config(
    config: LoadedMcpServerConfig,
) -> Result<Option<(McpRuntimeConfig, bool)>> {
    match config {
        LoadedMcpServerConfig::Enabled { .. } => Ok(None),
        LoadedMcpServerConfig::Full(server) => {
            let enabled = server.enabled.unwrap_or(true);

            if let Some(url) = server.url {
                return Ok(Some((
                    McpRuntimeConfig::Remote(RemoteMcpConfig {
                        url,
                        oauth_enabled: true,
                        client_id: server.client_id,
                        authorization_url: server.authorization_url,
                    }),
                    enabled,
                )));
            }

            if !server.command.is_empty() {
                let mut cmd_iter = server.command.into_iter();
                let command = cmd_iter.next().unwrap();
                let mut args: Vec<String> = cmd_iter.collect();
                args.extend(server.args);
                return Ok(Some((
                    McpRuntimeConfig::Local(LocalMcpConfig {
                        command,
                        args,
                        env: server.env,
                        timeout: server.timeout,
                    }),
                    enabled,
                )));
            }

            Ok(None)
        }
    }
}

async fn sync_mcp_from_disk(manager: &McpOAuthManager) -> Result<()> {
    let cwd = std::env::current_dir()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve current directory: {}", e)))?;
    let config = load_config(&cwd)
        .map_err(|e| ApiError::BadRequest(format!("Failed to load config: {}", e)))?;

    let Some(mcp_map) = config.mcp else {
        return Ok(());
    };

    for (name, server_config) in mcp_map {
        if manager.has_server(&name).await {
            continue;
        }
        if let Some((runtime, enabled)) = parse_runtime_from_loaded_config(server_config)? {
            manager.add_server(name, runtime, enabled).await;
        }
    }

    Ok(())
}

async fn ensure_mcp_server_registered(manager: &McpOAuthManager, name: &str) -> Result<()> {
    if manager.has_server(name).await {
        return Ok(());
    }

    sync_mcp_from_disk(manager).await?;
    if manager.has_server(name).await {
        return Ok(());
    }

    Err(ApiError::NotFound(format!(
        "MCP server not found: {}",
        name
    )))
}

fn file_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_files))
        .route("/content", get(read_file))
        .route("/status", get(get_file_status))
}

#[derive(Debug, Deserialize)]
pub struct ListFilesQuery {
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct FileInfo {
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub file_type: String,
    pub size: Option<u64>,
    pub modified: Option<i64>,
}

fn project_root() -> Result<PathBuf> {
    std::env::current_dir()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve current directory: {}", e)))
}

fn canonicalize_within_root(path: &FsPath, root: &FsPath) -> Result<PathBuf> {
    let canonical_root = root
        .canonicalize()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve project root: {}", e)))?;
    let canonical_path = path
        .canonicalize()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve path: {}", e)))?;

    if !canonical_path.starts_with(&canonical_root) {
        return Err(ApiError::BadRequest(
            "Access denied: path escapes project directory".to_string(),
        ));
    }

    Ok(canonical_path)
}

fn resolve_input_path(input: &str, root: &FsPath) -> Result<PathBuf> {
    let path = PathBuf::from(input);
    let resolved = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    if !resolved.exists() {
        return Err(ApiError::NotFound("File not found".to_string()));
    }
    canonicalize_within_root(&resolved, root)
}

fn is_within_root(path: &FsPath, root: &FsPath) -> bool {
    canonicalize_within_root(path, root).is_ok()
}

async fn list_files(Query(query): Query<ListFilesQuery>) -> Result<Json<Vec<FileInfo>>> {
    let root = project_root()?;
    let path = resolve_input_path(&query.path, &root)?;
    let mut files = Vec::new();

    if path.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&path) {
            for entry in entries.flatten() {
                let path_buf = entry.path();
                if !is_within_root(&path_buf, &root) {
                    continue;
                }
                let file_type = if path_buf.is_dir() {
                    "directory"
                } else {
                    "file"
                };
                let size = if path_buf.is_file() {
                    std::fs::metadata(&path_buf).ok().map(|m| m.len())
                } else {
                    None
                };
                let modified = std::fs::metadata(&path_buf).ok().and_then(|m| {
                    m.modified().ok().map(|t| {
                        t.duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis() as i64
                    })
                });

                files.push(FileInfo {
                    name: entry.file_name().to_string_lossy().to_string(),
                    path: path_buf.to_string_lossy().to_string(),
                    file_type: file_type.to_string(),
                    size,
                    modified,
                });
            }
        }
    }

    Ok(Json(files))
}

async fn read_file(Query(query): Query<ListFilesQuery>) -> Result<Json<serde_json::Value>> {
    let root = project_root()?;
    let path = resolve_input_path(&query.path, &root)?;

    if path.is_file() {
        match std::fs::read_to_string(&path) {
            Ok(content) => Ok(Json(
                serde_json::json!({ "content": content, "path": query.path }),
            )),
            Err(e) => Err(ApiError::BadRequest(format!("Failed to read file: {}", e))),
        }
    } else {
        Err(ApiError::BadRequest("Path is not a file".to_string()))
    }
}

async fn get_file_status() -> Result<Json<Vec<FileStatusInfo>>> {
    let cwd = std::env::current_dir()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve current directory: {}", e)))?;
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&cwd)
        .arg("status")
        .arg("--porcelain")
        .output()
        .map_err(|e| ApiError::BadRequest(format!("Failed to run git status: {}", e)))?;

    if !output.status.success() {
        return Ok(Json(Vec::new()));
    }

    let mut files = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if line.len() < 4 {
            continue;
        }
        let status_code = &line[..2];
        let mut path = line[3..].trim().to_string();
        if let Some((_, renamed_to)) = path.rsplit_once(" -> ") {
            path = renamed_to.to_string();
        }

        let staged = status_code.chars().next().unwrap_or(' ') != ' ';
        let status_char = if staged {
            status_code.chars().next().unwrap_or(' ')
        } else {
            status_code.chars().nth(1).unwrap_or(' ')
        };
        let status = match status_char {
            'M' => "modified",
            'A' => "added",
            'D' => "deleted",
            'R' => "renamed",
            'C' => "copied",
            'U' => "unmerged",
            '?' => "untracked",
            _ => "unknown",
        };

        files.push(FileStatusInfo {
            path,
            status: status.to_string(),
            staged,
        });
    }

    Ok(Json(files))
}

#[derive(Debug, Serialize)]
pub struct FileStatusInfo {
    pub path: String,
    pub status: String,
    pub staged: bool,
}

fn find_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/text", get(find_text))
        .route("/file", get(find_files))
        .route("/symbol", get(find_symbols))
}

#[derive(Debug, Deserialize)]
pub struct FindTextQuery {
    pub pattern: String,
    pub path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub path: String,
    pub line: usize,
    pub column: usize,
    pub match_text: String,
}

async fn find_text(Query(query): Query<FindTextQuery>) -> Result<Json<Vec<SearchResult>>> {
    let root = project_root()?;
    let base_input = query
        .path
        .unwrap_or_else(|| root.to_string_lossy().to_string());
    let base_path = resolve_input_path(&base_input, &root)?;
    let mut results = Vec::new();

    fn search_in_file(path: &std::path::Path, pattern: &str, results: &mut Vec<SearchResult>) {
        if let Ok(content) = std::fs::read_to_string(path) {
            for (line_num, line) in content.lines().enumerate() {
                if let Some(col) = line.find(pattern) {
                    results.push(SearchResult {
                        path: path.to_string_lossy().to_string(),
                        line: line_num + 1,
                        column: col + 1,
                        match_text: line.to_string(),
                    });
                }
            }
        }
    }

    fn search_recursive(
        path: &FsPath,
        root: &FsPath,
        pattern: &str,
        results: &mut Vec<SearchResult>,
    ) {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let path_buf = entry.path();
                    if !is_within_root(&path_buf, root) {
                        continue;
                    }
                    if path_buf.is_dir() {
                        search_recursive(&path_buf, root, pattern, results);
                    } else if path_buf.is_file() {
                        search_in_file(&path_buf, pattern, results);
                    }
                }
            }
        }
    }

    search_recursive(&base_path, &root, &query.pattern, &mut results);
    Ok(Json(results))
}

#[derive(Debug, Deserialize)]
pub struct FindFilesQuery {
    pub query: String,
    #[serde(rename = "type")]
    pub file_type: Option<String>,
    pub limit: Option<usize>,
}

async fn find_files(Query(query): Query<FindFilesQuery>) -> Result<Json<Vec<String>>> {
    let base_path = project_root()?;
    let mut results = Vec::new();
    let limit = query.limit.unwrap_or(100);

    fn find_recursive(
        path: &FsPath,
        root: &FsPath,
        query: &str,
        results: &mut Vec<String>,
        limit: usize,
    ) {
        if results.len() >= limit {
            return;
        }
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let path_buf = entry.path();
                    if !is_within_root(&path_buf, root) {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.contains(query) {
                        results.push(path_buf.to_string_lossy().to_string());
                    }
                    if path_buf.is_dir() && results.len() < limit {
                        find_recursive(&path_buf, root, query, results, limit);
                    }
                }
            }
        }
    }

    find_recursive(&base_path, &base_path, &query.query, &mut results, limit);
    Ok(Json(results))
}

#[derive(Debug, Deserialize)]
pub struct FindSymbolsQuery {
    pub query: String,
}

#[derive(Debug, Serialize)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub line: usize,
}

async fn find_symbols(Query(_query): Query<FindSymbolsQuery>) -> Result<Json<Vec<SymbolInfo>>> {
    Ok(Json(Vec::new()))
}

fn permission_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_permissions))
        .route("/{id}/reply", post(reply_permission))
}

#[derive(Debug, Clone, Serialize)]
pub struct PermissionRequestInfo {
    pub id: String,
    pub session_id: String,
    pub permission: String,
    pub patterns: Vec<String>,
    pub tool: String,
    pub input: serde_json::Value,
    pub message: String,
}

static PERMISSION_REQUESTS: Lazy<RwLock<HashMap<String, PermissionRequestInfo>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));
static PERMISSION_WAITERS: Lazy<RwLock<HashMap<String, oneshot::Sender<ReplyPermissionRequest>>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// Exact-pattern permanent grants applied during this server run, keyed by session id.
/// Config is the durable source of truth; this overlay keeps an approved request from
/// immediately re-prompting before the next config load.
static PERMANENT_RULES: Lazy<RwLock<HashMap<String, opencode_permission::PermissionRuleset>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

async fn list_permissions() -> Json<Vec<PermissionRequestInfo>> {
    let pending = PERMISSION_REQUESTS.read().await;
    let mut result: Vec<_> = pending.values().cloned().collect();
    result.sort_by(|a, b| a.id.cmp(&b.id));
    Json(result)
}

async fn list_session_permissions(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
) -> Json<Vec<PermissionRequestInfo>> {
    Json(pending_permissions_for_session(&state, &session_id).await)
}

/// BUG-111: pending permissions for a session and its descendant (`task`)
/// sessions, so a subagent ask is visible while the operator is in the parent
/// session. Mirrors `pending_questions_for_session`; the root session's own
/// requests are listed first.
async fn pending_permissions_for_session(
    state: &Arc<ServerState>,
    session_id: &str,
) -> Vec<PermissionRequestInfo> {
    let scope = session_scope_ids(state, session_id).await;
    let pending = PERMISSION_REQUESTS.read().await;
    let mut result: Vec<_> = pending
        .values()
        .filter(|request| scope.contains(&request.session_id))
        .cloned()
        .collect();
    result.sort_by(|a, b| {
        let a_is_root = a.session_id == session_id;
        let b_is_root = b.session_id == session_id;
        b_is_root.cmp(&a_is_root).then_with(|| a.id.cmp(&b.id))
    });
    result
}

#[derive(Debug, Deserialize)]
pub struct ReplyPermissionRequest {
    pub reply: String,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PermissionReplyResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Build the `Allow` rules a permanent grant should apply for the approved request.
/// Patterns are normalized with the same helper used at evaluation time so the grant
/// matches the resource the user actually approved.
fn permanent_rules_for_request(
    permission: &PermissionRequestInfo,
) -> opencode_permission::PermissionRuleset {
    use opencode_permission::{PermissionAction, PermissionRule};

    let patterns: Vec<String> = if permission.patterns.is_empty() {
        vec!["*".to_string()]
    } else {
        permission
            .patterns
            .iter()
            .map(|pattern| {
                opencode_permission::normalize_permission_pattern(&permission.permission, pattern)
            })
            .collect()
    };

    patterns
        .into_iter()
        .map(|pattern| PermissionRule {
            permission: permission.permission.clone(),
            pattern,
            action: PermissionAction::Allow,
        })
        .collect()
}

/// Build a project-config patch that grants `Allow` for the approved request.
fn permanent_config_patch(permission: &PermissionRequestInfo) -> AppConfig {
    let rule = if permission.patterns.is_empty() {
        ConfigPermissionRule::Action(ConfigPermissionAction::Allow)
    } else {
        let mut patterns = HashMap::new();
        for pattern in &permission.patterns {
            let normalized =
                opencode_permission::normalize_permission_pattern(&permission.permission, pattern);
            patterns.insert(normalized, ConfigPermissionAction::Allow);
        }
        ConfigPermissionRule::Object(patterns)
    };

    AppConfig {
        permission: Some(ConfigPermissionConfig {
            rules: HashMap::from([(permission.permission.clone(), rule)]),
        }),
        ..Default::default()
    }
}

async fn reply_permission(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<ReplyPermissionRequest>,
) -> Result<Json<PermissionReplyResponse>> {
    match req.reply.as_str() {
        "once" | "always" | "reject" | "permanent" => {}
        _ => {
            return Err(ApiError::BadRequest(
                "Invalid reply; expected `once`, `always`, `reject`, or `permanent`".to_string(),
            ));
        }
    }

    let permission = {
        let mut pending = PERMISSION_REQUESTS.write().await;
        pending
            .remove(&id)
            .ok_or_else(|| ApiError::NotFound(format!("Permission request not found: {}", id)))?
    };

    let mut response = PermissionReplyResponse {
        ok: true,
        path: None,
        error: None,
    };

    if req.reply == "permanent" {
        // Project-local config is the durable grant; the workspace is the session directory.
        let session_dir = {
            let sessions = state.sessions.lock().await;
            sessions
                .get(&permission.session_id)
                .map(|session| PathBuf::from(session.directory.clone()))
        };
        match session_dir.filter(|dir| !dir.as_os_str().is_empty()) {
            Some(target_dir) => {
                match update_config(&target_dir, &permanent_config_patch(&permission)) {
                    Ok(()) => {
                        response.path = Some(
                            target_dir
                                .join("opencode.json")
                                .to_string_lossy()
                                .to_string(),
                        );
                    }
                    Err(error) => {
                        response.ok = false;
                        response.error = Some(error.to_string());
                    }
                }
            }
            None => {
                response.ok = false;
                response.error = Some(format!(
                    "Cannot persist permanent permission: session {} has no workspace directory",
                    permission.session_id
                ));
            }
        }

        // Apply the exact-pattern grant to the running session so the same request does not
        // immediately prompt again before the next config load.
        let rules = permanent_rules_for_request(&permission);
        if !rules.is_empty() {
            PERMANENT_RULES
                .write()
                .await
                .entry(permission.session_id.clone())
                .or_default()
                .extend(rules);
        }
    }

    if let Some(waiter) = PERMISSION_WAITERS.write().await.remove(&id) {
        let _ = waiter.send(ReplyPermissionRequest {
            reply: req.reply.clone(),
            message: req.message.clone(),
        });
    }

    state.broadcast(
        &serde_json::json!({
            "type": "permission.replied",
            "requestID": id,
            "sessionID": permission.session_id,
            "reply": req.reply,
            "message": req.message,
            "path": response.path.clone(),
        })
        .to_string(),
    );
    broadcast_session_updated_with_ancestors(&state, &permission.session_id, "permission.reply")
        .await;
    Ok(Json(response))
}

#[cfg(test)]
mod permission_grant_tests {
    use super::*;

    fn request(permission: &str, patterns: &[&str]) -> PermissionRequestInfo {
        PermissionRequestInfo {
            id: "perm_test".to_string(),
            session_id: "ses_test".to_string(),
            permission: permission.to_string(),
            patterns: patterns.iter().map(|pattern| pattern.to_string()).collect(),
            tool: permission.to_string(),
            input: serde_json::json!({}),
            message: permission.to_string(),
        }
    }

    #[test]
    fn permanent_config_patch_encodes_pattern_map() {
        let patch = permanent_config_patch(&request("bash", &["cargo test"]));
        let value = serde_json::to_value(&patch).unwrap();
        assert_eq!(
            value["permission"]["bash"]["cargo test"],
            serde_json::json!("allow")
        );
    }

    #[test]
    fn permanent_rules_normalize_external_directory_patterns() {
        let rules = permanent_rules_for_request(&request("external_directory", &["/tmp/ext"]));
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].permission, "external_directory");
        assert_eq!(rules[0].pattern, "/tmp/ext/*");
        assert_eq!(
            rules[0].action,
            opencode_permission::PermissionAction::Allow
        );
    }

    #[test]
    fn permanent_rules_without_patterns_grant_wildcard() {
        let rules = permanent_rules_for_request(&request("bash", &[]));
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "*");
    }
}

#[cfg(test)]
mod model_selection_source_tests {
    use super::*;
    use opencode_config::{DEFAULT_MODEL, MODEL_SOURCE_PRODUCT_DEFAULT};

    #[tokio::test]
    async fn product_default_selection_reports_product_default_source() {
        let state = Arc::new(ServerState::new());
        let config = AppConfig {
            model: Some(DEFAULT_MODEL.to_string()),
            ..Default::default()
        };

        let setup = effective_provider_setup_with_launch_model(
            &state,
            &config,
            Some(MODEL_SOURCE_PRODUCT_DEFAULT),
            None,
        )
        .await;

        assert_eq!(setup.effective_model.as_deref(), Some(DEFAULT_MODEL));
        assert_eq!(setup.selection_source, MODEL_SOURCE_PRODUCT_DEFAULT);
    }

    #[tokio::test]
    async fn persisted_selection_reports_project_config_source() {
        let state = Arc::new(ServerState::new());
        let config = AppConfig {
            model: Some("openai/gpt-5".to_string()),
            ..Default::default()
        };

        let setup = effective_provider_setup_with_launch_model(
            &state,
            &config,
            Some(MODEL_SOURCE_PROJECT_CONFIG),
            None,
        )
        .await;

        assert_eq!(setup.effective_model.as_deref(), Some("openai/gpt-5"));
        assert_eq!(setup.effective_provider.as_deref(), Some("openai"));
        assert_eq!(setup.selection_source, MODEL_SOURCE_PROJECT_CONFIG);
    }

    #[tokio::test]
    async fn sail_auth_status_names_research_env_key() {
        let state = ServerState::new();
        let config = AppConfig::default();

        std::env::remove_var("SAIL_API_KEY");
        std::env::set_var("SAIL_RESEARCH_API_KEY", "test-sail-key");
        let status = provider_auth_status_from_runtime(&state, "sail", &config).await;
        std::env::remove_var("SAIL_RESEARCH_API_KEY");

        assert!(status.configured);
        assert_eq!(
            status.source.as_deref(),
            Some("environment (SAIL_RESEARCH_API_KEY)")
        );
    }

    #[tokio::test]
    async fn sail_is_in_effective_provider_setup_auth_surface() {
        let state = ServerState::new();
        let config = AppConfig::default();

        let setup = effective_provider_setup_with_launch_model(&state, &config, None, None).await;

        assert!(setup.auth.contains_key("sail"));
    }

    #[tokio::test]
    async fn launch_model_reports_launch_arg_source() {
        let mut state = ServerState::new();
        state.launch_model = Some("openai/gpt-5".to_string());
        let config = AppConfig {
            model: Some(DEFAULT_MODEL.to_string()),
            ..Default::default()
        };

        let setup = effective_provider_setup_with_launch_model(
            &state,
            &config,
            Some(MODEL_SOURCE_PRODUCT_DEFAULT),
            state.launch_model.as_deref(),
        )
        .await;

        assert_eq!(setup.effective_model.as_deref(), Some("openai/gpt-5"));
        assert_eq!(setup.effective_provider.as_deref(), Some("openai"));
        assert_eq!(setup.selection_source, "launch arg (--model)");
    }
}

fn project_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_projects))
        .route("/current", get(get_current_project))
        .route("/{id}", patch(update_project))
}

#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub vcs: bool,
}

#[derive(Debug, Clone, Default)]
struct ProjectMetadata {
    name: Option<String>,
    icon: Option<String>,
}

static PROJECT_METADATA: Lazy<RwLock<HashMap<String, ProjectMetadata>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

fn is_git_repository(path: &FsPath) -> bool {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(path)
        .arg("rev-parse")
        .arg("--is-inside-work-tree")
        .output();
    match output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim() == "true",
        _ => false,
    }
}

async fn current_project_info() -> Result<ProjectInfo> {
    let cwd = std::env::current_dir()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve current directory: {}", e)))?;
    let canonical = cwd
        .canonicalize()
        .map_err(|e| ApiError::BadRequest(format!("Failed to resolve project path: {}", e)))?;
    let project_id = canonical.to_string_lossy().to_string();
    let project_path = canonical.to_string_lossy().to_string();
    let default_name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "project".to_string());

    let metadata = PROJECT_METADATA.read().await;
    let name = metadata
        .get(&project_id)
        .and_then(|m| m.name.clone())
        .unwrap_or(default_name);
    let _icon = metadata.get(&project_id).and_then(|m| m.icon.clone());

    Ok(ProjectInfo {
        id: project_id,
        name,
        path: project_path,
        vcs: is_git_repository(&canonical),
    })
}

async fn list_projects() -> Result<Json<Vec<ProjectInfo>>> {
    Ok(Json(vec![current_project_info().await?]))
}

async fn get_current_project() -> Result<Json<ProjectInfo>> {
    Ok(Json(current_project_info().await?))
}

#[derive(Debug, Deserialize)]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub icon: Option<String>,
}

async fn update_project(
    Path(id): Path<String>,
    Json(req): Json<UpdateProjectRequest>,
) -> Result<Json<ProjectInfo>> {
    let current = current_project_info().await?;
    if id != current.id {
        return Err(ApiError::NotFound(format!("Project not found: {}", id)));
    }

    let mut metadata = PROJECT_METADATA.write().await;
    let entry = metadata.entry(id).or_default();
    if let Some(name) = req.name {
        entry.name = Some(name);
    }
    if let Some(icon) = req.icon {
        entry.icon = Some(icon);
    }
    drop(metadata);

    Ok(Json(current_project_info().await?))
}

fn pty_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_pty).post(create_pty))
        .route("/{id}", get(get_pty).put(update_pty).delete(delete_pty))
        .route("/{id}/connect", get(pty_connect))
}

#[derive(Debug, Serialize)]
pub struct PtyInfo {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub status: String,
}

impl From<PtySessionStruct> for PtyInfo {
    fn from(session: PtySessionStruct) -> Self {
        Self {
            id: session.id,
            command: session.command,
            cwd: session.cwd,
            status: match session.status {
                crate::pty::PtyStatus::Running => "running".to_string(),
                crate::pty::PtyStatus::Exited => "exited".to_string(),
                crate::pty::PtyStatus::Error => "error".to_string(),
            },
        }
    }
}

static PTY_MANAGER: std::sync::OnceLock<PtyManager> = std::sync::OnceLock::new();

fn get_pty_manager() -> &'static PtyManager {
    PTY_MANAGER.get_or_init(PtyManager::new)
}

async fn list_pty() -> Json<Vec<PtyInfo>> {
    let manager = get_pty_manager();
    let sessions = manager.list_sessions().await;
    Json(sessions.into_iter().map(PtyInfo::from).collect())
}

#[derive(Debug, Deserialize)]
pub struct CreatePtyRequest {
    pub command: String,
    pub cwd: Option<String>,
    pub env: Option<HashMap<String, String>>,
}

async fn create_pty(Json(req): Json<CreatePtyRequest>) -> Result<Json<PtyInfo>> {
    let manager = get_pty_manager();
    let session = manager
        .create_session(&req.command, req.cwd.as_deref(), req.env)
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(Json(PtyInfo::from(session)))
}

async fn get_pty(Path(id): Path<String>) -> Result<Json<PtyInfo>> {
    let manager = get_pty_manager();
    let session = manager
        .get_session(&id)
        .await
        .ok_or_else(|| ApiError::NotFound("PTY session not found".to_string()))?;
    Ok(Json(PtyInfo::from(session)))
}

#[derive(Debug, Deserialize)]
pub struct UpdatePtyRequest {
    pub command: Option<String>,
    pub cwd: Option<String>,
}

async fn update_pty(
    Path(id): Path<String>,
    Json(req): Json<UpdatePtyRequest>,
) -> Result<Json<PtyInfo>> {
    let manager = get_pty_manager();
    let session = manager
        .update_session(&id, req.command.as_deref(), req.cwd.as_deref())
        .await
        .map_err(|e| ApiError::NotFound(e.to_string()))?;
    Ok(Json(PtyInfo::from(session)))
}

async fn delete_pty(Path(id): Path<String>) -> Result<Json<bool>> {
    let manager = get_pty_manager();
    let deleted = manager.delete_session(&id).await;
    Ok(Json(deleted))
}

#[derive(Debug, Deserialize)]
pub struct PtyConnectQuery {
    /// Byte cursor from which to replay buffered output.
    /// `-1` means skip all buffered output and only receive live data.
    /// Omitted or `0` means replay from the beginning of the retained buffer.
    pub cursor: Option<i64>,
}

/// WebSocket endpoint that bridges a client to a PTY session, matching the TS
/// `Pty.connect` protocol:
///   1. On connect: replay buffered output from the requested cursor, then send
///      a binary metadata frame (`0x00` + JSON `{"cursor":<n>}`) so the client
///      knows the current position.
///   2. Forward live PTY output to the client as binary frames.
///   3. Forward text/binary messages from the client into the PTY as input.
async fn pty_connect(
    Path(id): Path<String>,
    Query(query): Query<PtyConnectQuery>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let manager = get_pty_manager();

    // Validate the session exists before upgrading.
    let subscription = match manager.subscribe(&id).await {
        Ok(sub) => sub,
        Err(_) => {
            return axum::response::Response::builder()
                .status(404)
                .body(axum::body::Body::from("PTY session not found"))
                .unwrap()
                .into_response();
        }
    };

    let cursor_param = query.cursor.unwrap_or(0);

    ws.on_upgrade(move |socket| handle_pty_websocket(socket, subscription, cursor_param))
        .into_response()
}

async fn handle_pty_websocket(mut socket: WebSocket, sub: PtySubscription, cursor_param: i64) {
    // --- Phase 1: Replay buffered output ---
    // Determine the byte offset to start replaying from.
    let from = if cursor_param == -1 {
        // Skip all buffered output.
        sub.cursor
    } else if cursor_param > 0 {
        cursor_param as usize
    } else {
        0
    };

    if from < sub.cursor && !sub.buffer.is_empty() {
        let offset = from.saturating_sub(sub.buffer_start);
        if offset < sub.buffer.len() {
            let replay = &sub.buffer[offset..];
            // Send in 64 KiB chunks to avoid oversized frames (matching TS).
            for chunk in replay.chunks(64 * 1024) {
                let bytes = axum::body::Bytes::copy_from_slice(chunk);
                if socket.send(Message::Binary(bytes)).await.is_err() {
                    return;
                }
            }
        }
    }

    // Send metadata frame: 0x00 byte prefix + JSON `{"cursor":<n>}`.
    {
        let meta_json = format!("{{\"cursor\":{}}}", sub.cursor);
        let json_bytes = meta_json.as_bytes();
        let mut frame = Vec::with_capacity(1 + json_bytes.len());
        frame.push(0x00);
        frame.extend_from_slice(json_bytes);
        let bytes = axum::body::Bytes::from(frame);
        if socket.send(Message::Binary(bytes)).await.is_err() {
            return;
        }
    }

    // --- Phase 2: Bridge live I/O ---
    // Use a channel to decouple the broadcast receiver from the socket send
    // loop, since WebSocket requires &mut self for both send and recv.
    let (ws_tx, mut ws_rx) = mpsc::channel::<Vec<u8>>(256);
    let mut rx = sub.rx;
    let writer = sub.writer;

    // Task: forward broadcast PTY output into the mpsc channel.
    let forward_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(data) => {
                    if ws_tx.send(data).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // Main loop: multiplex between sending PTY output and receiving WS input.
    loop {
        tokio::select! {
            // Live PTY output ready to send to the client.
            Some(data) = ws_rx.recv() => {
                let bytes = axum::body::Bytes::from(data);
                if socket.send(Message::Binary(bytes)).await.is_err() {
                    break;
                }
            }
            // Client sent a message (input for the PTY).
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(t))) => {
                        let data = t.as_bytes().to_vec();
                        if data.is_empty() { continue; }
                        let w = writer.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            let mut guard = w.lock().unwrap();
                            guard.write_all(&data)?;
                            guard.flush()
                        }).await;
                        if res.is_err() || res.unwrap().is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(b))) => {
                        let data = b.to_vec();
                        if data.is_empty() { continue; }
                        let w = writer.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            let mut guard = w.lock().unwrap();
                            guard.write_all(&data)?;
                            guard.flush()
                        }).await;
                        if res.is_err() || res.unwrap().is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => continue,
                }
            }
        }
    }

    forward_task.abort();
}

fn question_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_questions))
        .route("/{id}/reply", post(reply_question))
        .route("/{id}/reject", post(reject_question))
}

#[derive(Debug, Clone, Serialize)]
pub struct QuestionInfo {
    pub id: String,
    pub session_id: String,
    pub questions: Vec<QuestionPromptInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuestionPromptInfo {
    pub question: String,
    pub header: String,
    pub options: Vec<QuestionOptionInfo>,
    pub multiple: bool,
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuestionOptionInfo {
    pub label: String,
    pub description: String,
}

static QUESTION_REQUESTS: Lazy<RwLock<HashMap<String, QuestionInfo>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));
static QUESTION_WAITERS: Lazy<RwLock<HashMap<String, oneshot::Sender<QuestionResolution>>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

#[derive(Debug)]
enum QuestionResolution {
    Answered(Vec<Vec<String>>),
    Rejected,
}

/// Map a question waiter outcome to the tool-facing result. A user rejection is
/// a distinct `QuestionRejected` error so the model and transcript can tell it
/// apart from a dropped waiter or a tool failure.
fn question_resolution_result(
    resolution: std::result::Result<QuestionResolution, oneshot::error::RecvError>,
) -> std::result::Result<Vec<Vec<String>>, opencode_tool::ToolError> {
    match resolution {
        Ok(QuestionResolution::Answered(answers)) => Ok(answers),
        Ok(QuestionResolution::Rejected) => Err(opencode_tool::ToolError::QuestionRejected(
            "The user dismissed this question".to_string(),
        )),
        Err(_) => Err(opencode_tool::ToolError::ExecutionError(
            "Question request dropped before reply".to_string(),
        )),
    }
}

/// Removes a pending question request and its waiter when the ask callback is
/// dropped without being resolved (for example an aborted task, a cancelled run,
/// Broadcast `session.updated` for a session and every ancestor session.
///
/// BUG-111: a `task` child session's permission ask must wake the TUI that is
/// viewing its parent session. The child id alone does not match the active
/// parent route, so the parent (and any higher ancestor) is notified too.
async fn broadcast_session_updated_with_ancestors(
    state: &Arc<ServerState>,
    session_id: &str,
    source: &str,
) {
    let mut ids = vec![session_id.to_string()];
    {
        let sessions = state.sessions.lock().await;
        let mut cursor = sessions
            .get(session_id)
            .and_then(|session| session.parent_id.clone());
        let mut depth = 0usize;
        while let Some(parent_id) = cursor {
            if ids.contains(&parent_id) {
                break;
            }
            ids.push(parent_id.clone());
            depth += 1;
            if depth > 64 {
                break;
            }
            cursor = sessions
                .get(&parent_id)
                .and_then(|session| session.parent_id.clone());
        }
    }
    for id in ids {
        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": id,
                "source": source,
            })
            .to_string(),
        );
    }
}

/// Build the `ask` callback for tool permission requests in a session.
///
/// BUG-111: every runner that can execute permission-gated tools (main prompt
/// and `task` subagents) must install this callback, so an `Ask` decision parks
/// the run and surfaces to the TUI instead of auto-approving. `agent_rules`
/// should already include any derived subagent session ruleset so parent
/// denies and external-directory rules are honored.
fn permission_callback_for(
    state: Arc<ServerState>,
    session_id: String,
    agent_rules: opencode_permission::PermissionRuleset,
) -> opencode_tool::AskCallback {
    Arc::new(move |request| {
        let state = state.clone();
        let session_id = session_id.clone();
        let rules = agent_rules.clone();
        Box::pin(async move {
            // Evaluate the request against the resolved agent ruleset plus the
            // session-level permission overlay so `Allow` tool calls run silently
            // instead of prompting on every invocation (BUG-004 parity). Only
            // `Ask` reaches the TUI.
            use opencode_agent::PermissionDecision as AskDecision;
            let session_rules = {
                let sessions = state.sessions.lock().await;
                sessions
                    .get(&session_id)
                    .and_then(|session| session.permission.clone())
                    .map(|p| crate::agentic::ruleset_from_session(&p))
                    .unwrap_or_default()
            };
            let permanent_rules = {
                let permanent = PERMANENT_RULES.read().await;
                permanent.get(&session_id).cloned().unwrap_or_default()
            };
            let merged = crate::agentic::merged_ruleset(
                &crate::agentic::merged_ruleset(&rules, &session_rules),
                &permanent_rules,
            );
            match crate::agentic::classify_permission(
                &merged,
                &request.permission,
                &request.patterns,
            ) {
                AskDecision::Allow => return Ok(()),
                AskDecision::Deny => {
                    return Err(opencode_tool::ToolError::PermissionDenied(format!(
                        "Tool '{}' is denied by agent permission rules",
                        request
                            .metadata
                            .get("tool")
                            .and_then(|value| value.as_str())
                            .unwrap_or(&request.permission)
                    )));
                }
                AskDecision::Ask => {}
            }

            let request_id = format!("perm_{}", Uuid::new_v4().simple());
            let tool_name = request
                .metadata
                .get("tool")
                .and_then(|value| value.as_str())
                .unwrap_or(&request.permission)
                .to_string();
            let message = if request.patterns.is_empty() {
                request.permission.clone()
            } else {
                format!("{}: {}", request.permission, request.patterns.join(", "))
            };
            let info = PermissionRequestInfo {
                id: request_id.clone(),
                session_id: session_id.clone(),
                permission: request.permission.clone(),
                patterns: request.patterns.clone(),
                tool: tool_name,
                input: serde_json::json!(request.metadata),
                message,
            };
            let (tx, rx) = oneshot::channel();
            PERMISSION_REQUESTS
                .write()
                .await
                .insert(request_id.clone(), info);
            PERMISSION_WAITERS
                .write()
                .await
                .insert(request_id.clone(), tx);
            broadcast_session_updated_with_ancestors(&state, &session_id, "permission.request")
                .await;

            match rx.await {
                Ok(reply) if reply.reply == "reject" => {
                    Err(opencode_tool::ToolError::PermissionDenied(
                        reply
                            .message
                            .unwrap_or_else(|| "Permission request rejected".to_string()),
                    ))
                }
                Ok(_) => Ok(()),
                Err(_) => Err(opencode_tool::ToolError::ExecutionError(
                    "Permission request dropped before reply".to_string(),
                )),
            }
        })
    })
}

/// BUG-056: build the `question` tool callback for a specific session.
///
/// The callback inserts the pending request, broadcasts `question.asked`, and
/// awaits the waiter before returning the tool result, so the calling run parks
/// on the ask exactly like vanilla. Every runner that can execute the `question`
/// tool must install this (the main prompt and `task` subagent runs); a runner
/// without it would turn the ask into an immediate `Question callback not
/// configured` error and keep going.
fn question_callback_for(
    state: Arc<ServerState>,
    session_id: String,
) -> opencode_tool::QuestionCallback {
    Arc::new(move |questions| {
        let state = state.clone();
        let session_id = session_id.clone();
        Box::pin(async move {
            let request_id = format!("question_{}", Uuid::new_v4().simple());
            let info = QuestionInfo {
                id: request_id.clone(),
                session_id: session_id.clone(),
                questions: questions
                    .into_iter()
                    .map(|question| QuestionPromptInfo {
                        question: question.question,
                        header: question.header,
                        options: question
                            .options
                            .into_iter()
                            .map(|option| QuestionOptionInfo {
                                label: option.label,
                                description: option.description,
                            })
                            .collect(),
                        multiple: question.multiple,
                        custom: question.custom,
                    })
                    .collect(),
            };
            let asked_questions = info.questions.clone();
            let (tx, rx) = oneshot::channel();
            QUESTION_REQUESTS
                .write()
                .await
                .insert(request_id.clone(), info);
            QUESTION_WAITERS
                .write()
                .await
                .insert(request_id.clone(), tx);
            let mut pending_guard = PendingQuestionGuard::new(request_id.clone());
            state.broadcast(
                &serde_json::json!({
                    "type": "question.asked",
                    "requestID": request_id,
                    "sessionID": session_id,
                    "questions": asked_questions,
                })
                .to_string(),
            );
            state.broadcast(
                &serde_json::json!({
                    "type": "session.updated",
                    "sessionID": session_id,
                    "source": "question.request",
                })
                .to_string(),
            );

            let result = question_resolution_result(rx.await);
            pending_guard.disarm();
            result
        })
    })
}

/// or server shutdown mid-question). Normal replies and rejects already remove
/// both entries, so the guard is disarmed on those paths.
struct PendingQuestionGuard {
    request_id: String,
    armed: bool,
}

impl PendingQuestionGuard {
    fn new(request_id: String) -> Self {
        Self {
            request_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for PendingQuestionGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let request_id = self.request_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                QUESTION_REQUESTS.write().await.remove(&request_id);
                QUESTION_WAITERS.write().await.remove(&request_id);
            });
        }
    }
}

/// Reject every outstanding question waiter for a session so an aborted or
/// deleted session cannot hang forever on a stale question. Returns the number
/// of pending requests resolved.
async fn reject_pending_questions_for_session(state: &Arc<ServerState>, session_id: &str) -> usize {
    let request_ids: Vec<String> = {
        let pending = QUESTION_REQUESTS.read().await;
        pending
            .values()
            .filter(|question| question.session_id == session_id)
            .map(|question| question.id.clone())
            .collect()
    };

    let mut resolved = 0;
    for request_id in request_ids {
        let Some(question) = QUESTION_REQUESTS.write().await.remove(&request_id) else {
            continue;
        };
        if let Some(waiter) = QUESTION_WAITERS.write().await.remove(&request_id) {
            let _ = waiter.send(QuestionResolution::Rejected);
        }
        state.broadcast(
            &serde_json::json!({
                "type": "question.rejected",
                "requestID": request_id,
                "sessionID": question.session_id,
                "source": "session.abort",
            })
            .to_string(),
        );
        resolved += 1;
    }

    if resolved > 0 {
        state.broadcast(
            &serde_json::json!({
                "type": "session.updated",
                "sessionID": session_id,
                "source": "question.reject",
            })
            .to_string(),
        );
    }

    resolved
}

async fn list_questions() -> Json<Vec<QuestionInfo>> {
    let pending = QUESTION_REQUESTS.read().await;
    let mut result: Vec<_> = pending.values().cloned().collect();
    result.sort_by(|a, b| a.id.cmp(&b.id));
    Json(result)
}

async fn list_session_questions(
    State(state): State<Arc<ServerState>>,
    Path(session_id): Path<String>,
) -> Json<Vec<QuestionInfo>> {
    Json(pending_questions_for_session(&state, &session_id).await)
}

/// BUG-056: pending questions for a session and all of its descendant (`task`
/// subagent) sessions, so a subagent ask is visible while the operator is in the
/// parent session. Vanilla has one global question surface; this keeps the
/// session-scoped route honest without making the operator navigate first.
async fn pending_questions_for_session(
    state: &Arc<ServerState>,
    session_id: &str,
) -> Vec<QuestionInfo> {
    let scope = session_scope_ids(state, session_id).await;
    let pending = QUESTION_REQUESTS.read().await;
    let mut result: Vec<_> = pending
        .values()
        .filter(|question| scope.contains(&question.session_id))
        .cloned()
        .collect();
    result.sort_by(|a, b| {
        // Parent-session questions first, then by id for stability.
        let a_is_root = a.session_id == session_id;
        let b_is_root = b.session_id == session_id;
        b_is_root.cmp(&a_is_root).then_with(|| a.id.cmp(&b.id))
    });
    result
}

/// The session id plus every transitive descendant session id. Depth-bounded so a
/// malformed parent chain cannot loop.
async fn session_scope_ids(
    state: &Arc<ServerState>,
    session_id: &str,
) -> std::collections::HashSet<String> {
    const MAX_DEPTH: usize = 16;
    let sessions = state.sessions.lock().await;
    let mut scope = std::collections::HashSet::new();
    scope.insert(session_id.to_string());
    let mut frontier = vec![session_id.to_string()];
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for session in sessions.list() {
            let parent = match session.parent_id.as_deref() {
                Some(parent) => parent,
                None => continue,
            };
            if scope.contains(&session.id) {
                continue;
            }
            if frontier.iter().any(|id| id == parent) {
                scope.insert(session.id.clone());
                next.push(session.id.clone());
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    scope
}

#[derive(Debug, Deserialize)]
pub struct ReplyQuestionRequest {
    pub answers: Vec<Vec<String>>,
}

async fn reply_question(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<ReplyQuestionRequest>,
) -> Result<Json<bool>> {
    let question = take_question(&id).await?;

    complete_question_reply(state, id, question, req.answers).await
}

async fn reply_session_question(
    State(state): State<Arc<ServerState>>,
    Path((session_id, request_id)): Path<(String, String)>,
    Json(req): Json<ReplyQuestionRequest>,
) -> Result<Json<bool>> {
    let question = take_owned_question(&session_id, &request_id).await?;

    complete_question_reply(state, request_id, question, req.answers).await
}

async fn complete_question_reply(
    state: Arc<ServerState>,
    request_id: String,
    question: QuestionInfo,
    answers: Vec<Vec<String>>,
) -> Result<Json<bool>> {
    if let Some(waiter) = QUESTION_WAITERS.write().await.remove(&request_id) {
        let _ = waiter.send(QuestionResolution::Answered(answers.clone()));
    }

    state.broadcast(
        &serde_json::json!({
            "type": "question.replied",
            "requestID": request_id,
            "sessionID": question.session_id,
            "answers": answers,
        })
        .to_string(),
    );
    state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": question.session_id,
            "source": "question.reply",
        })
        .to_string(),
    );
    Ok(Json(true))
}

async fn reject_question(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<bool>> {
    let question = take_question(&id).await?;

    complete_question_reject(state, id, question).await
}

async fn reject_session_question(
    State(state): State<Arc<ServerState>>,
    Path((session_id, request_id)): Path<(String, String)>,
) -> Result<Json<bool>> {
    let question = take_owned_question(&session_id, &request_id).await?;

    complete_question_reject(state, request_id, question).await
}

async fn complete_question_reject(
    state: Arc<ServerState>,
    request_id: String,
    question: QuestionInfo,
) -> Result<Json<bool>> {
    if let Some(waiter) = QUESTION_WAITERS.write().await.remove(&request_id) {
        let _ = waiter.send(QuestionResolution::Rejected);
    }

    state.broadcast(
        &serde_json::json!({
            "type": "question.rejected",
            "requestID": request_id,
            "sessionID": question.session_id,
        })
        .to_string(),
    );
    state.broadcast(
        &serde_json::json!({
            "type": "session.updated",
            "sessionID": question.session_id,
            "source": "question.reject",
        })
        .to_string(),
    );
    Ok(Json(true))
}

async fn take_question(request_id: &str) -> Result<QuestionInfo> {
    QUESTION_REQUESTS
        .write()
        .await
        .remove(request_id)
        .ok_or_else(|| ApiError::NotFound(format!("Question request not found: {}", request_id)))
}

async fn take_owned_question(session_id: &str, request_id: &str) -> Result<QuestionInfo> {
    let mut pending = QUESTION_REQUESTS.write().await;
    match pending.get(request_id) {
        Some(question) if question.session_id == session_id => Ok(pending
            .remove(request_id)
            .expect("question existed while holding write lock")),
        _ => Err(ApiError::NotFound(format!(
            "Question request not found: {}",
            request_id
        ))),
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;

    fn test_question(request_id: &str, session_id: &str) -> QuestionInfo {
        QuestionInfo {
            id: request_id.to_string(),
            session_id: session_id.to_string(),
            questions: vec![QuestionPromptInfo {
                question: "Proceed?".to_string(),
                header: "Confirm".to_string(),
                options: vec![QuestionOptionInfo {
                    label: "Yes".to_string(),
                    description: "Continue".to_string(),
                }],
                multiple: false,
                custom: true,
            }],
        }
    }

    async fn insert_pending_question(
        request_id: &str,
        session_id: &str,
    ) -> oneshot::Receiver<QuestionResolution> {
        let (tx, rx) = oneshot::channel();
        QUESTION_REQUESTS.write().await.insert(
            request_id.to_string(),
            test_question(request_id, session_id),
        );
        QUESTION_WAITERS
            .write()
            .await
            .insert(request_id.to_string(), tx);
        rx
    }

    async fn remove_pending_question(request_id: &str) {
        QUESTION_REQUESTS.write().await.remove(request_id);
        QUESTION_WAITERS.write().await.remove(request_id);
    }

    #[tokio::test]
    async fn session_question_list_filters_by_session() {
        let state = Arc::new(ServerState::new());
        let session_id = "test-session-list-a";
        let other_session_id = "test-session-list-b";
        let request_id = "test-question-list-a";
        let other_request_id = "test-question-list-b";
        let _rx = insert_pending_question(request_id, session_id).await;
        let _other_rx = insert_pending_question(other_request_id, other_session_id).await;

        let questions = pending_questions_for_session(&state, session_id).await;

        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].id, request_id);

        remove_pending_question(request_id).await;
        remove_pending_question(other_request_id).await;
    }

    /// BUG-056: a `task` subagent question must surface on the parent session's
    /// question route, with parent questions listed first.
    #[tokio::test]
    async fn session_question_list_includes_descendant_subagent_questions() {
        let state = Arc::new(ServerState::new());
        let other_id = "test-unrelated-session";
        {
            let mut sessions = state.sessions.lock().await;
            let parent = opencode_session::Session::new("proj", ".");
            let mut child = opencode_session::Session::new("proj", ".");
            child.parent_id = Some(parent.id.clone());
            let mut grandchild = opencode_session::Session::new("proj", ".");
            grandchild.parent_id = Some(child.id.clone());
            sessions.update(parent);
            sessions.update(child);
            sessions.update(grandchild);
        }
        let (parent_id, child_id, grandchild_id) = {
            let sessions = state.sessions.lock().await;
            let parent = sessions
                .list()
                .into_iter()
                .find(|session| session.parent_id.is_none())
                .expect("parent exists")
                .id
                .clone();
            let child = sessions
                .list()
                .into_iter()
                .find(|session| session.parent_id.as_deref() == Some(parent.as_str()))
                .expect("child exists")
                .id
                .clone();
            let grandchild = sessions
                .list()
                .into_iter()
                .find(|session| session.parent_id.as_deref() == Some(child.as_str()))
                .expect("grandchild exists")
                .id
                .clone();
            (parent, child, grandchild)
        };

        let parent_question = "test-question-parent";
        let child_question = "test-question-child";
        let grandchild_question = "test-question-grandchild";
        let unrelated_question = "test-question-unrelated";
        let _a = insert_pending_question(parent_question, &parent_id).await;
        let _b = insert_pending_question(child_question, &child_id).await;
        let _c = insert_pending_question(grandchild_question, &grandchild_id).await;
        let _d = insert_pending_question(unrelated_question, other_id).await;

        let questions = pending_questions_for_session(&state, &parent_id).await;
        let ids: Vec<&str> = questions.iter().map(|q| q.id.as_str()).collect();

        assert_eq!(questions.len(), 3, "descendants must be included: {ids:?}");
        assert_eq!(ids[0], parent_question, "parent question listed first");
        assert!(ids.contains(&child_question));
        assert!(ids.contains(&grandchild_question));
        assert!(!ids.contains(&unrelated_question));

        for id in [
            parent_question,
            child_question,
            grandchild_question,
            unrelated_question,
        ] {
            remove_pending_question(id).await;
        }
    }

    #[tokio::test]
    async fn session_question_reply_requires_matching_session() {
        let request_id = "test-question-wrong-session-reply";
        let mut rx = insert_pending_question(request_id, "owner-session").await;

        let result = reply_session_question(
            State(Arc::new(ServerState::new())),
            Path(("wrong-session".to_string(), request_id.to_string())),
            Json(ReplyQuestionRequest {
                answers: vec![vec!["Yes".to_string()]],
            }),
        )
        .await;

        assert!(result.is_err());
        assert!(QUESTION_REQUESTS.read().await.contains_key(request_id));
        assert!(QUESTION_WAITERS.read().await.contains_key(request_id));
        assert!(rx.try_recv().is_err());

        remove_pending_question(request_id).await;
    }

    #[tokio::test]
    async fn session_question_reply_resolves_matching_session() {
        let request_id = "test-question-matching-session-reply";
        let rx = insert_pending_question(request_id, "owner-session").await;

        let result = reply_session_question(
            State(Arc::new(ServerState::new())),
            Path(("owner-session".to_string(), request_id.to_string())),
            Json(ReplyQuestionRequest {
                answers: vec![vec!["Yes".to_string()]],
            }),
        )
        .await
        .expect("matching session reply should succeed");

        assert!(result.0);
        assert!(!QUESTION_REQUESTS.read().await.contains_key(request_id));
        assert!(!QUESTION_WAITERS.read().await.contains_key(request_id));
        match rx.await.expect("waiter should receive answer") {
            QuestionResolution::Answered(answers) => {
                assert_eq!(answers, vec![vec!["Yes".to_string()]]);
            }
            QuestionResolution::Rejected => panic!("expected answer"),
        }
    }

    #[tokio::test]
    async fn session_question_reject_requires_matching_session() {
        let request_id = "test-question-wrong-session-reject";
        let mut rx = insert_pending_question(request_id, "owner-session").await;

        let result = reject_session_question(
            State(Arc::new(ServerState::new())),
            Path(("wrong-session".to_string(), request_id.to_string())),
        )
        .await;

        assert!(result.is_err());
        assert!(QUESTION_REQUESTS.read().await.contains_key(request_id));
        assert!(QUESTION_WAITERS.read().await.contains_key(request_id));
        assert!(rx.try_recv().is_err());

        remove_pending_question(request_id).await;
    }

    #[tokio::test]
    async fn reject_pending_questions_for_session_resolves_only_that_session() {
        let state = Arc::new(ServerState::new());
        let request_id = "test-question-abort-a";
        let other_request_id = "test-question-abort-b";
        let rx = insert_pending_question(request_id, "abort-session").await;
        let mut other_rx = insert_pending_question(other_request_id, "other-session").await;

        let resolved = reject_pending_questions_for_session(&state, "abort-session").await;

        assert_eq!(resolved, 1);
        assert!(!QUESTION_REQUESTS.read().await.contains_key(request_id));
        assert!(!QUESTION_WAITERS.read().await.contains_key(request_id));
        assert!(matches!(
            rx.await.expect("aborted waiter should be rejected"),
            QuestionResolution::Rejected
        ));

        // A question owned by another session is untouched by the abort.
        assert!(QUESTION_REQUESTS
            .read()
            .await
            .contains_key(other_request_id));
        assert!(QUESTION_WAITERS.read().await.contains_key(other_request_id));
        assert!(other_rx.try_recv().is_err());

        remove_pending_question(other_request_id).await;
    }

    #[tokio::test]
    async fn dropped_pending_question_guard_cleans_up_entries() {
        let request_id = "test-question-guard-drop";
        let _rx = insert_pending_question(request_id, "owner-session").await;

        {
            let _guard = PendingQuestionGuard::new(request_id.to_string());
        }

        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        assert!(!QUESTION_REQUESTS.read().await.contains_key(request_id));
        assert!(!QUESTION_WAITERS.read().await.contains_key(request_id));
    }

    #[tokio::test]
    async fn disarmed_pending_question_guard_keeps_entries() {
        let request_id = "test-question-guard-disarmed";
        let _rx = insert_pending_question(request_id, "owner-session").await;

        {
            let mut guard = PendingQuestionGuard::new(request_id.to_string());
            guard.disarm();
        }

        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        assert!(QUESTION_REQUESTS.read().await.contains_key(request_id));
        assert!(QUESTION_WAITERS.read().await.contains_key(request_id));

        remove_pending_question(request_id).await;
    }

    #[tokio::test]
    async fn answered_resolution_returns_answers() {
        let (tx, rx) = oneshot::channel();
        tx.send(QuestionResolution::Answered(vec![vec!["A".to_string()]]))
            .expect("send answer");

        let answers = question_resolution_result(rx.await).expect("answer resolves");

        assert_eq!(answers, vec![vec!["A".to_string()]]);
    }

    #[test]
    fn rejected_resolution_maps_to_typed_question_rejected_error() {
        let err = question_resolution_result(Ok(QuestionResolution::Rejected)).unwrap_err();

        assert!(matches!(err, opencode_tool::ToolError::QuestionRejected(_)));
    }

    #[tokio::test]
    async fn dropped_waiter_maps_to_execution_error_not_rejection() {
        let (tx, rx) = oneshot::channel::<QuestionResolution>();
        drop(tx);

        let err = question_resolution_result(rx.await).unwrap_err();

        assert!(matches!(err, opencode_tool::ToolError::ExecutionError(_)));
    }
}

#[cfg(test)]
mod permission_callback_tests {
    use super::*;

    fn test_permission(request_id: &str, session_id: &str) -> PermissionRequestInfo {
        PermissionRequestInfo {
            id: request_id.to_string(),
            session_id: session_id.to_string(),
            permission: "external_directory".to_string(),
            patterns: vec!["/etc/*".to_string()],
            tool: "read".to_string(),
            input: serde_json::json!({"file_path": "/etc/hostname"}),
            message: "external_directory: /etc/*".to_string(),
        }
    }

    async fn insert_pending_permission(
        request_id: &str,
        session_id: &str,
    ) -> oneshot::Receiver<ReplyPermissionRequest> {
        let (tx, rx) = oneshot::channel();
        PERMISSION_REQUESTS.write().await.insert(
            request_id.to_string(),
            test_permission(request_id, session_id),
        );
        PERMISSION_WAITERS
            .write()
            .await
            .insert(request_id.to_string(), tx);
        rx
    }

    async fn remove_pending_permission(request_id: &str) {
        PERMISSION_REQUESTS.write().await.remove(request_id);
        PERMISSION_WAITERS.write().await.remove(request_id);
    }

    async fn pending_id_for_session(session_id: &str) -> Option<String> {
        PERMISSION_REQUESTS
            .read()
            .await
            .values()
            .find(|request| request.session_id == session_id)
            .map(|request| request.id.clone())
    }

    /// BUG-111: a `task` subagent permission ask must surface on the parent
    /// session's permission route (descendant-inclusive), with parent requests
    /// listed first.
    #[tokio::test]
    async fn session_permission_list_includes_descendant_subagent_requests() {
        let state = Arc::new(ServerState::new());
        let unrelated_id = "test-perm-unrelated-session";
        {
            let mut sessions = state.sessions.lock().await;
            let parent = opencode_session::Session::new("proj", ".");
            let mut child = opencode_session::Session::new("proj", ".");
            child.parent_id = Some(parent.id.clone());
            let mut grandchild = opencode_session::Session::new("proj", ".");
            grandchild.parent_id = Some(child.id.clone());
            sessions.update(parent);
            sessions.update(child);
            sessions.update(grandchild);
        }
        let (parent_id, child_id, grandchild_id) = {
            let sessions = state.sessions.lock().await;
            let parent = sessions
                .list()
                .into_iter()
                .find(|session| session.parent_id.is_none())
                .expect("parent exists")
                .id
                .clone();
            let child = sessions
                .list()
                .into_iter()
                .find(|session| session.parent_id.as_deref() == Some(parent.as_str()))
                .expect("child exists")
                .id
                .clone();
            let grandchild = sessions
                .list()
                .into_iter()
                .find(|session| session.parent_id.as_deref() == Some(child.as_str()))
                .expect("grandchild exists")
                .id
                .clone();
            (parent, child, grandchild)
        };

        let parent_perm = "test-perm-parent";
        let child_perm = "test-perm-child";
        let grandchild_perm = "test-perm-grandchild";
        let unrelated_perm = "test-perm-unrelated";
        let _a = insert_pending_permission(parent_perm, &parent_id).await;
        let _b = insert_pending_permission(child_perm, &child_id).await;
        let _c = insert_pending_permission(grandchild_perm, &grandchild_id).await;
        let _d = insert_pending_permission(unrelated_perm, unrelated_id).await;

        let permissions = pending_permissions_for_session(&state, &parent_id).await;
        let ids: Vec<&str> = permissions.iter().map(|p| p.id.as_str()).collect();

        assert_eq!(
            permissions.len(),
            3,
            "descendants must be included: {ids:?}"
        );
        assert_eq!(ids[0], parent_perm, "parent permission listed first");
        assert!(ids.contains(&child_perm));
        assert!(ids.contains(&grandchild_perm));
        assert!(!ids.contains(&unrelated_perm));

        for id in [parent_perm, child_perm, grandchild_perm, unrelated_perm] {
            remove_pending_permission(id).await;
        }
    }

    #[tokio::test]
    async fn permission_callback_parks_ask_and_reject_returns_permission_denied() {
        let state = Arc::new(ServerState::new());
        let session_id = "test-perm-callback-reject";
        let rules: opencode_permission::PermissionRuleset = Vec::new();
        let callback = permission_callback_for(state.clone(), session_id.to_string(), rules);

        let handle = tokio::spawn(async move {
            callback(
                opencode_tool::PermissionRequest::new("external_directory").with_pattern("/etc/*"),
            )
            .await
        });

        let mut request_id = None;
        for _ in 0..100 {
            if let Some(id) = pending_id_for_session(session_id).await {
                request_id = Some(id);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let request_id = request_id.expect("Ask decision must create a pending request");
        assert!(!handle.is_finished(), "Ask decision must park the run");

        let _ = reply_permission(
            State(state.clone()),
            Path(request_id),
            Json(ReplyPermissionRequest {
                reply: "reject".to_string(),
                message: None,
            }),
        )
        .await
        .expect("reply should resolve");

        let result = handle.await.expect("callback task should complete");
        assert!(matches!(
            result,
            Err(opencode_tool::ToolError::PermissionDenied(_))
        ));
        assert!(pending_id_for_session(session_id).await.is_none());
    }

    #[tokio::test]
    async fn permission_callback_parks_ask_and_once_reply_resumes() {
        let state = Arc::new(ServerState::new());
        let session_id = "test-perm-callback-once";
        let callback = permission_callback_for(
            state.clone(),
            session_id.to_string(),
            Vec::<opencode_permission::PermissionRule>::new(),
        );

        let handle = tokio::spawn(async move {
            callback(
                opencode_tool::PermissionRequest::new("external_directory").with_pattern("/etc/*"),
            )
            .await
        });

        let mut request_id = None;
        for _ in 0..100 {
            if let Some(id) = pending_id_for_session(session_id).await {
                request_id = Some(id);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let request_id = request_id.expect("Ask decision must create a pending request");

        let _ = reply_permission(
            State(state.clone()),
            Path(request_id),
            Json(ReplyPermissionRequest {
                reply: "once".to_string(),
                message: None,
            }),
        )
        .await
        .expect("reply should resolve");

        let result = handle.await.expect("callback task should complete");
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn permission_callback_allows_without_prompt_when_ruleset_allows() {
        use opencode_permission::{PermissionAction, PermissionRule};
        let state = Arc::new(ServerState::new());
        let session_id = "test-perm-callback-allow";
        let rules: opencode_permission::PermissionRuleset = vec![PermissionRule {
            permission: "external_directory".to_string(),
            pattern: "*".to_string(),
            action: PermissionAction::Allow,
        }];
        let callback = permission_callback_for(state.clone(), session_id.to_string(), rules);

        let result = callback(
            opencode_tool::PermissionRequest::new("external_directory").with_pattern("/etc/*"),
        )
        .await;

        assert!(result.is_ok());
        assert!(pending_id_for_session(session_id).await.is_none());
    }

    #[tokio::test]
    async fn permission_callback_denies_without_prompt_when_ruleset_denies() {
        use opencode_permission::{PermissionAction, PermissionRule};
        let state = Arc::new(ServerState::new());
        let session_id = "test-perm-callback-deny";
        let rules: opencode_permission::PermissionRuleset = vec![PermissionRule {
            permission: "external_directory".to_string(),
            pattern: "*".to_string(),
            action: PermissionAction::Deny,
        }];
        let callback = permission_callback_for(state.clone(), session_id.to_string(), rules);

        let result = callback(
            opencode_tool::PermissionRequest::new("external_directory").with_pattern("/etc/*"),
        )
        .await;

        assert!(matches!(
            result,
            Err(opencode_tool::ToolError::PermissionDenied(_))
        ));
        assert!(pending_id_for_session(session_id).await.is_none());
    }
}

/// TUI communication routes.
///
/// Architecture note: In the TypeScript version the TUI (Ink/React) runs as a
/// separate process and communicates with the backend exclusively over HTTP.
/// The Rust TUI (`opencode-tui`) uses ratatui/crossterm and runs in its own
/// binary, but still talks to the server through an HTTP `ApiClient`.  These
/// endpoints therefore remain necessary -- they bridge external TUI requests
/// into an internal queue that the TUI polls via `/control/next` and answers
/// via `/control/response`.
///
/// The `/set-prompt` endpoint is a Rust-only addition (not present in the TS
/// codebase) that allows overwriting the prompt text rather than appending.
fn tui_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/append-prompt", post(append_prompt))
        .route("/set-prompt", post(set_prompt))
        .route("/submit-prompt", post(submit_prompt))
        .route("/clear-prompt", post(clear_prompt))
        .route("/open-help", post(open_help))
        .route("/open-sessions", post(open_sessions))
        .route("/open-themes", post(open_themes))
        .route("/open-models", post(open_models))
        .route("/execute-command", post(execute_tui_command))
        .route("/show-toast", post(show_toast))
        .route("/publish", post(publish_tui_event))
        .route("/select-session", post(select_session))
        .route("/control/next", get(get_next_tui_request))
        .route("/control/response", post(submit_tui_response))
}

#[derive(Debug, Deserialize)]
pub struct PromptRequest {
    pub text: String,
}

static TUI_REQUEST_QUEUE: Lazy<Mutex<VecDeque<TuiRequest>>> =
    Lazy::new(|| Mutex::new(VecDeque::new()));
static TUI_RESPONSE_QUEUE: Lazy<Mutex<VecDeque<serde_json::Value>>> =
    Lazy::new(|| Mutex::new(VecDeque::new()));
static TUI_REQUEST_NOTIFY: Lazy<Notify> = Lazy::new(Notify::new);
static TUI_RESPONSE_NOTIFY: Lazy<Notify> = Lazy::new(Notify::new);

async fn enqueue_tui_request(state: &Arc<ServerState>, path: &str, body: serde_json::Value) {
    let mut queue = TUI_REQUEST_QUEUE.lock().await;
    queue.push_back(TuiRequest {
        path: path.to_string(),
        body: body.clone(),
    });
    drop(queue);
    TUI_REQUEST_NOTIFY.notify_one();

    state.broadcast(
        &serde_json::json!({
            "type": "tui.request",
            "path": path,
            "body": body,
        })
        .to_string(),
    );
}

async fn append_prompt(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<PromptRequest>,
) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/append-prompt",
        serde_json::json!({ "text": req.text }),
    )
    .await;
    Ok(Json(true))
}

async fn set_prompt(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<PromptRequest>,
) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/set-prompt",
        serde_json::json!({ "text": req.text }),
    )
    .await;
    Ok(Json(true))
}

async fn submit_prompt(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<PromptRequest>,
) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/submit-prompt",
        serde_json::json!({ "text": req.text }),
    )
    .await;
    Ok(Json(true))
}

async fn clear_prompt(State(state): State<Arc<ServerState>>) -> Result<Json<bool>> {
    enqueue_tui_request(&state, "/tui/clear-prompt", serde_json::json!({})).await;
    Ok(Json(true))
}

async fn open_help(State(state): State<Arc<ServerState>>) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/open-help",
        serde_json::json!({ "command": "help.show" }),
    )
    .await;
    Ok(Json(true))
}

async fn open_sessions(State(state): State<Arc<ServerState>>) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/open-sessions",
        serde_json::json!({ "command": "session.list" }),
    )
    .await;
    Ok(Json(true))
}

async fn open_themes(State(state): State<Arc<ServerState>>) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/open-themes",
        serde_json::json!({ "command": "theme.list" }),
    )
    .await;
    Ok(Json(true))
}

async fn open_models(State(state): State<Arc<ServerState>>) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/open-models",
        serde_json::json!({ "command": "model.list" }),
    )
    .await;
    Ok(Json(true))
}

#[derive(Debug, Deserialize)]
pub struct TuiCommandRequest {
    pub command: String,
    pub arguments: Option<serde_json::Value>,
}

fn map_tui_command(command: &str) -> &str {
    match command {
        "session_new" => "session.new",
        "session_share" => "session.share",
        "session_interrupt" => "session.interrupt",
        "session_compact" => "session.compact",
        "messages_page_up" => "session.page.up",
        "messages_page_down" => "session.page.down",
        "messages_line_up" => "session.line.up",
        "messages_line_down" => "session.line.down",
        "messages_half_page_up" => "session.half.page.up",
        "messages_half_page_down" => "session.half.page.down",
        "messages_first" => "session.first",
        "messages_last" => "session.last",
        "agent_cycle" => "agent.cycle",
        other => other,
    }
}

async fn execute_tui_command(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<TuiCommandRequest>,
) -> Result<Json<bool>> {
    let mapped = map_tui_command(&req.command);
    enqueue_tui_request(
        &state,
        "/tui/execute-command",
        serde_json::json!({
            "command": mapped,
            "arguments": req.arguments,
        }),
    )
    .await;
    Ok(Json(true))
}

#[derive(Debug, Deserialize)]
pub struct ToastRequest {
    pub message: String,
    pub level: Option<String>,
}

async fn show_toast(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<ToastRequest>,
) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/show-toast",
        serde_json::json!({
            "message": req.message,
            "level": req.level,
        }),
    )
    .await;
    Ok(Json(true))
}

#[derive(Debug, Deserialize)]
pub struct PublishEventRequest {
    pub event: String,
    pub data: Option<serde_json::Value>,
}

async fn publish_tui_event(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<PublishEventRequest>,
) -> Result<Json<bool>> {
    enqueue_tui_request(
        &state,
        "/tui/publish",
        serde_json::json!({
            "event": req.event,
            "data": req.data,
        }),
    )
    .await;
    Ok(Json(true))
}

#[derive(Debug, Deserialize)]
pub struct SelectSessionRequest {
    pub session_id: String,
}

async fn select_session(
    State(state): State<Arc<ServerState>>,
    Json(req): Json<SelectSessionRequest>,
) -> Result<Json<bool>> {
    let sessions = state.sessions.lock().await;
    if sessions.get(&req.session_id).is_none() {
        return Err(ApiError::SessionNotFound(req.session_id));
    }
    drop(sessions);

    enqueue_tui_request(
        &state,
        "/tui/select-session",
        serde_json::json!({ "sessionID": req.session_id }),
    )
    .await;
    Ok(Json(true))
}

#[derive(Debug, Serialize)]
pub struct TuiRequest {
    pub path: String,
    pub body: serde_json::Value,
}

async fn get_next_tui_request() -> Json<Option<TuiRequest>> {
    loop {
        let mut queue = TUI_REQUEST_QUEUE.lock().await;
        if let Some(next) = queue.pop_front() {
            return Json(Some(next));
        }
        drop(queue);
        TUI_REQUEST_NOTIFY.notified().await;
    }
}

async fn submit_tui_response(Json(body): Json<serde_json::Value>) -> Json<bool> {
    let mut queue = TUI_RESPONSE_QUEUE.lock().await;
    queue.push_back(body);
    drop(queue);
    TUI_RESPONSE_NOTIFY.notify_one();
    Json(true)
}

fn global_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/health", get(global_health))
        .route("/event", get(global_event_stream))
        .route("/config", get(get_global_config))
        .route("/dispose", post(dispose_all))
}

#[derive(Debug, Serialize)]
pub struct GlobalHealthResponse {
    pub healthy: bool,
    pub version: String,
}

async fn global_health() -> Json<GlobalHealthResponse> {
    Json(GlobalHealthResponse {
        healthy: true,
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn global_event_stream(
    State(state): State<Arc<ServerState>>,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let rx = state.event_bus.subscribe();
    Sse::new(BroadcastStream::new(rx).filter_map(|result| match result {
        Ok(event) => Some(Ok(Event::default().data(event))),
        Err(_) => None,
    }))
}

async fn get_global_config(State(_state): State<Arc<ServerState>>) -> Result<Json<AppConfig>> {
    Ok(Json(AppConfig::default()))
}

async fn dispose_all() -> Json<bool> {
    Json(true)
}

fn experimental_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/", get(list_experimental))
        .route("/analyze", post(experimental_analyze))
        .route("/generate", post(experimental_generate))
        .route("/refactor", post(experimental_refactor))
        .route("/test", post(experimental_test))
        .route(
            "/{feature}",
            post(enable_experimental).delete(disable_experimental),
        )
        .route("/tool/ids", get(list_tool_ids))
        .route("/tool", get(list_tools))
        .route(
            "/worktree",
            get(list_worktrees)
                .post(create_worktree)
                .delete(remove_worktree),
        )
        .route("/worktree/reset", post(reset_worktree))
        .route("/resource", get(list_resources))
}

#[derive(Debug, Serialize)]
pub struct ExperimentalFeature {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

async fn list_experimental() -> Json<Vec<ExperimentalFeature>> {
    Json(Vec::new())
}

async fn enable_experimental(Path(_feature): Path<String>) -> Result<Json<bool>> {
    Ok(Json(true))
}

async fn disable_experimental(Path(_feature): Path<String>) -> Result<Json<bool>> {
    Ok(Json(true))
}

#[derive(Debug, Deserialize)]
pub struct ExperimentalTaskRequest {
    pub prompt: Option<String>,
    pub context: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
pub struct ExperimentalTaskResponse {
    pub operation: String,
    pub status: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
}

fn make_experimental_response(
    operation: &str,
    payload: ExperimentalTaskRequest,
) -> ExperimentalTaskResponse {
    ExperimentalTaskResponse {
        operation: operation.to_string(),
        status: "accepted".to_string(),
        message: format!(
            "Experimental endpoint `{}` is available but currently returns a placeholder response in Rust.",
            operation
        ),
        prompt: payload.prompt,
        context: payload.context,
    }
}

async fn experimental_analyze(
    Json(payload): Json<ExperimentalTaskRequest>,
) -> Json<ExperimentalTaskResponse> {
    Json(make_experimental_response("analyze", payload))
}

async fn experimental_generate(
    Json(payload): Json<ExperimentalTaskRequest>,
) -> Json<ExperimentalTaskResponse> {
    Json(make_experimental_response("generate", payload))
}

async fn experimental_refactor(
    Json(payload): Json<ExperimentalTaskRequest>,
) -> Json<ExperimentalTaskResponse> {
    Json(make_experimental_response("refactor", payload))
}

async fn experimental_test(
    Json(payload): Json<ExperimentalTaskRequest>,
) -> Json<ExperimentalTaskResponse> {
    Json(make_experimental_response("test", payload))
}

#[derive(Debug, Serialize)]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub description: String,
}

async fn list_tool_ids() -> Json<Vec<String>> {
    Json(vec![
        "read".to_string(),
        "write".to_string(),
        "edit".to_string(),
        "bash".to_string(),
        "glob".to_string(),
        "grep".to_string(),
        "ls".to_string(),
        "webfetch".to_string(),
        "websearch".to_string(),
        "task".to_string(),
        "lsp".to_string(),
        "plan_exit".to_string(),
        "todoread".to_string(),
        "todowrite".to_string(),
        "codesearch".to_string(),
        "apply_patch".to_string(),
        "skill".to_string(),
        "multiedit".to_string(),
    ])
}

async fn list_tools(Query(_params): Query<HashMap<String, String>>) -> Json<Vec<ToolInfo>> {
    Json(vec![
        ToolInfo {
            id: "read".to_string(),
            name: "Read".to_string(),
            description: "Read files".to_string(),
        },
        ToolInfo {
            id: "write".to_string(),
            name: "Write".to_string(),
            description: "Write files".to_string(),
        },
        ToolInfo {
            id: "edit".to_string(),
            name: "Edit".to_string(),
            description: "Edit files".to_string(),
        },
        ToolInfo {
            id: "bash".to_string(),
            name: "Bash".to_string(),
            description: "Execute commands".to_string(),
        },
    ])
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub path: String,
    pub branch: String,
    pub head: String,
}

impl From<WorktreeInfoStruct> for WorktreeInfo {
    fn from(info: WorktreeInfoStruct) -> Self {
        Self {
            path: info.path,
            branch: info.branch,
            head: info.head,
        }
    }
}

async fn list_worktrees() -> Json<Vec<WorktreeInfo>> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let worktrees = worktree::list_worktrees(&cwd).unwrap_or_default();
    Json(worktrees.into_iter().map(|w| w.into()).collect())
}

#[derive(Debug, Deserialize)]
pub struct CreateWorktreeRequest {
    pub branch: Option<String>,
    pub path: Option<String>,
}

async fn create_worktree(Json(req): Json<CreateWorktreeRequest>) -> Result<Json<WorktreeInfo>> {
    let cwd = std::env::current_dir().map_err(|e| ApiError::BadRequest(e.to_string()))?;

    let info = worktree::create_worktree(&cwd, req.branch.as_deref(), req.path.as_deref())
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(info.into()))
}

#[derive(Debug, Deserialize)]
pub struct RemoveWorktreeRequest {
    pub path: String,
    pub force: Option<bool>,
}

async fn remove_worktree(Json(req): Json<RemoveWorktreeRequest>) -> Result<Json<bool>> {
    let cwd = std::env::current_dir().map_err(|e| ApiError::BadRequest(e.to_string()))?;

    worktree::remove_worktree(&cwd, &req.path, req.force.unwrap_or(false))
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(true))
}

async fn reset_worktree() -> Result<Json<bool>> {
    let cwd = std::env::current_dir().map_err(|e| ApiError::BadRequest(e.to_string()))?;

    worktree::prune_worktrees(&cwd).map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(true))
}

#[derive(Debug, Serialize)]
pub struct ResourceInfo {
    pub uri: String,
    pub name: String,
    pub description: Option<String>,
}

async fn list_resources() -> Json<Vec<ResourceInfo>> {
    Json(Vec::new())
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: String,
    version: String,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn web_index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

// --- /doc endpoint: returns OpenAPI-style documentation info ---

#[derive(Debug, Serialize)]
struct DocInfo {
    title: String,
    version: String,
    description: String,
    openapi: String,
}

#[derive(Debug, Serialize)]
struct DocResponse {
    info: DocInfo,
}

async fn get_doc() -> Json<DocResponse> {
    Json(DocResponse {
        info: DocInfo {
            title: "opencode".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            description: "opencode api".to_string(),
            openapi: "3.1.1".to_string(),
        },
    })
}

// --- /log endpoint: accepts a log entry and writes it via tracing ---

#[derive(Debug, Deserialize)]
struct WriteLogRequest {
    service: String,
    level: String,
    message: String,
    #[serde(default)]
    extra: Option<HashMap<String, serde_json::Value>>,
}

async fn write_log(Json(req): Json<WriteLogRequest>) -> Result<Json<bool>> {
    let extra_str = req
        .extra
        .as_ref()
        .map(|e| serde_json::to_string(e).unwrap_or_default())
        .unwrap_or_default();

    match req.level.as_str() {
        "debug" => tracing::debug!(service = %req.service, extra = %extra_str, "{}", req.message),
        "info" => tracing::info!(service = %req.service, extra = %extra_str, "{}", req.message),
        "warn" => tracing::warn!(service = %req.service, extra = %extra_str, "{}", req.message),
        "error" => tracing::error!(service = %req.service, extra = %extra_str, "{}", req.message),
        other => {
            return Err(ApiError::BadRequest(format!(
                "invalid log level: '{}', expected one of: debug, info, warn, error",
                other
            )));
        }
    }

    Ok(Json(true))
}

async fn event_stream(
    State(state): State<Arc<ServerState>>,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let rx = state.event_bus.subscribe();
    Sse::new(BroadcastStream::new(rx).filter_map(|result| match result {
        Ok(event) => Some(Ok(Event::default().data(event))),
        Err(_) => None,
    }))
}

#[derive(Debug, Serialize)]
struct PathsResponse {
    home: String,
    state: String,
    config: String,
    worktree: String,
    directory: String,
}

async fn get_paths(Query(params): Query<PathQuery>) -> Result<Json<PathsResponse>> {
    let home = dirs::home_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let config = dirs::config_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let state = dirs::data_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let worktree = params.directory.as_deref().unwrap_or(&cwd).to_string();
    let directory = worktree.clone();
    Ok(Json(PathsResponse {
        home,
        state,
        config,
        worktree,
        directory,
    }))
}

#[derive(Debug, Deserialize)]
struct PathQuery {
    directory: Option<String>,
}

#[derive(Debug, Serialize)]
struct VcsInfo {
    system: Option<String>,
    branch: Option<String>,
    root: Option<String>,
}

async fn get_vcs_info() -> Result<Json<VcsInfo>> {
    Ok(Json(VcsInfo {
        system: Some("git".to_string()),
        branch: None,
        root: None,
    }))
}

#[derive(Debug, Serialize)]
struct CommandInfo {
    id: String,
    name: String,
    description: Option<String>,
}

async fn list_commands() -> Result<Json<Vec<CommandInfo>>> {
    Ok(Json(vec![
        CommandInfo {
            id: "build".to_string(),
            name: "Build".to_string(),
            description: Some("Build the project".to_string()),
        },
        CommandInfo {
            id: "test".to_string(),
            name: "Test".to_string(),
            description: Some("Run tests".to_string()),
        },
        CommandInfo {
            id: "lint".to_string(),
            name: "Lint".to_string(),
            description: Some("Run linter".to_string()),
        },
    ]))
}

#[derive(Debug, Serialize)]
struct AgentInfo {
    id: String,
    name: String,
    description: Option<String>,
}

async fn list_agents() -> Result<Json<Vec<AgentInfo>>> {
    let mut config = std::env::current_dir()
        .ok()
        .and_then(|cwd| load_config(&cwd).ok());

    if let (Some(loader), Some(config)) = (get_plugin_loader(), config.as_mut()) {
        apply_plugin_config_hooks(loader, config).await;
    }

    let registry = AgentRegistry::from_optional_config(config.as_ref());
    let agents = registry
        .list()
        .into_iter()
        .filter(|agent| !matches!(agent.mode, AgentMode::Subagent))
        .map(|agent| AgentInfo {
            id: agent.name.clone(),
            name: agent.name.clone(),
            description: agent.description.clone(),
        })
        .collect();
    Ok(Json(agents))
}

async fn apply_plugin_config_hooks(loader: &Arc<PluginLoader>, config: &mut AppConfig) {
    let mut config_value = match serde_json::to_value(config.clone()) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(%error, "failed to serialize config for plugin config hook");
            return;
        }
    };

    for client in loader.clients().await {
        match client
            .invoke_hook("config", config_value.clone(), config_value.clone())
            .await
        {
            Ok(next_config) => {
                if next_config.is_object() {
                    config_value = next_config;
                } else {
                    tracing::warn!(
                        plugin = client.name(),
                        "plugin config hook returned non-object config payload"
                    );
                }
            }
            Err(PluginSubprocessError::Rpc { code, .. }) if code == -32601 => {
                // Plugin does not implement config hook.
            }
            Err(error) => {
                tracing::warn!(
                    plugin = client.name(),
                    %error,
                    "plugin config hook invocation failed"
                );
            }
        }
    }

    match serde_json::from_value::<AppConfig>(config_value) {
        Ok(next) => *config = next,
        Err(error) => {
            tracing::warn!(%error, "failed to deserialize config after plugin hooks");
        }
    }
}

async fn list_skills() -> Result<Json<Vec<AvailableSkill>>> {
    Ok(Json(list_available_skills()))
}

#[derive(Debug, Serialize)]
struct LspStatus {
    servers: Vec<opencode_lsp::LspServerStatus>,
}

async fn get_lsp_status(State(state): State<Arc<ServerState>>) -> Result<Json<LspStatus>> {
    Ok(Json(LspStatus {
        servers: state.lsp_registry.status().await,
    }))
}

/// Translate the `lsp` config block into runtime server definitions. Disabled or
/// command-less entries are kept (as disabled) so status can report them; the
/// registry refuses to spawn them.
fn lsp_server_configs(config: &AppConfig) -> Vec<opencode_lsp::LspServerConfig> {
    let Some(opencode_config::LspConfig::Enabled(servers)) = &config.lsp else {
        return Vec::new();
    };
    servers
        .iter()
        .filter_map(|(id, server)| {
            let (command, args) = server.command.split_first()?;
            Some(opencode_lsp::LspServerConfig {
                id: id.clone(),
                command: command.clone(),
                args: args.to_vec(),
                extensions: server.extensions.clone(),
                env: server.env.clone().unwrap_or_default(),
                initialization_options: server
                    .initialization
                    .clone()
                    .and_then(|value| serde_json::to_value(value).ok()),
                disabled: server.disabled.unwrap_or(false),
            })
        })
        .collect()
}

/// Install the workspace's LSP definitions into the shared registry. Never fails a
/// request: an unreadable config or no `lsp` block leaves LSP off.
pub(crate) async fn configure_lsp_for_directory(
    registry: &opencode_lsp::LspClientRegistry,
    directory: &FsPath,
) {
    let Ok(config) = load_config(directory) else {
        return;
    };
    registry
        .configure(directory.to_path_buf(), lsp_server_configs(&config))
        .await;
}

#[derive(Debug, Serialize)]
struct FormatterStatus {
    formatters: Vec<String>,
}

async fn get_formatter_status() -> Result<Json<FormatterStatus>> {
    Ok(Json(FormatterStatus {
        formatters: Vec::new(),
    }))
}

#[derive(Debug, Deserialize)]
struct SetAuthRequest {
    #[serde(flatten)]
    body: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AuthStatusResponse {
    configured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderSetupInfo {
    pub authoritative_path: String,
    pub effective_provider: Option<String>,
    pub effective_model: Option<String>,
    pub selection_source: String,
    pub ollama_base_url: String,
    pub ollama_base_url_source: String,
    #[serde(default)]
    pub auth: HashMap<String, AuthStatusResponse>,
    /// Providers hidden by `disabled_providers` config (FEAT-109). Surfaced so
    /// Settings > Provider can explain why a provider is missing instead of it
    /// silently vanishing.
    #[serde(default)]
    pub disabled_providers: Vec<String>,
    /// Configured/effective selected model and fallback chain (FEAT-111).
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub fallback_models: Vec<String>,
    /// Target file the Settings hierarchy editor will persist to.
    #[serde(default)]
    pub hierarchy_config_path: String,
}

fn current_project_dir() -> Result<PathBuf> {
    std::env::current_dir().map_err(|error| ApiError::InternalError(error.to_string()))
}

fn load_runtime_config_from_disk() -> Result<AppConfig> {
    let cwd = current_project_dir()?;
    load_config(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))
}

fn load_runtime_config_with_source() -> Result<(AppConfig, Option<String>)> {
    let cwd = current_project_dir()?;
    load_config_with_source(&cwd).map_err(|error| ApiError::InternalError(error.to_string()))
}

async fn provider_auth_status_from_runtime(
    state: &ServerState,
    provider_id: &str,
    config: &AppConfig,
) -> AuthStatusResponse {
    if provider_id == "ollama" {
        return AuthStatusResponse {
            configured: true,
            auth_type: Some("local".to_string()),
            source: Some("local default".to_string()),
        };
    }

    let provider_config = config
        .provider
        .as_ref()
        .and_then(|providers| providers.get(provider_id));
    if provider_config
        .and_then(|provider| provider.api_key.as_ref())
        .is_some_and(|value| !value.trim().is_empty())
    {
        return AuthStatusResponse {
            configured: true,
            auth_type: Some("api".to_string()),
            source: Some("config file".to_string()),
        };
    }

    let env_names: &[&str] = match provider_id {
        "openai" => &["OPENAI_API_KEY"],
        "opencode-go" => &["OPENCODE_API_KEY"],
        "anthropic" => &["ANTHROPIC_API_KEY"],
        "deepseek" => &["DEEPSEEK_API_KEY"],
        "sail" => &["SAIL_RESEARCH_API_KEY", "SAIL_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "novita-ai" => &["NOVITA_API_KEY"],
        _ => &[],
    };
    let env_name = env_names
        .iter()
        .copied()
        .find(|name| {
            std::env::var(name)
                .ok()
                .is_some_and(|value| !value.trim().is_empty())
        })
        .map(str::to_string);
    if let Some(env_name) = env_name {
        return AuthStatusResponse {
            configured: true,
            auth_type: Some("api".to_string()),
            source: Some(format!("environment ({env_name})")),
        };
    }

    match state.auth_manager.get(provider_id).await {
        Some(AuthInfo::Api { .. }) => AuthStatusResponse {
            configured: true,
            auth_type: Some("api".to_string()),
            source: Some("saved auth".to_string()),
        },
        Some(AuthInfo::OAuth { .. }) => AuthStatusResponse {
            configured: true,
            auth_type: Some("oauth".to_string()),
            source: Some("saved auth".to_string()),
        },
        Some(AuthInfo::WellKnown { .. }) => AuthStatusResponse {
            configured: true,
            auth_type: Some("wellknown".to_string()),
            source: Some("managed auth".to_string()),
        },
        None => AuthStatusResponse::default(),
    }
}

fn effective_ollama_base_url(config: &AppConfig) -> (String, String) {
    if let Some(provider) = config
        .provider
        .as_ref()
        .and_then(|providers| providers.get("ollama"))
    {
        if let Some(base_url) = provider
            .base_url
            .as_ref()
            .filter(|value| !value.trim().is_empty())
        {
            return (base_url.clone(), "config file".to_string());
        }
        if let Some(options) = provider.options.as_ref() {
            for key in ["baseURL", "baseUrl", "url", "api"] {
                if let Some(value) = options.get(key).and_then(|value| value.as_str()) {
                    if !value.trim().is_empty() {
                        return (value.to_string(), format!("config file ({key})"));
                    }
                }
            }
        }
    }

    let resolution = opencode_provider::ollama::resolve(None);
    (resolution.base_url.clone(), resolution.host_label())
}

async fn effective_provider_setup(
    state: &ServerState,
    config: &AppConfig,
    model_source: Option<&str>,
) -> ProviderSetupInfo {
    effective_provider_setup_with_launch_model(
        state,
        config,
        model_source,
        state.launch_model.as_deref(),
    )
    .await
}

async fn effective_provider_setup_with_launch_model(
    state: &ServerState,
    config: &AppConfig,
    model_source: Option<&str>,
    launch_model: Option<&str>,
) -> ProviderSetupInfo {
    let (effective_provider, effective_model, selection_source) = {
        let providers = state.providers.read().unwrap();
        let resolve_from_model = |model: &str| providers.parse_model_string(model);
        if let Some(model) = launch_model {
            let model = model.trim();
            if !model.is_empty() {
                let provider_id = resolve_from_model(model)
                    .map(|(provider_id, _)| provider_id)
                    .or_else(|| {
                        model
                            .split_once('/')
                            .map(|(provider_id, _)| provider_id.to_string())
                    });
                (
                    provider_id,
                    Some(model.to_string()),
                    "launch arg (--model)".to_string(),
                )
            } else {
                (None, None, "runtime default".to_string())
            }
        } else if let Some(model) = config
            .model
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            let provider_id = resolve_from_model(model)
                .map(|(provider_id, _)| provider_id)
                .or_else(|| {
                    model
                        .split_once('/')
                        .map(|(provider_id, _)| provider_id.to_string())
                });
            let source = model_source
                .unwrap_or(MODEL_SOURCE_PROJECT_CONFIG)
                .to_string();
            (provider_id, Some(model.to_string()), source)
        } else if let Some(ollama) = providers.get_provider("ollama").ok() {
            if ollama.get_model("qwen3:30b").is_some() {
                (
                    Some("ollama".to_string()),
                    Some("ollama/qwen3:30b".to_string()),
                    "runtime default".to_string(),
                )
            } else if let Some(first) = providers.list_models().into_iter().next() {
                (
                    Some(first.provider.clone()),
                    Some(format!("{}/{}", first.provider, first.id)),
                    "runtime default".to_string(),
                )
            } else {
                (None, None, "runtime default".to_string())
            }
        } else if let Some(first) = providers.list_models().into_iter().next() {
            (
                Some(first.provider.clone()),
                Some(format!("{}/{}", first.provider, first.id)),
                "runtime default".to_string(),
            )
        } else {
            (None, None, "runtime default".to_string())
        }
    };

    let (ollama_base_url, ollama_base_url_source) = effective_ollama_base_url(config);
    let mut auth = HashMap::new();
    for provider_id in [
        "ollama",
        "openai",
        "opencode-go",
        "anthropic",
        "deepseek",
        "sail",
        "openrouter",
        "novita-ai",
    ] {
        if opencode_provider::is_provider_temporarily_hidden(provider_id) {
            continue;
        }
        auth.insert(
            provider_id.to_string(),
            provider_auth_status_from_runtime(state, provider_id, config).await,
        );
    }

    ProviderSetupInfo {
        authoritative_path: "Settings > Provider".to_string(),
        effective_provider,
        effective_model,
        selection_source,
        ollama_base_url,
        ollama_base_url_source,
        auth,
        disabled_providers: config.disabled_providers.clone(),
        model: config.model.clone(),
        fallback_models: config.fallback_models.clone(),
        hierarchy_config_path: current_project_dir()
            .map(|dir| {
                model_hierarchy_write_path(&dir)
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default(),
    }
}

async fn get_auth(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<AuthStatusResponse>> {
    let config = load_runtime_config_from_disk()?;
    let response = provider_auth_status_from_runtime(&state, &id, &config).await;
    Ok(Json(response))
}

async fn set_auth(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Json(req): Json<SetAuthRequest>,
) -> Result<Json<serde_json::Value>> {
    let auth_info = parse_auth_info_payload(req.body)
        .ok_or_else(|| ApiError::BadRequest("Invalid auth payload".to_string()))?;
    state.auth_manager.set(&id, auth_info).await;
    state
        .refresh_providers()
        .await
        .map_err(|e| ApiError::InternalError(e.to_string()))?;
    Ok(Json(serde_json::json!({ "success": true })))
}

async fn delete_auth(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    state.auth_manager.remove(&id).await;
    state
        .refresh_providers()
        .await
        .map_err(|e| ApiError::InternalError(e.to_string()))?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

fn parse_auth_info_payload(payload: serde_json::Value) -> Option<AuthInfo> {
    if let Ok(auth) = serde_json::from_value::<AuthInfo>(payload.clone()) {
        return Some(auth);
    }

    let key = payload
        .get("api_key")
        .and_then(|v| v.as_str())
        .or_else(|| payload.get("apiKey").and_then(|v| v.as_str()))
        .or_else(|| payload.get("token").and_then(|v| v.as_str()))
        .or_else(|| payload.get("key").and_then(|v| v.as_str()))
        .map(str::to_string)?;

    Some(AuthInfo::Api { key })
}

// ===========================================================================
// Plugin auth routes
// ===========================================================================

static PLUGIN_LOADER: std::sync::OnceLock<Arc<PluginLoader>> = std::sync::OnceLock::new();

/// Guards [`shutdown_plugins`] so the normal exit path and the SIGTERM/Ctrl-C
/// handler cannot both drive `PluginLoader::shutdown_all`.
static PLUGINS_SHUT_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Register the global PluginLoader so routes can access auth bridges.
/// Called once during server startup after plugins are loaded.
pub fn set_plugin_loader(loader: Arc<PluginLoader>) {
    let _ = PLUGIN_LOADER.set(loader);
}

/// Gracefully shut down every loaded plugin host.
///
/// BUG-102: `PluginLoader::shutdown_all` had no call sites, so even a clean
/// server shutdown left `plugin-host.ts` children running. Call this from the
/// server's normal exit path and from the SIGTERM/Ctrl-C handler. Idempotent:
/// only the first invocation reaches the loader.
pub async fn shutdown_plugins() {
    if PLUGINS_SHUT_DOWN.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if let Some(loader) = get_plugin_loader() {
        loader.shutdown_all().await;
    }
}

fn get_plugin_loader() -> Option<&'static Arc<PluginLoader>> {
    PLUGIN_LOADER.get()
}

/// Best-effort plugin-host child pids for FEAT-102 runtime telemetry.
pub(crate) fn plugin_child_pids() -> Vec<u32> {
    get_plugin_loader()
        .map(|loader| loader.child_pids())
        .unwrap_or_default()
}

/// Best-effort active prompt session ids. `try_read` keeps the periodic
/// telemetry sampler off the prompt hot path.
pub(crate) fn active_prompt_sessions() -> Option<Vec<String>> {
    ACTIVE_PROMPTS
        .try_read()
        .ok()
        .map(|prompts| prompts.keys().cloned().collect())
}

fn plugin_auth_routes() -> Router<Arc<ServerState>> {
    Router::new()
        .route("/auth", get(list_plugin_auth))
        .route("/{name}/auth/authorize", post(plugin_auth_authorize))
        .route("/{name}/auth/callback", post(plugin_auth_callback))
        .route("/{name}/auth/load", post(plugin_auth_load))
        .route("/{name}/auth/fetch", post(plugin_auth_fetch))
}

#[derive(Debug, Serialize)]
struct PluginAuthInfo {
    provider: String,
    methods: Vec<PluginAuthMethodInfo>,
}

#[derive(Debug, Serialize)]
struct PluginAuthMethodInfo {
    #[serde(rename = "type")]
    method_type: String,
    label: String,
}

async fn list_plugin_auth(_state: State<Arc<ServerState>>) -> Result<Json<Vec<PluginAuthInfo>>> {
    let Some(loader) = get_plugin_loader() else {
        return Ok(Json(Vec::new()));
    };

    let bridges = loader.auth_bridges().await;
    let result: Vec<PluginAuthInfo> = bridges
        .values()
        .map(|bridge| PluginAuthInfo {
            provider: bridge.provider().to_string(),
            methods: bridge
                .methods()
                .iter()
                .map(|m| PluginAuthMethodInfo {
                    method_type: m.method_type.clone(),
                    label: m.label.clone(),
                })
                .collect(),
        })
        .collect();

    Ok(Json(result))
}

#[derive(Debug, Deserialize)]
struct PluginAuthAuthorizeRequest {
    method: usize,
    #[serde(default)]
    inputs: Option<HashMap<String, String>>,
}

#[derive(Debug, Serialize)]
struct PluginAuthAuthorizeResponse {
    url: Option<String>,
    instructions: Option<String>,
    method: Option<String>,
}

async fn plugin_auth_authorize(
    _state: State<Arc<ServerState>>,
    Path(name): Path<String>,
    Json(req): Json<PluginAuthAuthorizeRequest>,
) -> Result<Json<PluginAuthAuthorizeResponse>> {
    let bridge = get_auth_bridge(&name).await?;

    let result = bridge
        .authorize(req.method, req.inputs)
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(PluginAuthAuthorizeResponse {
        url: result.url,
        instructions: result.instructions,
        method: result.method,
    }))
}

#[derive(Debug, Deserialize)]
struct PluginAuthCallbackRequest {
    code: Option<String>,
}

async fn plugin_auth_callback(
    _state: State<Arc<ServerState>>,
    Path(name): Path<String>,
    Json(req): Json<PluginAuthCallbackRequest>,
) -> Result<Json<serde_json::Value>> {
    let bridge = get_auth_bridge(&name).await?;

    let result = bridge
        .callback(req.code.as_deref())
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(result))
}

#[derive(Debug, Serialize)]
struct PluginAuthLoadResponse {
    #[serde(rename = "apiKey")]
    api_key: Option<String>,
    #[serde(rename = "hasCustomFetch")]
    has_custom_fetch: bool,
}

async fn plugin_auth_load(
    State(state): State<Arc<ServerState>>,
    Path(name): Path<String>,
) -> Result<Json<PluginAuthLoadResponse>> {
    let bridge = get_auth_bridge(&name).await?;

    let stored_auth = state
        .auth_manager
        .get(&name)
        .await
        .and_then(|auth| serde_json::to_value(auth).ok());
    let result = bridge
        .load(stored_auth)
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(PluginAuthLoadResponse {
        api_key: result.api_key,
        has_custom_fetch: result.has_custom_fetch,
    }))
}

#[derive(Debug, Deserialize)]
struct PluginAuthFetchRequest {
    url: String,
    method: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    body: Option<String>,
}

#[derive(Debug, Serialize)]
struct PluginAuthFetchResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

async fn plugin_auth_fetch(
    _state: State<Arc<ServerState>>,
    Path(name): Path<String>,
    Json(req): Json<PluginAuthFetchRequest>,
) -> Result<Json<PluginAuthFetchResponse>> {
    let bridge = get_auth_bridge(&name).await?;

    let fetch_req = opencode_plugin::subprocess::PluginFetchRequest {
        url: req.url,
        method: req.method,
        headers: req.headers,
        body: req.body,
    };

    let result = bridge
        .fetch_proxy(fetch_req)
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(PluginAuthFetchResponse {
        status: result.status,
        headers: result.headers,
        body: result.body,
    }))
}

/// Helper: look up the auth bridge for a provider name.
async fn get_auth_bridge(provider: &str) -> Result<Arc<PluginAuthBridge>> {
    let loader = get_plugin_loader()
        .ok_or_else(|| ApiError::NotFound("no plugin loader initialized".into()))?;

    loader
        .auth_bridge(provider)
        .await
        .ok_or_else(|| ApiError::NotFound(format!("no auth plugin for provider: {}", provider)))
}

#[cfg(test)]
mod delete_session_tests {
    use super::*;
    use crate::server::test_state_with_repos;
    use opencode_storage::{Database, MessageRepository, SessionRepository};

    #[tokio::test]
    async fn delete_session_removes_root_and_children_from_storage() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let state = Arc::new(test_state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        ));

        let (root_id, child_id) = {
            let mut manager = state.sessions.lock().await;
            let root = manager.create("default", ".");
            let root_id = root.id.clone();
            manager
                .get_mut(&root_id)
                .expect("root should exist")
                .add_user_message("root");
            let child = manager.create_child(&root_id).expect("child should exist");
            let child_id = child.id.clone();
            manager
                .get_mut(&child_id)
                .expect("child should exist")
                .add_user_message("child");
            (root_id, child_id)
        };

        state
            .sync_sessions_to_storage()
            .await
            .expect("seed storage should succeed");

        let result = delete_session(State(state.clone()), Path(root_id.clone()))
            .await
            .expect("explicit delete should succeed");
        assert_eq!(result.0["deleted"], serde_json::json!(true));

        let session_repo = SessionRepository::new(pool.clone());
        let message_repo = MessageRepository::new(pool.clone());
        assert!(session_repo
            .get(&root_id)
            .await
            .expect("get root")
            .is_none());
        assert!(session_repo
            .get(&child_id)
            .await
            .expect("get child")
            .is_none());
        assert!(message_repo
            .list_for_session(&root_id)
            .await
            .expect("list root messages")
            .is_empty());
        assert!(message_repo
            .list_for_session(&child_id)
            .await
            .expect("list child messages")
            .is_empty());
    }
}

#[cfg(test)]
mod session_title_tests {
    use super::*;
    use crate::server::test_state_with_repos;
    use opencode_provider::{ChatRequest, ChatResponse, ModelInfo, ProviderError, StreamResult};
    use opencode_storage::{Database, MessageRepository, SessionRepository};

    /// Provider that never answers: these tests cover the durable fallback title
    /// written at accept time, before any completion can run.
    struct FailingProvider;

    #[async_trait::async_trait]
    impl opencode_provider::Provider for FailingProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            Vec::new()
        }

        fn get_model(&self, _id: &str) -> Option<&ModelInfo> {
            None
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "title disabled in test".to_string(),
            ))
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "stream disabled in test".to_string(),
            ))
        }
    }

    /// Pretend a run already owns the session so the drain loop never starts.
    async fn pin_active(session_id: &str) {
        let mut queues = SESSION_QUEUES.lock().await;
        queues.entry(session_id.to_string()).or_default().active = true;
    }

    async fn state_with_repos() -> (Arc<ServerState>, SessionRepository) {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should init");
        let pool = db.pool().clone();
        let state = Arc::new(test_state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        ));
        (state, SessionRepository::new(pool))
    }

    #[tokio::test]
    async fn accepted_prompt_keeps_default_title_until_generation() {
        let (state, session_repo) = state_with_repos().await;
        let session_id = {
            let mut manager = state.sessions.lock().await;
            manager.create("default", ".").id.clone()
        };
        pin_active(&session_id).await;

        accept_prompt(
            &state,
            &session_id,
            "Investigate the flaky test".to_string(),
            Arc::new(FailingProvider),
            "test".to_string(),
            "test-model".to_string(),
            None,
            None,
        )
        .await
        .expect("accept should succeed");

        {
            let manager = state.sessions.lock().await;
            let session = manager.get(&session_id).expect("session should exist");
            assert!(session.is_default_title());
            assert!(!session.title.contains("Investigate the flaky test"));
            assert!(!session.is_auto_title_pending());
        }

        let stored = session_repo
            .get(&session_id)
            .await
            .expect("get stored session")
            .expect("stored session should exist");
        assert!(stored.title.starts_with("New session"));
        assert!(!stored.title.contains("Investigate the flaky test"));
    }

    #[tokio::test]
    async fn accepted_prompt_keeps_user_renamed_title() {
        let (state, _session_repo) = state_with_repos().await;
        let session_id = {
            let mut manager = state.sessions.lock().await;
            let id = manager.create("default", ".").id.clone();
            let session = manager.get_mut(&id).expect("session should exist");
            session.set_title("User chosen title");
            session.mark_title_user_owned();
            id
        };
        pin_active(&session_id).await;

        accept_prompt(
            &state,
            &session_id,
            "Investigate the flaky test".to_string(),
            Arc::new(FailingProvider),
            "test".to_string(),
            "test-model".to_string(),
            None,
            None,
        )
        .await
        .expect("accept should succeed");

        let manager = state.sessions.lock().await;
        let session = manager.get(&session_id).expect("session should exist");
        assert_eq!(session.title, "User chosen title");
        assert!(!session.is_auto_title_pending());
    }
}

#[cfg(test)]
mod subagent_child_session_tests {
    use super::*;
    use crate::server::test_state_with_repos;
    use opencode_provider::{ChatRequest, ChatResponse, ModelInfo, ProviderError, StreamResult};
    use opencode_storage::{Database, MessageRepository, SessionRepository};

    struct NoopProvider;

    #[async_trait::async_trait]
    impl opencode_provider::Provider for NoopProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            Vec::new()
        }

        fn get_model(&self, _id: &str) -> Option<&ModelInfo> {
            None
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }
    }

    async fn state_and_root() -> (Arc<ServerState>, String, SessionRepository) {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let state = Arc::new(test_state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        ));
        let root_id = {
            let mut manager = state.sessions.lock().await;
            manager.create("default", ".").id.clone()
        };
        (state, root_id, SessionRepository::new(pool))
    }

    #[tokio::test]
    async fn task_child_is_real_parent_linked_and_persisted() {
        let (state, root_id, session_repo) = state_and_root().await;

        let child_id = create_child_subagent_session(
            state.clone(),
            root_id.clone(),
            "explore".to_string(),
            Some("Investigate issue".to_string()),
            Some("provider-x:model-y".to_string()),
            vec!["todowrite".to_string()],
            "provider-x",
            "model-y",
        )
        .await
        .expect("child session should be created");

        assert!(
            !child_id.starts_with("task_"),
            "must not expose a synthetic id"
        );

        {
            let sessions = state.sessions.lock().await;
            let child = sessions.get(&child_id).expect("child should be in manager");
            assert_eq!(child.parent_id.as_deref(), Some(root_id.as_str()));
            assert_eq!(child.title, "Investigate issue (@explore subagent)");
            assert_eq!(
                child.metadata.get("agent").and_then(|v| v.as_str()),
                Some("explore")
            );
        }

        let stored = session_repo
            .get(&child_id)
            .await
            .expect("get child from storage")
            .expect("child must be persisted");
        assert_eq!(stored.parent_id.as_deref(), Some(root_id.as_str()));

        let children = session_repo
            .list_children(&root_id)
            .await
            .expect("list children");
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].id, child_id);
    }

    #[tokio::test]
    async fn nested_task_beyond_depth_is_rejected() {
        let (state, root_id, _session_repo) = state_and_root().await;

        let child_id = create_child_subagent_session(
            state.clone(),
            root_id.clone(),
            "explore".to_string(),
            Some("First".to_string()),
            None,
            Vec::new(),
            "provider-x",
            "model-y",
        )
        .await
        .expect("first child should be created");

        let result = create_child_subagent_session(
            state.clone(),
            child_id,
            "explore".to_string(),
            Some("Nested".to_string()),
            None,
            Vec::new(),
            "provider-x",
            "model-y",
        )
        .await;

        let error = result.expect_err("nested subagent must be rejected at depth 1");
        assert!(error.to_string().contains("Subagent depth limit reached"));
    }

    #[tokio::test]
    async fn unknown_task_id_errors_instead_of_creating_a_session() {
        let (state, _root_id, _session_repo) = state_and_root().await;

        let before = state.sessions.lock().await.list().len();

        let result = prompt_child_subagent(
            state.clone(),
            "ses_does_not_exist".to_string(),
            "continue".to_string(),
            Arc::new(NoopProvider),
            "provider-x",
            "model-y",
        )
        .await;

        let error = result.expect_err("unknown task_id must error");
        assert!(error.to_string().contains("Unknown subagent session"));

        let after = state.sessions.lock().await.list().len();
        assert_eq!(
            before, after,
            "no session should be created for an unknown task_id"
        );
    }

    #[tokio::test]
    async fn resolve_task_subagent_rejects_unknown_and_primary_agents() {
        let (state, root_id, _session_repo) = state_and_root().await;

        let error = resolve_task_subagent(&state, &root_id, ".", "nope")
            .await
            .expect_err("unknown agent must error");
        assert!(error
            .to_string()
            .contains("Unknown agent type: nope is not a valid agent type"));

        let error = resolve_task_subagent(&state, &root_id, ".", "build")
            .await
            .expect_err("primary agent is not a subagent");
        assert!(error.to_string().contains("Unknown agent type: build"));
    }

    #[tokio::test]
    async fn resolve_task_subagent_returns_explore_capabilities() {
        let (state, root_id, _session_repo) = state_and_root().await;

        let resolved = resolve_task_subagent(&state, &root_id, ".", "explore")
            .await
            .expect("explore should resolve");

        assert_eq!(resolved.name, "explore");
        assert!(resolved.model.is_none());
        assert!(!resolved.permits_task);
        assert!(!resolved.permits_todowrite);
    }

    #[tokio::test]
    async fn child_session_receives_parent_derived_permission_denies() {
        let (state, root_id, _session_repo) = state_and_root().await;

        let child_id = create_child_subagent_session(
            state.clone(),
            root_id.clone(),
            "explore".to_string(),
            Some("Investigate".to_string()),
            None,
            vec!["todowrite".to_string(), "task".to_string()],
            "provider-x",
            "model-y",
        )
        .await
        .expect("child session should be created");

        let sessions = state.sessions.lock().await;
        let child = sessions.get(&child_id).expect("child should exist");

        let overlay = child
            .permission
            .clone()
            .expect("child should receive a derived permission overlay");
        assert!(overlay.deny.contains(&"todowrite".to_string()));
        assert!(overlay.deny.contains(&"task".to_string()));

        let derived = child
            .metadata
            .get("subagent_permission")
            .expect("derived ruleset should be recorded");
        let rules: opencode_permission::PermissionRuleset =
            serde_json::from_value(derived.clone()).expect("derived ruleset should deserialize");
        assert!(rules.iter().any(|rule| rule.permission == "todowrite"
            && rule.action == opencode_permission::PermissionAction::Deny));
        assert!(rules.iter().any(|rule| rule.permission == "task"
            && rule.action == opencode_permission::PermissionAction::Deny));
    }

    #[tokio::test]
    async fn resolve_task_subagent_accepts_general_as_subagent() {
        let (state, root_id, _session_repo) = state_and_root().await;

        let resolved = resolve_task_subagent(&state, &root_id, ".", "general")
            .await
            .expect("general should resolve as a subagent");
        assert_eq!(resolved.name, "general");
        // `general`'s ruleset declares an explicit `todowrite` deny, which
        // mirrors the reference's "has a rule" existence check.
        assert!(resolved.permits_todowrite);
        assert!(!resolved.permits_task);
    }

    #[tokio::test]
    async fn agent_mention_names_separates_subagents_from_primaries() {
        let (subagents, non_subagents) = agent_mention_names(".");

        assert!(
            subagents.iter().any(|name| name == "explore"),
            "explore must be mentionable as a subagent"
        );
        assert!(
            subagents.iter().any(|name| name == "general"),
            "general must be mentionable as a subagent"
        );
        assert!(
            non_subagents.iter().any(|name| name == "build"),
            "build must not be mentionable as a subagent"
        );
        assert!(
            non_subagents.iter().any(|name| name == "plan"),
            "plan must not be mentionable as a subagent"
        );
    }

    #[tokio::test]
    async fn resolve_prompt_parts_routes_subagent_and_rejects_primary_mention() {
        let (subagents, non_subagents) = agent_mention_names(".");

        let parts = opencode_session::resolve_prompt_parts(
            "ask @general about this",
            FsPath::new("."),
            &subagents,
            &non_subagents,
        )
        .await
        .expect("@general must route");
        assert!(parts.iter().any(
            |part| matches!(part, opencode_session::PartInput::Agent { name } if name == "general")
        ));

        let error = opencode_session::resolve_prompt_parts(
            "ask @build about this",
            FsPath::new("."),
            &subagents,
            &non_subagents,
        )
        .await
        .expect_err("@build must not silently fall through");
        assert!(error.to_string().contains("@build"));
    }

    #[test]
    fn render_background_task_message_matches_reference() {
        assert_eq!(
            render_background_task_message("ses_1", "completed", "done it", "all good"),
            "<task id=\"ses_1\" state=\"completed\">\n<summary>done it</summary>\n<task_result>\nall good\n</task_result>\n</task>"
        );
        assert_eq!(
            render_background_task_message("ses_1", "error", "failed", "boom"),
            "<task id=\"ses_1\" state=\"error\">\n<summary>failed</summary>\n<task_error>\nboom\n</task_error>\n</task>"
        );
    }

    #[tokio::test]
    async fn inject_background_result_appends_synthetic_parent_message() {
        let (state, root_id, _session_repo) = state_and_root().await;

        inject_background_result(
            &state,
            &root_id,
            "ses_child_9",
            "completed",
            "Background task completed: Investigate",
            "the result",
        )
        .await;

        let sessions = state.sessions.lock().await;
        let parent = sessions.get(&root_id).expect("root should exist");
        let message = parent
            .messages
            .last()
            .expect("injected message should exist");
        assert!(matches!(message.role, opencode_session::MessageRole::User));
        let text = message.get_text();
        assert!(text.contains("<task id=\"ses_child_9\" state=\"completed\">"));
        assert!(text.contains("the result"));
        assert!(message.parts.iter().any(|part| matches!(
            &part.part_type,
            opencode_session::PartType::Text {
                synthetic: Some(true),
                ..
            }
        )));
    }

    #[test]
    fn abort_on_drop_cancels_unless_disarmed() {
        let token = opencode_tool::CancellationToken::new();
        drop(AbortOnDrop::new(token.clone()));
        assert!(token.is_cancelled(), "dropping an armed guard cancels");

        let token = opencode_tool::CancellationToken::new();
        let mut guard = AbortOnDrop::new(token.clone());
        guard.disarm();
        drop(guard);
        assert!(!token.is_cancelled(), "a disarmed guard must not cancel");
    }

    /// A provider that never answers, so a background run can only end via the
    /// abort token.
    struct PendingProvider;

    #[async_trait::async_trait]
    impl opencode_provider::Provider for PendingProvider {
        fn id(&self) -> &str {
            "pending"
        }

        fn name(&self) -> &str {
            "Pending"
        }

        fn models(&self) -> Vec<ModelInfo> {
            Vec::new()
        }

        fn get_model(&self, _id: &str) -> Option<&ModelInfo> {
            None
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            std::future::pending().await
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn cancelled_background_run_injects_nothing_into_the_parent() {
        let (state, root_id, _session_repo) = state_and_root().await;
        let child_id = create_child_subagent_session(
            state.clone(),
            root_id.clone(),
            "explore".to_string(),
            Some("Background".to_string()),
            None,
            Vec::new(),
            "provider-x",
            "model-y",
        )
        .await
        .expect("child session should be created");

        let before = {
            let sessions = state.sessions.lock().await;
            sessions
                .get(&root_id)
                .map(|session| session.messages.len())
                .unwrap_or_default()
        };

        let abort = opencode_tool::CancellationToken::new();
        abort.cancel();
        let (result_tx, _result_rx) = oneshot::channel();
        run_child_task(
            state.clone(),
            root_id.clone(),
            child_id.clone(),
            "Background".to_string(),
            "go".to_string(),
            Arc::new(PendingProvider),
            "provider-x".to_string(),
            "model-y".to_string(),
            abort,
            result_tx,
            Arc::new(AtomicBool::new(true)),
        )
        .await;

        let after = {
            let sessions = state.sessions.lock().await;
            sessions
                .get(&root_id)
                .map(|session| session.messages.len())
                .unwrap_or_default()
        };
        assert_eq!(
            before, after,
            "cancelled run must not inject a parent message"
        );
        assert!(
            TASK_RUNS.lock().await.get(&child_id).is_none(),
            "cancelled run must clean up its registry entry"
        );
    }
}

#[cfg(test)]
mod persistence_fingerprint_tests {
    use super::*;

    #[test]
    fn fingerprint_changes_when_in_flight_text_grows() {
        let mut session = opencode_session::Session::new("proj", ".");
        session.add_user_message("do something");
        session.add_assistant_message().add_text("partial");

        let before = session_content_fingerprint(&session);
        session
            .messages
            .last_mut()
            .expect("assistant message")
            .add_text(" more");
        let after = session_content_fingerprint(&session);

        assert_ne!(
            before, after,
            "fingerprint must change when in-flight assistant text grows"
        );
    }

    #[test]
    fn fingerprint_changes_when_message_count_grows() {
        let mut session = opencode_session::Session::new("proj", ".");
        let before = session_content_fingerprint(&session);
        session.add_user_message("hello");
        let after = session_content_fingerprint(&session);
        assert_ne!(before, after);
    }
}

#[cfg(test)]
mod variant_listing_tests {
    use super::*;

    fn reasoning_model(id: &str) -> ModelsDevInfo {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": id,
            "reasoning": true,
            "limit": {"context": 1_048_576, "output": 393_216}
        }))
        .expect("model fixture parses")
    }

    #[test]
    fn deepseek_lists_live_reasoning_efforts() {
        assert_eq!(
            synthetic_variant_names("deepseek", &reasoning_model("deepseek-flash")),
            vec!["low", "high", "max"]
        );
        assert_eq!(
            synthetic_variant_names("deepseek", &reasoning_model("deepseek-v4-pro")),
            vec!["low", "high", "max"]
        );
    }

    #[test]
    fn deepseek_models_via_other_providers_keep_their_policy() {
        assert_eq!(
            synthetic_variant_names("openrouter", &reasoning_model("deepseek/deepseek-v4-pro")),
            vec!["low", "medium", "high"]
        );
    }

    #[test]
    fn opencode_gateways_keep_deepseek_efforts() {
        for provider in ["opencode", "opencode-go"] {
            assert_eq!(
                synthetic_variant_names(provider, &reasoning_model("deepseek-v4.1-flash")),
                vec!["low", "high", "max"]
            );
        }
        // Non-DeepSeek models on the gateway keep the generic set.
        assert_eq!(
            synthetic_variant_names("opencode-go", &reasoning_model("gpt-5.5")),
            vec!["low", "medium", "high"]
        );
    }

    #[test]
    fn deepseek_variant_names_match_the_canonical_catalog() {
        let expected: Vec<String> = opencode_provider::deepseek::DEEPSEEK_REASONING_EFFORTS
            .iter()
            .map(|effort| (*effort).to_string())
            .collect();
        assert_eq!(
            synthetic_variant_names("deepseek", &reasoning_model("deepseek-flash")),
            expected
        );
        for provider in ["opencode", "opencode-go"] {
            assert_eq!(
                synthetic_variant_names(provider, &reasoning_model("deepseek-v4.1-flash")),
                expected
            );
        }
    }
}

#[cfg(test)]
mod session_recorded_model_tests {
    use super::*;

    fn assistant_with_model(
        session_id: &str,
        provider: &str,
        model: &str,
    ) -> opencode_session::SessionMessage {
        let mut message = opencode_session::SessionMessage::assistant(session_id);
        message
            .metadata
            .insert("model_provider".to_string(), serde_json::json!(provider));
        message
            .metadata
            .insert("model_id".to_string(), serde_json::json!(model));
        message
    }

    #[test]
    fn uses_the_newest_recorded_turn() {
        let mut session = opencode_session::Session::new("p", ".");
        session.messages.push(assistant_with_model(
            &session.id,
            "ollama",
            "inkling-2-mini:latest",
        ));
        // Tool-output assistant messages carry no model and must be skipped.
        session
            .messages
            .push(opencode_session::SessionMessage::assistant(&session.id));
        session.messages.push(assistant_with_model(
            &session.id,
            "opencode-go",
            "iceman-contributor-free",
        ));

        assert_eq!(
            session_recorded_model(&session).as_deref(),
            Some("opencode-go/iceman-contributor-free")
        );
    }

    #[test]
    fn returns_none_when_no_turn_recorded_a_model() {
        let mut session = opencode_session::Session::new("p", ".");
        session
            .messages
            .push(opencode_session::SessionMessage::user(&session.id, "hi"));
        assert_eq!(session_recorded_model(&session), None);
    }
}

#[cfg(test)]
mod message_page_usage_tests {
    use super::*;
    use crate::server::test_state_with_repos;
    use opencode_storage::{Database, MessageRepository, SessionRepository};

    #[tokio::test]
    async fn message_page_preserves_assistant_token_usage() {
        let db = Database::in_memory()
            .await
            .expect("in-memory db should initialize");
        let pool = db.pool().clone();
        let state = Arc::new(test_state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool.clone()),
        ));
        let session_id = {
            let mut manager = state.sessions.lock().await;
            let id = manager.create("default", ".").id.clone();
            let session = manager.get_mut(&id).expect("session should exist");
            session.add_user_message("hello");
            let assistant = session.add_assistant_message();
            assistant.add_text("hi");
            let created = assistant.created_at.timestamp_millis();
            assistant.usage = Some(opencode_session::MessageUsage {
                input_tokens: 900,
                output_tokens: 300,
                reasoning_tokens: 10,
                cache_write_tokens: 20,
                cache_read_tokens: 30,
                total_cost: 0.5,
            });
            assistant.metadata.insert(
                "completed_at".to_string(),
                serde_json::json!(created + 5_000),
            );
            assistant
                .metadata
                .insert("perf_tok_per_s".to_string(), serde_json::json!(60.0));
            id
        };

        let Json(page) = list_message_page(
            State(state.clone()),
            Path(session_id),
            Query(MessagePageQuery {
                limit: Some(10),
                before: None,
                after: None,
                around: None,
            }),
        )
        .await
        .expect("paged transcript should load");

        let assistant = page
            .messages
            .iter()
            .find(|message| message.role == "assistant")
            .expect("assistant message must be present");
        assert_eq!(assistant.tokens.input, 900);
        assert_eq!(assistant.tokens.output, 300);
        assert_eq!(assistant.tokens.reasoning, 10);
        assert_eq!(assistant.tokens.cache_write, 20);
        assert_eq!(assistant.tokens.cache_read, 30);
        assert_eq!(assistant.cost, 0.5);
        assert_eq!(assistant.tok_per_s, Some(60.0));
        assert!(assistant.completed_at.is_some());
    }
}

#[cfg(test)]
mod session_run_status_tests {
    use super::*;
    use crate::server::test_state_with_repos;
    use opencode_storage::{Database, MessageRepository, SessionRepository};

    #[tokio::test]
    async fn set_session_run_status_persists_and_merges_durable_markers() {
        let db = Database::in_memory().await.expect("in-memory db");
        let pool = db.pool().clone();
        let state = Arc::new(test_state_with_repos(
            SessionRepository::new(pool.clone()),
            MessageRepository::new(pool),
        ));
        let id = {
            let mut sessions = state.sessions.lock().await;
            sessions.create("default", ".").id.clone()
        };

        set_session_run_status(&state, &id, SessionRunStatus::Busy).await;
        let runs = state
            .session_run_repo
            .as_ref()
            .expect("run repo")
            .list_live_runs()
            .await
            .expect("list live runs");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].session_id, id);
        assert_eq!(runs[0].status, "busy");

        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(!map[&id].idle);
        assert!(map[&id].busy);
        assert!(map[&id].loading, "busy run is loading before first token");

        set_session_run_status(
            &state,
            &id,
            SessionRunStatus::Queued {
                position: 1,
                depth: 2,
            },
        )
        .await;
        let runs = state
            .session_run_repo
            .as_ref()
            .expect("run repo")
            .list_live_runs()
            .await
            .expect("list live runs");
        assert_eq!(runs[0].status, "queued");
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(map[&id].loading, "queued run is loading");

        set_session_run_status(&state, &id, SessionRunStatus::Idle).await;
        let runs = state
            .session_run_repo
            .as_ref()
            .expect("run repo")
            .list_live_runs()
            .await
            .expect("list live runs");
        assert!(runs.is_empty());
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(map[&id].idle);
        assert!(!map[&id].busy);
        assert!(!map[&id].loading, "idle session is not loading");
        let serialized = serde_json::to_value(&map[&id]).expect("serialize status");
        assert!(
            serialized.get("loading").is_some(),
            "loading must always be serialized: {serialized}"
        );

        // Simulate a running session owned by another local server: only the
        // durable row exists in this server's storage view.
        state
            .session_run_repo
            .as_ref()
            .expect("run repo")
            .mark_running(&id, std::process::id(), "busy")
            .await
            .expect("mark running");
        let Json(map) = session_status(State(state)).await.expect("session status");
        assert!(!map[&id].idle);
        assert!(map[&id].busy);
        assert!(
            map[&id].loading,
            "durable merged run participates in loading"
        );
    }

    fn question(request_id: &str, session_id: &str) -> QuestionInfo {
        QuestionInfo {
            id: request_id.to_string(),
            session_id: session_id.to_string(),
            questions: vec![QuestionPromptInfo {
                question: "Proceed?".to_string(),
                header: "Confirm".to_string(),
                options: Vec::new(),
                multiple: false,
                custom: true,
            }],
        }
    }

    fn permission(request_id: &str, session_id: &str) -> PermissionRequestInfo {
        PermissionRequestInfo {
            id: request_id.to_string(),
            session_id: session_id.to_string(),
            permission: "external_directory".to_string(),
            patterns: vec!["/etc/*".to_string()],
            tool: "read".to_string(),
            input: serde_json::json!({"file_path": "/etc/hostname"}),
            message: "external_directory: /etc/*".to_string(),
        }
    }

    #[tokio::test]
    async fn loading_clears_when_parked_on_pending_input_in_session_scope() {
        let state = Arc::new(ServerState::new());
        let (parent, child) = {
            let mut sessions = state.sessions.lock().await;
            let parent = sessions.create("default", ".").id;
            let child = sessions.create_child(&parent).expect("child session").id;
            (parent, child)
        };
        let question_id = format!("test-loading-question-{}", uuid::Uuid::new_v4());
        let permission_id = format!("test-loading-permission-{}", uuid::Uuid::new_v4());

        set_session_run_status(&state, &parent, SessionRunStatus::Busy).await;
        set_session_run_status(&state, &child, SessionRunStatus::Busy).await;
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(map[&parent].loading);
        assert!(map[&child].loading);

        QUESTION_REQUESTS
            .write()
            .await
            .insert(question_id.clone(), question(&question_id, &parent));
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(!map[&parent].loading, "own pending question parks run");
        assert!(
            map[&child].loading,
            "child is not parked by parent question"
        );
        QUESTION_REQUESTS.write().await.remove(&question_id);
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(
            map[&parent].loading,
            "resolved question re-activates loading"
        );

        QUESTION_REQUESTS
            .write()
            .await
            .insert(question_id.clone(), question(&question_id, &child));
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(
            !map[&parent].loading,
            "descendant pending question parks the parent scope"
        );
        assert!(!map[&child].loading);
        QUESTION_REQUESTS.write().await.remove(&question_id);

        PERMISSION_REQUESTS
            .write()
            .await
            .insert(permission_id.clone(), permission(&permission_id, &child));
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(
            !map[&parent].loading,
            "descendant pending permission parks the parent scope"
        );
        assert!(!map[&child].loading);
        PERMISSION_REQUESTS.write().await.remove(&permission_id);
        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        assert!(map[&parent].loading);
        assert!(map[&child].loading);

        set_session_run_status(
            &state,
            &parent,
            SessionRunStatus::Retry {
                attempt: 2,
                message: "rate limited".to_string(),
                next: 1234,
            },
        )
        .await;
        let Json(map) = session_status(State(state)).await.expect("session status");
        assert_eq!(map[&parent].status, "retry");
        assert!(map[&parent].loading, "retry is a non-idle loading run");
    }
}

#[cfg(test)]
mod run_visibility_tests {
    use super::*;
    use opencode_provider::{ChatRequest, ChatResponse, ModelInfo, ProviderError, StreamResult};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn test_model(provider: &str, id: &str) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            name: id.to_string(),
            provider: provider.to_string(),
            context_window: 8192,
            max_output_tokens: 1024,
            supports_vision: false,
            supports_tools: false,
            cost_per_million_input: 0.0,
            cost_per_million_output: 0.0,
        }
    }

    /// Stream blocks until the test releases the gate, then fails with an
    /// auth error so the run is observable before its first token and ends in
    /// a surfaced provider failure.
    struct GatedFailProvider {
        model: ModelInfo,
        gate: Arc<tokio::sync::Semaphore>,
        calls: AtomicUsize,
    }

    impl GatedFailProvider {
        fn new(gate: Arc<tokio::sync::Semaphore>) -> Self {
            Self {
                model: test_model("test", "fail-model"),
                gate,
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl opencode_provider::Provider for GatedFailProvider {
        fn id(&self) -> &str {
            "test"
        }

        fn name(&self) -> &str {
            "Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            if request.system.as_deref() == Some(opencode_core::SESSION_TITLE_PROMPT) {
                return Ok(Box::pin(futures::stream::empty()));
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            let permit = self.gate.acquire().await.expect("gate is never closed");
            permit.forget();
            Err(ProviderError::AuthError("invalid api key".to_string()))
        }
    }

    async fn state_with_fail_provider(
        gate: Arc<tokio::sync::Semaphore>,
    ) -> (Arc<ServerState>, String, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("ort-run-vis-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp session dir");
        let state = Arc::new(ServerState::new());
        state
            .providers
            .write()
            .unwrap()
            .register_arc(Arc::new(GatedFailProvider::new(gate)));
        let session_id = state
            .sessions
            .lock()
            .await
            .create("default", dir.to_string_lossy())
            .id;
        (state, session_id, dir)
    }

    async fn wait_until_idle(state: &Arc<ServerState>, session_id: &str) {
        for _ in 0..500 {
            let Json(map) = session_status(State(state.clone()))
                .await
                .expect("session status");
            if map.get(session_id).is_some_and(|info| info.idle) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("session did not return to idle");
    }

    #[tokio::test]
    async fn accepted_prompt_is_visible_before_first_token_then_failure_surfaces() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let (state, session_id, dir) = state_with_fail_provider(gate.clone()).await;

        let accepted = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(SessionPromptRequest {
                message: Some("hello".to_string()),
                model: Some("test/fail-model".to_string()),
                variant: None,
                agent: None,
                command: None,
                arguments: None,
                parts: None,
            }),
        )
        .await
        .expect("prompt accepted");
        assert_eq!(accepted.0["status"], "started");

        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        let info = &map[&session_id];
        assert!(!info.idle, "accepted prompt must not look idle");
        assert!(info.busy);
        assert!(info.loading, "busy run is loading before first token");
        assert_eq!(info.status, "busy");

        gate.add_permits(1);
        wait_until_idle(&state, &session_id).await;

        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        let info = &map[&session_id];
        assert!(info.idle);
        assert!(!info.busy);
        assert!(!info.loading, "terminal failure must clear loading");

        let sessions = state.sessions.lock().await;
        let session = sessions.get(&session_id).expect("session exists");
        let assistant = session
            .messages
            .iter()
            .rev()
            .find(|message| message.role == opencode_session::MessageRole::Assistant)
            .expect("failed run must leave a visible assistant error");
        assert_eq!(
            assistant
                .metadata
                .get("finish_reason")
                .and_then(|value| value.as_str()),
            Some("error")
        );
        assert!(assistant
            .metadata
            .get("error")
            .and_then(|value| value.as_str())
            .is_some_and(|err| err.contains("invalid api key")));
        assert!(
            assistant.get_text().contains("Provider error:"),
            "visible provider error missing: {}",
            assistant.get_text()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn queued_and_abort_transitions_keep_status_truthful() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let (state, session_id, dir) = state_with_fail_provider(gate).await;

        let first = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(SessionPromptRequest {
                message: Some("first".to_string()),
                model: Some("test/fail-model".to_string()),
                variant: None,
                agent: None,
                command: None,
                arguments: None,
                parts: None,
            }),
        )
        .await
        .expect("first prompt accepted");
        assert_eq!(first.0["status"], "started");

        let second = session_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(SessionPromptRequest {
                message: Some("second".to_string()),
                model: Some("test/fail-model".to_string()),
                variant: None,
                agent: None,
                command: None,
                arguments: None,
                parts: None,
            }),
        )
        .await
        .expect("second prompt accepted");
        assert_eq!(second.0["status"], "queued");

        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        let info = &map[&session_id];
        assert_eq!(info.status, "queued");
        assert!(info.busy);
        assert!(info.loading, "queued run is visible as loading");
        assert_eq!(info.position, Some(2));

        let second_id = second.0["message_id"].as_str().unwrap().to_string();
        let cancelled = cancel_queued_prompt(
            State(state.clone()),
            Path(session_id.clone()),
            Json(CancelQueuedPromptRequest {
                message_id: second_id,
            }),
        )
        .await
        .expect("cancel queued prompt");
        assert_eq!(cancelled.0["cancelled"], true);

        let Json(map) = session_status(State(state.clone()))
            .await
            .expect("session status");
        let info = &map[&session_id];
        assert_eq!(info.status, "busy", "active run resumes busy after cancel");
        assert!(info.loading);

        let aborted = abort_session(State(state.clone()), Path(session_id.clone()))
            .await
            .expect("abort session");
        assert_eq!(aborted.0["aborted"], true);
        wait_until_idle(&state, &session_id).await;

        let Json(map) = session_status(State(state)).await.expect("session status");
        let info = &map[&session_id];
        assert!(info.idle);
        assert!(!info.busy);
        assert!(!info.loading, "aborted run clears loading");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tui_close_tests {
    use super::*;
    use opencode_provider::{
        ChatRequest, ChatResponse, ModelInfo, Provider, ProviderError, StreamResult,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct CloseTestProvider;

    #[async_trait::async_trait]
    impl Provider for CloseTestProvider {
        fn id(&self) -> &str {
            "close-test"
        }

        fn name(&self) -> &str {
            "Close Test"
        }

        fn models(&self) -> Vec<ModelInfo> {
            Vec::new()
        }

        fn get_model(&self, _id: &str) -> Option<&ModelInfo> {
            None
        }

        async fn chat(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }

        async fn chat_stream(
            &self,
            _request: ChatRequest,
        ) -> std::result::Result<StreamResult, ProviderError> {
            Err(ProviderError::InvalidRequest("unused".to_string()))
        }
    }

    fn close_test_provider() -> Arc<dyn Provider> {
        Arc::new(CloseTestProvider)
    }

    async fn state_with_root_session() -> (Arc<ServerState>, String) {
        let state = Arc::new(ServerState::new());
        let session = state
            .sessions
            .lock()
            .await
            .create("default", "/tmp/feat105-close-test");
        (state, session.id)
    }

    #[tokio::test]
    async fn close_rejects_unknown_session() {
        let state = Arc::new(ServerState::new());
        let error = close_session(State(state), Path("ses_missing".to_string()))
            .await
            .expect_err("unknown session must fail");
        assert!(matches!(error, ApiError::SessionNotFound(id) if id == "ses_missing"));
    }

    #[tokio::test]
    async fn close_rejects_child_session() {
        let (state, root_id) = state_with_root_session().await;
        let child_id = state
            .sessions
            .lock()
            .await
            .create_child(&root_id)
            .expect("child session")
            .id;

        let error = close_session(State(state), Path(child_id))
            .await
            .expect_err("child session must be rejected");
        assert!(matches!(error, ApiError::BadRequest(_)));
    }

    #[tokio::test]
    async fn close_broadcasts_tui_exit_clears_queue_and_preserves_session() {
        let (state, session_id) = state_with_root_session().await;

        let queued = opencode_session::SessionMessage::user(&session_id, "queued prompt");
        let queued_id = queued.id.clone();
        {
            let mut sessions = state.sessions.lock().await;
            sessions
                .get_mut(&session_id)
                .expect("root session")
                .messages
                .push(queued);
        }
        {
            let mut queues = SESSION_QUEUES.lock().await;
            let queue = queues.entry(session_id.clone()).or_default();
            queue.active = true;
            queue.pending.push_back(PendingPrompt {
                message_id: queued_id.clone(),
                prompt_text: "queued prompt".to_string(),
                parts: Vec::new(),
                provider: close_test_provider(),
                provider_id: "close-test".to_string(),
                model_id: "model".to_string(),
                variant: None,
                agent: None,
            });
        }

        let mut events = state.event_bus.subscribe();
        let response = close_session(State(state.clone()), Path(session_id.clone()))
            .await
            .expect("close succeeds");
        let body = response.0;
        assert_eq!(body["ok"], true);
        assert_eq!(body["closing"], true);
        assert_eq!(body["session_id"], session_id);

        let mut saw_tui_exit = false;
        while let Ok(event) = events.try_recv() {
            let value: serde_json::Value = serde_json::from_str(&event).expect("json event");
            if value["type"] == "tui.exit" {
                assert_eq!(value["sessionID"], session_id);
                saw_tui_exit = true;
            }
        }
        assert!(
            saw_tui_exit,
            "close must broadcast tui.exit for the session"
        );

        assert!(
            SESSION_QUEUES
                .lock()
                .await
                .get(&session_id)
                .is_some_and(|queue| queue.pending.is_empty()),
            "close must clear queued prompts through abort"
        );
        {
            let sessions = state.sessions.lock().await;
            let session = sessions
                .get(&session_id)
                .expect("session data must be preserved after close");
            assert!(
                !session
                    .messages
                    .iter()
                    .any(|message| message.id == queued_id),
                "cleared queued prompt message must be removed"
            );
        }
        state.cancel_tui_close_fallbacks();
        SESSION_QUEUES.lock().await.remove(&session_id);
    }

    #[tokio::test]
    async fn repeated_close_is_idempotent_and_schedules_one_fallback() {
        let (state, session_id) = state_with_root_session().await;
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_hook = calls.clone();
        state
            .set_tui_close_shutdown_hook(Arc::new(move || {
                calls_for_hook.fetch_add(1, Ordering::SeqCst);
            }))
            .await;
        state.set_tui_close_grace(Duration::from_millis(20)).await;

        let first = close_session(State(state.clone()), Path(session_id.clone()))
            .await
            .expect("first close");
        let second = close_session(State(state.clone()), Path(session_id.clone()))
            .await
            .expect("second close");
        for body in [first.0, second.0] {
            assert_eq!(body["ok"], true);
            assert_eq!(body["closing"], true);
            assert_eq!(body["session_id"], session_id);
        }

        for _ in 0..100 {
            if calls.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "repeated close must schedule only one fallback shutdown"
        );
    }

    #[tokio::test]
    async fn normal_server_stop_cancels_pending_fallback() {
        let (state, session_id) = state_with_root_session().await;
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_hook = calls.clone();
        state
            .set_tui_close_shutdown_hook(Arc::new(move || {
                calls_for_hook.fetch_add(1, Ordering::SeqCst);
            }))
            .await;
        state.set_tui_close_grace(Duration::from_millis(80)).await;

        let _ = close_session(State(state.clone()), Path(session_id))
            .await
            .expect("close succeeds");
        state.cancel_tui_close_fallbacks();
        tokio::time::sleep(Duration::from_millis(140)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "cancelled fallback must not invoke the shutdown hook"
        );
    }
}
