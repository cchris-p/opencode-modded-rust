use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;

use base64::Engine;
use futures::StreamExt;
use opencode_plugin::{HookContext, HookEvent};
use opencode_provider::transform::{apply_caching, ProviderType};
use opencode_provider::{
    stream_budget_from_env, stream_idle_timeout_from_env, with_idle_timeout, with_stream_budget,
    ChatRequest, ChatResponse, Content, ContentPart, Message, Provider, ProviderError, Role,
    StreamEvent, ToolDefinition,
};

use crate::compaction::ModelLimits;
use crate::message_v2::{
    AssistantTime, AssistantTokens, CacheTokens, CompactionPart as V2CompactionPart, MessageInfo,
    MessagePath, MessageWithParts, ModelRef as V2ModelRef, Part as V2Part, StepFinishPart,
    StepStartPart, StepTokens, UserTime,
};
use crate::summary::{summarize_into_session, SummarizeInput};
use crate::system::SystemPrompt;
use crate::{MessageRole, PartType, Session, SessionMessage, SessionStateManager};

/// Cross-step repetition guard threshold: this many identical
/// `(tool, canonical input)` calls in a row ends the turn.
const REPETITION_GUARD_THRESHOLD: usize = 3;

/// Total repetition-guard trips in this process (the shim firing counter).
pub fn repetition_guard_trips() -> u64 {
    opencode_tool::shims::firing_count(opencode_tool::shims::Shim::RepetitionGuard)
}

/// Rolling window of completed tool calls for the live repetition guard.
///
/// It only trips when the same `(tool, canonical input)` repeats
/// `REPETITION_GUARD_THRESHOLD` times in a row; three calls with different
/// inputs (for example three `write`s) are never blocked.
#[derive(Debug, Default)]
struct RepetitionGuard {
    recent: VecDeque<(String, String)>,
}

fn retrieval_fallback_reason_label(
    reason: Option<opencode_types::RetrievalFallbackReason>,
) -> &'static str {
    use opencode_types::RetrievalFallbackReason;
    match reason {
        None => "none",
        Some(RetrievalFallbackReason::UnsupportedLanguage) => "unsupported_language",
        Some(RetrievalFallbackReason::NoMatches) => "no_matches",
        Some(RetrievalFallbackReason::ProviderUnavailable) => "provider_unavailable",
        Some(RetrievalFallbackReason::StaleMap) => "stale_map",
    }
}

fn retrieval_skip_reason_label(
    profile_present: bool,
    activated: bool,
    text_retrieval_active: bool,
) -> Option<&'static str> {
    if !profile_present || activated {
        return None;
    }
    Some(if text_retrieval_active {
        "no_objective"
    } else {
        "no_seeds"
    })
}

fn write_retrieval_message_metadata(
    msg: &mut SessionMessage,
    profile_name: &str,
    activated: bool,
    text_retrieval_active: bool,
    response: Option<&opencode_types::RetrievalResponse>,
) {
    msg.metadata.insert(
        "retrieval_activated".to_string(),
        serde_json::json!(activated),
    );
    msg.metadata.insert(
        "retrieval_profile".to_string(),
        serde_json::json!(profile_name),
    );
    let provider = response
        .map(|response| response.provider.as_str())
        .unwrap_or("none");
    msg.metadata.insert(
        "retrieval_provider".to_string(),
        serde_json::json!(provider),
    );
    if let Some(skip_reason) = retrieval_skip_reason_label(true, activated, text_retrieval_active) {
        msg.metadata.insert(
            "retrieval_skip_reason".to_string(),
            serde_json::json!(skip_reason),
        );
    }
    if let Some(response) = response {
        msg.metadata.insert(
            "retrieval_representation".to_string(),
            serde_json::to_value(response.representation).unwrap_or(serde_json::Value::Null),
        );
        let candidates: Vec<String> = response
            .candidates
            .iter()
            .map(|candidate| candidate.path.clone())
            .collect();
        msg.metadata.insert(
            "retrieval_candidates".to_string(),
            serde_json::json!(candidates),
        );
        msg.metadata.insert(
            "retrieval_fallback_reason".to_string(),
            serde_json::json!(retrieval_fallback_reason_label(response.fallback_reason)),
        );
        if let Some(freshness) = response.freshness {
            msg.metadata.insert(
                "retrieval_freshness".to_string(),
                serde_json::json!(crate::retrieval::freshness_label(freshness)),
            );
        }
    } else if activated {
        msg.metadata.insert(
            "retrieval_fallback_reason".to_string(),
            serde_json::json!(retrieval_fallback_reason_label(Some(
                opencode_types::RetrievalFallbackReason::ProviderUnavailable
            ))),
        );
    }
}

impl RepetitionGuard {
    fn observe(&mut self, tool_name: &str, input: &serde_json::Value) -> bool {
        self.recent
            .push_back((tool_name.to_string(), canonical_tool_input(input)));
        while self.recent.len() > REPETITION_GUARD_THRESHOLD {
            self.recent.pop_front();
        }
        if self.recent.len() < REPETITION_GUARD_THRESHOLD {
            return false;
        }
        let first = self.recent.front().expect("repetition window is non-empty");
        self.recent.iter().all(|entry| entry == first)
    }
}

fn canonical_tool_input(input: &serde_json::Value) -> String {
    serde_json::to_string(input).unwrap_or_default()
}

#[derive(Debug, Clone)]
pub struct PromptInput {
    pub session_id: String,
    pub message_id: Option<String>,
    pub model: Option<ModelRef>,
    pub agent: Option<String>,
    pub no_reply: bool,
    pub system: Option<String>,
    pub variant: Option<String>,
    pub parts: Vec<PartInput>,
    pub tools: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone)]
pub struct ModelRef {
    pub provider_id: String,
    pub model_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PartInput {
    Text {
        text: String,
    },
    File {
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
    },
    Agent {
        name: String,
    },
    Subtask {
        prompt: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        agent: String,
    },
}

impl TryFrom<serde_json::Value> for PartInput {
    type Error = String;

    fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
        serde_json::from_value(value).map_err(|e| format!("Invalid PartInput: {}", e))
    }
}

impl PartInput {
    /// Parse a JSON array of parts into a Vec<PartInput>, skipping invalid entries.
    pub fn parse_array(value: &serde_json::Value) -> Vec<PartInput> {
        match value.as_array() {
            Some(arr) => arr
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect(),
            None => Vec::new(),
        }
    }
}

struct PromptState {
    cancel_token: CancellationToken,
}

#[derive(Debug, Clone)]
struct PendingSubtask {
    part_index: usize,
    subtask_id: String,
    agent: String,
    prompt: String,
    description: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
struct PersistedSubsession {
    agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default)]
    disabled_tools: Vec<String>,
    #[serde(default)]
    history: Vec<PersistedSubsessionTurn>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PersistedSubsessionTurn {
    prompt: String,
    output: String,
}

/// LLM parameters derived from agent configuration.
#[derive(Debug, Clone, Default)]
pub struct AgentParams {
    pub max_tokens: Option<u64>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    /// Maximum model steps for a single turn. `None` means no step cap, matching
    /// reference opencode; the wall-clock run budget remains the runaway
    /// backstop. A configured finite limit ends the turn with a visible terminal
    /// message instead of silently stopping.
    pub max_steps: Option<u32>,
}

/// An incremental text/reasoning append emitted while a turn streams.
///
/// `offset` is the byte offset in the target part where `delta` begins. It lets a
/// consumer apply the delta idempotently: if it already holds more of the part
/// (for example after a full-session refetch), it skips the overlapping prefix
/// instead of duplicating text. This matches vanilla's `message.part.delta`
/// event, which carries `{ sessionID, messageID, partID, field, delta }`.
#[derive(Debug, Clone)]
pub struct SessionDelta {
    pub session_id: String,
    pub message_id: String,
    /// `"text"` or `"reasoning"`.
    pub field: String,
    pub offset: usize,
    pub delta: String,
}

/// Update delivered to a [`SessionUpdateHook`].
///
/// `Snapshot` carries the whole session (structural state and reconciliation);
/// `Delta` carries a single incremental append for token-rate rendering. Both
/// travel through one hook so a consumer observes them in emission order.
#[derive(Debug, Clone)]
pub enum SessionUpdate {
    Snapshot(Box<Session>),
    Delta(SessionDelta),
}

pub type SessionUpdateHook = Arc<dyn Fn(SessionUpdate) + Send + Sync + 'static>;

/// One queued prompt handed to the running turn at a step boundary (BUG-079
/// step-boundary steering). The server owns queue membership and only returns
/// a prompt compatible with the active run.
#[derive(Debug, Clone)]
pub struct SteerInput {
    pub message_id: String,
    /// Canonical accept-time materialized user message from shared session
    /// state. The runner must adopt this exact message (including its part ids)
    /// instead of creating a second user message for a steered prompt.
    pub materialized: SessionMessage,
    pub parts: Vec<PartInput>,
    pub model: Option<ModelRef>,
    pub agent: Option<String>,
    pub variant: Option<String>,
}

/// Async callback the server supplies so the runner can pull the next
/// compatible queued prompt at a step boundary. `None` means no prompt is
/// ready (or none is compatible) and the turn continues normally.
pub type QueueHandoff = Arc<
    dyn Fn() -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Option<SteerInput>> + Send + 'static>,
        > + Send
        + Sync
        + 'static,
>;

pub struct SessionPrompt {
    state: Arc<Mutex<HashMap<String, PromptState>>>,
    session_state: Arc<RwLock<SessionStateManager>>,
    mcp_clients: Option<Arc<opencode_mcp::McpClientRegistry>>,
    lsp_registry: Option<Arc<opencode_lsp::LspClientRegistry>>,
    ask_callback: Option<opencode_tool::AskCallback>,
    ask_question_callback: Option<opencode_tool::QuestionCallback>,
    create_subsession_callback: Option<opencode_tool::CreateSubsessionCallback>,
    prompt_subsession_callback: Option<opencode_tool::PromptSubsessionCallback>,
    background_subsession_callback: Option<opencode_tool::BackgroundSubsessionCallback>,
    experimental_background_subagents: bool,
    resolve_subagent_callback: Option<opencode_tool::ResolveSubagentCallback>,
    session_inspect_callback: Option<opencode_tool::SessionInspectCallback>,
    workspace_intelligence_policy: opencode_scopemux::WorkspaceIntelligencePolicy,
    title_provider: Option<Arc<dyn Provider>>,
    title_model_id: Option<String>,
}

impl SessionPrompt {
    pub fn new(session_state: Arc<RwLock<SessionStateManager>>) -> Self {
        Self {
            state: Arc::new(Mutex::new(HashMap::new())),
            session_state,
            mcp_clients: None,
            lsp_registry: None,
            ask_callback: None,
            ask_question_callback: None,
            create_subsession_callback: None,
            prompt_subsession_callback: None,
            background_subsession_callback: None,
            experimental_background_subagents: false,
            resolve_subagent_callback: None,
            session_inspect_callback: None,
            workspace_intelligence_policy:
                opencode_scopemux::WorkspaceIntelligencePolicy::qwen_experiment(),
            title_provider: None,
            title_model_id: None,
        }
    }

    /// Override the provider/model used for automatic title generation. Callers
    /// resolve the small/utility model from config or the provider registry;
    /// when unset, title generation falls back to the session's model.
    pub fn with_title_model(
        mut self,
        provider: Arc<dyn Provider>,
        model_id: impl Into<String>,
    ) -> Self {
        self.title_provider = Some(provider);
        self.title_model_id = Some(model_id.into());
        self
    }

    pub fn with_mcp_clients(mut self, clients: Arc<opencode_mcp::McpClientRegistry>) -> Self {
        self.mcp_clients = Some(clients);
        self
    }

    pub fn with_lsp_registry(mut self, registry: Arc<opencode_lsp::LspClientRegistry>) -> Self {
        self.lsp_registry = Some(registry);
        self
    }

    pub fn with_ask_callback(mut self, callback: opencode_tool::AskCallback) -> Self {
        self.ask_callback = Some(callback);
        self
    }

    pub fn with_ask_question_callback(mut self, callback: opencode_tool::QuestionCallback) -> Self {
        self.ask_question_callback = Some(callback);
        self
    }

    /// Install a server-owned child-session factory. When set, the `task` tool
    /// creates a real, persisted child session instead of an in-memory
    /// `task_*` subsession. The in-memory callbacks remain the fallback for
    /// callers that do not provide these (e.g. direct `AgentExecutor` use).
    pub fn with_create_subsession_callback(
        mut self,
        callback: opencode_tool::CreateSubsessionCallback,
    ) -> Self {
        self.create_subsession_callback = Some(callback);
        self
    }

    /// Install a server-owned child-session prompt runner paired with
    /// [`Self::with_create_subsession_callback`].
    pub fn with_prompt_subsession_callback(
        mut self,
        callback: opencode_tool::PromptSubsessionCallback,
    ) -> Self {
        self.prompt_subsession_callback = Some(callback);
        self
    }

    /// Install the async background subagent runner paired with the child
    /// session callbacks (FEAT-048). When set, the `task` tool may run a
    /// subagent with `background: true`; the runner notifies the parent on
    /// completion. When absent, background runs are unavailable.
    pub fn with_background_subsession_callback(
        mut self,
        callback: opencode_tool::BackgroundSubsessionCallback,
    ) -> Self {
        self.background_subsession_callback = Some(callback);
        self
    }

    /// Enable the experimental background-subagent capability for tool contexts
    /// built by this runner. Pairs with
    /// [`Self::with_background_subsession_callback`].
    pub fn with_experimental_background_subagents(mut self, enabled: bool) -> Self {
        self.experimental_background_subagents = enabled;
        self
    }

    /// Install the registry-backed subagent resolver paired with the child
    /// session callbacks. When set, the `task` tool validates the requested
    /// `subagent_type` (and enforces `subagent_depth`) before creating a child.
    pub fn with_resolve_subagent_callback(
        mut self,
        callback: opencode_tool::ResolveSubagentCallback,
    ) -> Self {
        self.resolve_subagent_callback = Some(callback);
        self
    }

    pub fn with_session_inspect_callback(
        mut self,
        callback: opencode_tool::SessionInspectCallback,
    ) -> Self {
        self.session_inspect_callback = Some(callback);
        self
    }

    /// Install the capability-profile policy that selects the
    /// workspace-intelligence provider (`FUTURE-PROOFING-015`). The default is
    /// the built-in Qwen experiment profile, preserving prior behavior.
    pub fn with_workspace_intelligence_policy(
        mut self,
        policy: opencode_scopemux::WorkspaceIntelligencePolicy,
    ) -> Self {
        self.workspace_intelligence_policy = policy;
        self
    }

    pub async fn assert_not_busy(&self, session_id: &str) -> anyhow::Result<()> {
        let state = self.state.lock().await;
        if state.contains_key(session_id) {
            return Err(anyhow::anyhow!("Session {} is busy", session_id));
        }
        Ok(())
    }

    pub async fn create_user_message(
        &self,
        input: &PromptInput,
        session: &mut Session,
    ) -> anyhow::Result<()> {
        self.create_user_message_with_retrieval(input, session)
            .await
            .map(|_| ())
    }

    async fn create_user_message_with_retrieval(
        &self,
        input: &PromptInput,
        session: &mut Session,
    ) -> anyhow::Result<Option<opencode_util::perf::RetrievalPerf>> {
        // Collect text parts for the primary message
        let text = input
            .parts
            .iter()
            .filter_map(|p| match p {
                PartInput::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        let has_non_text = input
            .parts
            .iter()
            .any(|p| !matches!(p, PartInput::Text { .. }));

        if text.is_empty() && !has_non_text {
            return Err(anyhow::anyhow!("No content in prompt"));
        }

        let project_root = session.directory.clone();

        // Retrieval-provider boundary: derive a request from authoritative task
        // state plus this prompt's explicit file seeds and retain the provider's
        // candidates as provenance. The provider is optional; on failure the
        // generic path is unchanged.
        let seed_files: Vec<String> = input
            .parts
            .iter()
            .filter_map(|part| match part {
                PartInput::File { url, .. } if !url.starts_with("data:") => Some(url.clone()),
                _ => None,
            })
            .collect();
        // Capability-profile selection (FUTURE-PROOFING-015): record the active
        // profile in the session so the activation policy is auditable. The
        // policy is a hard bound; no profile match keeps the generic provider.
        let wi_provider = input.model.as_ref().map(|m| m.provider_id.as_str());
        let wi_model = input.model.as_ref().map(|m| m.model_id.as_str());
        let active_profile = self
            .workspace_intelligence_policy
            .resolve(wi_provider, wi_model);
        if let Some(profile) = active_profile {
            session.metadata.insert(
                "workspace_intelligence_profile".to_string(),
                serde_json::json!({
                    "name": &profile.name,
                    "provider": profile.provider,
                    "rungs": &profile.rungs,
                    "languages": &profile.languages,
                    "tokenBudget": profile.token_budget,
                    "experiment": profile.experiment,
                }),
            );
        }
        let retrieval_budget = active_profile
            .map(|profile| profile.token_budget)
            .unwrap_or(crate::retrieval::RETRIEVAL_TOKEN_BUDGET);

        let text_has_query = !text.trim().is_empty();
        let text_retrieval_active = active_profile.is_some_and(|profile| {
            profile.provider == opencode_types::WorkspaceIntelligenceProvider::Scopemux
        });
        let should_retrieve = !seed_files.is_empty()
            || (text_retrieval_active && (text_has_query || session.task.is_some()));
        // SCOPE-023: measure retrieval latency for the turn telemetry record.
        let retrieval_started = std::time::Instant::now();
        let retrieval_response = if !should_retrieve {
            None
        } else {
            // SCOPE-014: exact-fact enrichment is retired from default activation.
            // It stays available opt-in for evaluation, but no LSP fact queries run
            // unless explicitly requested. LSP being configured is not enough.
            let exact_facts_enabled = matches!(
                std::env::var("OPENCODE_SCOPEMUX_EXACT_FACTS").as_deref(),
                Ok("1") | Ok("true") | Ok("on")
            );
            let exact_facts: Option<std::sync::Arc<dyn opencode_retrieval::ExactFactProvider>> =
                if exact_facts_enabled {
                    self.lsp_registry.as_ref().map(|registry| {
                        let provider: std::sync::Arc<dyn opencode_retrieval::ExactFactProvider> =
                            std::sync::Arc::new(opencode_lsp::LspExactFactProvider::new(
                                registry.clone(),
                            ));
                        provider
                    })
                } else {
                    None
                };
            crate::retrieval::retrieve_with_prompt(
                session,
                seed_files,
                &text,
                input.model.as_ref(),
                &self.workspace_intelligence_policy,
                exact_facts,
            )
            .await
        };
        let retrieval_latency_ms = if should_retrieve {
            Some(retrieval_started.elapsed().as_secs_f64() * 1000.0)
        } else {
            None
        };
        // SCOPE-023: only turns with a matching workspace-intelligence profile
        // carry retrieval dimensions; generic turns leave the fields absent.
        let retrieval_skip_reason = retrieval_skip_reason_label(
            active_profile.is_some(),
            should_retrieve,
            text_retrieval_active,
        );
        let mut retrieval_perf = active_profile.map(|profile| opencode_util::perf::RetrievalPerf {
            activated: should_retrieve,
            provider: if should_retrieve {
                None
            } else {
                Some("none".to_string())
            },
            profile: Some(profile.name.clone()),
            budget: Some(retrieval_budget as u64),
            skip_reason: retrieval_skip_reason.map(str::to_string),
            latency_ms: retrieval_latency_ms,
            ..Default::default()
        });
        if should_retrieve && retrieval_response.is_none() {
            if let Some(perf) = retrieval_perf.as_mut() {
                perf.provider = Some("none".to_string());
                perf.fallback_reason = Some(
                    retrieval_fallback_reason_label(Some(
                        opencode_types::RetrievalFallbackReason::ProviderUnavailable,
                    ))
                    .to_string(),
                );
                perf.injected_tokens = Some(0);
            }
        }

        // Accept-time materialization: when the server has already persisted the
        // user message for this prompt, consume that exact message instead of
        // creating a second one. `message_id` ownership is enforced here.
        let existing_id = input
            .message_id
            .as_deref()
            .filter(|id| {
                session
                    .get_message(id)
                    .is_some_and(|message| matches!(message.role, MessageRole::User))
            })
            .map(str::to_string);

        // Create the user message with text (or empty if only non-text parts)
        let msg = match existing_id {
            Some(id) => session
                .get_message_mut(&id)
                .expect("existing_id is checked to exist above"),
            None => {
                let created = if text.is_empty() {
                    session.add_user_message(" ")
                } else {
                    session.add_user_message(&text)
                };
                if let Some(id) = input.message_id.as_deref() {
                    created.id = id.to_string();
                }
                created
            }
        };
        msg.metadata.remove("queued_pending");

        // Add non-text parts to the message
        for part in &input.parts {
            match part {
                PartInput::Text { .. } => {} // already handled above
                PartInput::File {
                    url,
                    filename,
                    mime,
                } => {
                    self.add_file_part(
                        msg,
                        url,
                        filename.as_deref(),
                        mime.as_deref(),
                        &project_root,
                    )
                    .await;
                }
                PartInput::Agent { name } => {
                    msg.add_agent(name.clone());
                    // Add synthetic text instructing the LLM to invoke the agent
                    msg.add_text(format!(
                        "Use the above message and context to generate a prompt and call the task tool with subagent: {}",
                        name
                    ));
                }
                PartInput::Subtask {
                    prompt,
                    description,
                    agent,
                } => {
                    let subtask_id = format!("sub_{}", uuid::Uuid::new_v4());
                    let description = description.clone().unwrap_or_else(|| prompt.clone());
                    msg.add_subtask(subtask_id.clone(), description.clone());
                    let mut pending = msg
                        .metadata
                        .get("pending_subtasks")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    pending.push(serde_json::json!({
                        "id": subtask_id,
                        "agent": agent,
                        "prompt": prompt,
                        "description": description,
                    }));
                    msg.metadata.insert(
                        "pending_subtasks".to_string(),
                        serde_json::Value::Array(pending),
                    );
                }
            }
        }

        if let Some(profile) = active_profile {
            write_retrieval_message_metadata(
                msg,
                &profile.name,
                should_retrieve,
                text_retrieval_active,
                retrieval_response.as_ref(),
            );
        }

        if let Some(response) = retrieval_response {
            // Deterministic signal for the attach/detach QA convention: the
            // effective provider after any fallback (SCOPE-005), plus the
            // representation slice selected for the task stage (SCOPE-004).
            tracing::info!(
                provider = %response.provider,
                profile = active_profile.map(|profile| profile.name.as_str()).unwrap_or("none"),
                representation = ?response.representation,
                candidates = response.candidates.len(),
                budget = retrieval_budget,
                fallback_reason = retrieval_fallback_reason_label(response.fallback_reason),
                "retrieval provider selected"
            );
            // SCOPE-023: record the retrieval dimensions on the turn sample.
            if let Some(perf) = retrieval_perf.as_mut() {
                perf.provider = Some(response.provider.clone());
                perf.representation = Some(
                    crate::retrieval::representation_label(response.representation).to_string(),
                );
                perf.candidate_count = Some(response.candidates.len() as u64);
                perf.fallback_reason =
                    Some(retrieval_fallback_reason_label(response.fallback_reason).to_string());
                perf.freshness = response
                    .freshness
                    .map(|freshness| crate::retrieval::freshness_label(freshness).to_string());
                // SCOPE-008: provider/version/map schema plus confidence and
                // plan-signal provenance for the outcome-joined data contract.
                perf.provider_version = opencode_scopemux::provider_version_for(&response.provider);
                perf.map_schema_version =
                    opencode_scopemux::map_schema_version_for(&response.provider);
                perf.max_confidence = crate::retrieval::max_confidence_label(&response.candidates)
                    .map(str::to_string);
                perf.plan_signal_count = Some(response.plan_signals.len() as u64);
            }
            // SCOPE-004: inject the selected map slice as bounded evidence. The
            // runtime owns the budget; the generic provider path is unchanged.
            if let Some(reminder) =
                crate::retrieval::retrieval_context_reminder(&response, retrieval_budget)
            {
                if let Some(perf) = retrieval_perf.as_mut() {
                    perf.injected_tokens = Some(
                        crate::compaction::CompactionEngine::estimate_tokens(&reminder),
                    );
                }
                push_synthetic_reminder(msg, reminder);
            } else if let Some(perf) = retrieval_perf.as_mut() {
                perf.injected_tokens = Some(0);
            }
        }

        Ok(retrieval_perf)
    }

    async fn add_file_part(
        &self,
        msg: &mut SessionMessage,
        raw_url: &str,
        filename: Option<&str>,
        mime: Option<&str>,
        project_root: &str,
    ) {
        let filename = filename
            .filter(|name| !name.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| Self::filename_from_url(raw_url));
        let mime = mime
            .filter(|m| !m.is_empty())
            .unwrap_or("application/octet-stream")
            .to_string();

        if raw_url.starts_with("mcp://") {
            self.add_mcp_resource_part(msg, raw_url, &filename, &mime)
                .await;
            return;
        }

        if raw_url.starts_with("data:") {
            self.add_data_url_part(msg, raw_url, &filename, &mime).await;
            return;
        }

        if raw_url.starts_with("file://") {
            self.add_file_url_part(msg, raw_url, &filename, &mime, project_root)
                .await;
            return;
        }

        msg.add_file(raw_url.to_string(), filename, mime);
    }

    async fn add_mcp_resource_part(
        &self,
        msg: &mut SessionMessage,
        raw_url: &str,
        filename: &str,
        mime: &str,
    ) {
        let Some((client_name, uri)) = Self::parse_mcp_resource_url(raw_url) else {
            msg.add_text(format!("Failed to parse MCP resource URL: {}", raw_url));
            msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
            return;
        };

        msg.add_text(format!("Reading MCP resource: {} ({})", filename, uri));

        let Some(registry) = &self.mcp_clients else {
            msg.add_text(
                "MCP client registry is not configured; unable to read resource content."
                    .to_string(),
            );
            msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
            return;
        };

        let Some(client) = registry.get(&client_name).await else {
            msg.add_text(format!("MCP client `{}` is not connected.", client_name));
            msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
            return;
        };

        match client.read_resource(&uri).await {
            Ok(result) => {
                let mut text_chunks = Vec::new();
                let mut binary_chunks = Vec::new();
                for content in result.contents {
                    if let Some(text) = content.text {
                        if !text.trim().is_empty() {
                            text_chunks.push(text);
                        }
                        continue;
                    }

                    if content.blob.is_some() {
                        binary_chunks.push(
                            content
                                .mime_type
                                .clone()
                                .unwrap_or_else(|| mime.to_string()),
                        );
                    }
                }

                if !text_chunks.is_empty() {
                    msg.add_text(SystemPrompt::mcp_resource_reminder(
                        filename,
                        &uri,
                        &text_chunks.join("\n\n"),
                    ));
                }

                let has_binary = !binary_chunks.is_empty();
                for mime in binary_chunks {
                    msg.add_text(format!("[Binary content: {}]", mime));
                }

                if text_chunks.is_empty() && !has_binary {
                    msg.add_text(format!("MCP resource `{}` returned no readable text.", uri));
                }
            }
            Err(err) => {
                msg.add_text(format!("Failed to read MCP resource `{}`: {}", uri, err));
            }
        }

        msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
    }

    async fn add_data_url_part(
        &self,
        msg: &mut SessionMessage,
        raw_url: &str,
        filename: &str,
        mime: &str,
    ) {
        if let Some(text) = Self::decode_data_url_text(raw_url, mime) {
            msg.add_synthetic_text(format!(
                "Called the Read tool with the following input: {}",
                serde_json::json!({ "filePath": filename })
            ));
            msg.add_synthetic_text(text);
        }

        msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
    }

    async fn add_file_url_part(
        &self,
        msg: &mut SessionMessage,
        raw_url: &str,
        filename: &str,
        mime: &str,
        project_root: &str,
    ) {
        let parsed = match url::Url::parse(raw_url) {
            Ok(url) => url,
            Err(err) => {
                msg.add_text(format!("Invalid file URL `{}`: {}", raw_url, err));
                msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
                return;
            }
        };

        let file_path = match parsed.to_file_path() {
            Ok(path) => path,
            Err(_) => {
                msg.add_text(format!("Invalid file path URL `{}`", raw_url));
                msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
                return;
            }
        };

        let metadata = match tokio::fs::metadata(&file_path).await {
            Ok(meta) => meta,
            Err(err) => {
                msg.add_text(format!(
                    "Read tool failed to read {} with error: {}",
                    file_path.display(),
                    err
                ));
                msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
                return;
            }
        };

        if metadata.is_dir() {
            let listing = Self::read_directory_preview(&file_path).await;
            msg.add_synthetic_text(format!(
                "Called the Read tool with the following input: {}",
                serde_json::json!({ "filePath": file_path.display().to_string() })
            ));
            msg.add_synthetic_text(listing);
            msg.add_file(
                raw_url.to_string(),
                filename.to_string(),
                "application/x-directory".to_string(),
            );
            return;
        }

        let bytes = match tokio::fs::read(&file_path).await {
            Ok(bytes) => bytes,
            Err(err) => {
                msg.add_text(format!(
                    "Read tool failed to read {} with error: {}",
                    file_path.display(),
                    err
                ));
                msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
                return;
            }
        };

        if Self::is_binary_asset_mime(mime) {
            let data_url = format!(
                "data:{};base64,{}",
                mime,
                base64::engine::general_purpose::STANDARD.encode(bytes)
            );
            msg.add_file(data_url, filename.to_string(), mime.to_string());
            return;
        }

        let mut text = String::from_utf8_lossy(&bytes).to_string();
        let mut read_args = serde_json::json!({
            "filePath": file_path.display().to_string(),
        });

        if let Some((start, end)) = self.resolve_file_line_window(&file_path, &parsed).await {
            text = Self::slice_lines(&text, start, end);
            if let Some(obj) = read_args.as_object_mut() {
                obj.insert("offset".to_string(), serde_json::json!(start));
                if let Some(end) = end {
                    obj.insert(
                        "limit".to_string(),
                        serde_json::json!(end.saturating_sub(start).saturating_add(1)),
                    );
                }
            }
        }

        msg.add_synthetic_text(format!(
            "Called the Read tool with the following input: {}",
            read_args
        ));
        msg.add_synthetic_text(text);
        Self::inject_instruction_prompt(msg, &file_path, Path::new(project_root));
        msg.add_file(raw_url.to_string(), filename.to_string(), mime.to_string());
    }

    fn inject_instruction_prompt(msg: &mut SessionMessage, file_path: &Path, project_root: &Path) {
        let mut loaded = Self::loaded_instruction_paths(msg);
        let mut prompt_chunks = Vec::new();

        for instruction in crate::instruction::resolve_agents_for_file(file_path, project_root) {
            if loaded.insert(instruction.path.clone()) {
                prompt_chunks.push(format!(
                    "Instructions from: {}\n{}",
                    instruction.path, instruction.content
                ));
            }
        }

        if prompt_chunks.is_empty() {
            return;
        }

        msg.add_synthetic_text(SystemPrompt::system_reminder(&prompt_chunks.join("\n\n")));
        Self::store_loaded_instruction_paths(msg, loaded);
    }

    fn loaded_instruction_paths(msg: &SessionMessage) -> HashSet<String> {
        msg.metadata
            .get("loaded_instruction_files")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn store_loaded_instruction_paths(msg: &mut SessionMessage, loaded: HashSet<String>) {
        if loaded.is_empty() {
            return;
        }

        let mut paths: Vec<String> = loaded.into_iter().collect();
        paths.sort();
        msg.metadata.insert(
            "loaded_instruction_files".to_string(),
            serde_json::json!(paths),
        );
    }

    async fn resolve_file_line_window(
        &self,
        file_path: &Path,
        file_url: &url::Url,
    ) -> Option<(usize, Option<usize>)> {
        let (start, mut end) = Self::parse_line_window(file_url)?;
        if end == Some(start) {
            if let Some(symbol_end) = self.lookup_symbol_end_line(file_path, start).await {
                end = Some(symbol_end);
            }
        }
        Some((start, end))
    }

    async fn lookup_symbol_end_line(&self, file_path: &Path, start_line: usize) -> Option<usize> {
        let registry = self.lsp_registry.as_ref()?;
        let clients = registry.list().await;
        if clients.is_empty() {
            return None;
        }

        let content = tokio::fs::read_to_string(file_path).await.ok();
        for (_, client) in clients {
            if let Some(content) = content.as_deref() {
                let language = opencode_lsp::detect_language(file_path);
                let _ = client.open_document(file_path, content, language).await;
            }

            let symbols = match client.document_symbol(file_path).await {
                Ok(symbols) => symbols,
                Err(_) => continue,
            };

            for symbol in symbols {
                let symbol_start = symbol.location.range.start.line as usize + 1;
                if symbol_start != start_line {
                    continue;
                }

                let symbol_end = symbol.location.range.end.line as usize + 1;
                if symbol_end >= start_line {
                    return Some(symbol_end);
                }
            }
        }

        None
    }

    fn parse_line_window(file_url: &url::Url) -> Option<(usize, Option<usize>)> {
        let start = file_url.query_pairs().find_map(|(key, value)| {
            if key != "start" {
                return None;
            }
            value.parse::<usize>().ok().map(|n| n.max(1))
        })?;

        let end = file_url.query_pairs().find_map(|(key, value)| {
            if key != "end" {
                return None;
            }
            value.parse::<usize>().ok().map(|n| n.max(1))
        });

        Some((start, end))
    }

    fn decode_data_url_text(url: &str, mime: &str) -> Option<String> {
        if !Self::is_text_mime(mime) {
            return None;
        }

        let (metadata, payload) = url.split_once(',')?;
        if metadata.contains(";base64") {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(payload.as_bytes())
                .ok()?;
            return Some(String::from_utf8_lossy(&bytes).to_string());
        }

        Some(payload.to_string())
    }

    fn parse_mcp_resource_url(url: &str) -> Option<(String, String)> {
        let parsed = url::Url::parse(url).ok()?;
        if parsed.scheme() != "mcp" {
            return None;
        }

        let client_name = parsed.host_str()?.to_string();
        let mut uri = parsed.path().trim_start_matches('/').to_string();
        if let Some(query) = parsed.query() {
            if !query.is_empty() {
                if !uri.is_empty() {
                    uri.push('?');
                }
                uri.push_str(query);
            }
        }

        if uri.is_empty() {
            return None;
        }

        Some((client_name, uri))
    }

    fn filename_from_url(url: &str) -> String {
        if let Ok(parsed) = url::Url::parse(url) {
            if let Some(last) = parsed
                .path_segments()
                .and_then(|segments| segments.filter(|segment| !segment.is_empty()).next_back())
            {
                return last.to_string();
            }
        }
        String::new()
    }

    fn is_text_mime(mime: &str) -> bool {
        mime.starts_with("text/")
            || matches!(
                mime,
                "application/json"
                    | "application/xml"
                    | "application/javascript"
                    | "application/typescript"
                    | "application/x-sh"
                    | "application/x-shellscript"
            )
    }

    fn is_binary_asset_mime(mime: &str) -> bool {
        mime.starts_with("image/") || mime == "application/pdf"
    }

    fn slice_lines(text: &str, start: usize, end: Option<usize>) -> String {
        let lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            return String::new();
        }

        let start_idx = start.saturating_sub(1).min(lines.len());
        let end_idx = end.unwrap_or(lines.len()).min(lines.len());
        if start_idx >= end_idx {
            return String::new();
        }

        lines[start_idx..end_idx].join("\n")
    }

    async fn read_directory_preview(path: &Path) -> String {
        let mut entries = match tokio::fs::read_dir(path).await {
            Ok(entries) => entries,
            Err(err) => return format!("Failed to list directory {}: {}", path.display(), err),
        };

        let mut names = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            names.push(entry.file_name().to_string_lossy().to_string());
            if names.len() >= 200 {
                names.push("... (truncated)".to_string());
                break;
            }
        }

        if names.is_empty() {
            return format!("Directory is empty: {}", path.display());
        }

        names.sort();
        names.join("\n")
    }

    async fn start(&self, session_id: &str) -> Option<CancellationToken> {
        let state = self.state.lock().await;
        if state.contains_key(session_id) {
            return None;
        }
        drop(state);

        let token = CancellationToken::new();
        let mut state = self.state.lock().await;
        state.insert(
            session_id.to_string(),
            PromptState {
                cancel_token: token.clone(),
            },
        );
        Some(token)
    }

    async fn resume(&self, session_id: &str) -> Option<CancellationToken> {
        let state = self.state.lock().await;
        state.get(session_id).map(|s| s.cancel_token.clone())
    }

    pub async fn is_running(&self, session_id: &str) -> bool {
        let state = self.state.lock().await;
        state.contains_key(session_id)
    }

    async fn finish_run(&self, session_id: &str) {
        let mut state = self.state.lock().await;
        state.remove(session_id);
        drop(state);

        let mut session_state = self.session_state.write().await;
        session_state.set_idle(session_id);
    }

    pub async fn cancel(&self, session_id: &str) {
        let mut state = self.state.lock().await;
        if let Some(prompt_state) = state.remove(session_id) {
            prompt_state.cancel_token.cancel();
        }

        let mut session_state = self.session_state.write().await;
        session_state.set_idle(session_id);
    }

    pub async fn prompt(
        &self,
        input: PromptInput,
        session: &mut Session,
        provider: Arc<dyn Provider>,
        system_prompt: Option<String>,
        tools: Vec<ToolDefinition>,
        agent_params: AgentParams,
    ) -> anyhow::Result<()> {
        self.prompt_with_update_hook(
            input,
            session,
            provider,
            system_prompt,
            None,
            tools,
            agent_params,
            None,
        )
        .await
    }

    pub async fn prompt_with_update_hook(
        &self,
        input: PromptInput,
        session: &mut Session,
        provider: Arc<dyn Provider>,
        system_prompt: Option<String>,
        dynamic_context: Option<String>,
        tools: Vec<ToolDefinition>,
        agent_params: AgentParams,
        update_hook: Option<SessionUpdateHook>,
    ) -> anyhow::Result<()> {
        self.prompt_with_update_hook_and_handoff(
            input,
            session,
            provider,
            system_prompt,
            dynamic_context,
            tools,
            agent_params,
            update_hook,
            None,
        )
        .await
    }

    pub async fn prompt_with_update_hook_and_handoff(
        &self,
        input: PromptInput,
        session: &mut Session,
        provider: Arc<dyn Provider>,
        system_prompt: Option<String>,
        dynamic_context: Option<String>,
        tools: Vec<ToolDefinition>,
        agent_params: AgentParams,
        update_hook: Option<SessionUpdateHook>,
        queue_handoff: Option<QueueHandoff>,
    ) -> anyhow::Result<()> {
        self.assert_not_busy(&input.session_id).await?;

        let cancel_token = self.start(&input.session_id).await;
        let token = match cancel_token {
            Some(t) => t,
            None => return Err(anyhow::anyhow!("Session already running")),
        };

        let retrieval_perf = self
            .create_user_message_with_retrieval(&input, session)
            .await?;
        session.touch();
        Self::emit_session_update(update_hook.as_ref(), session);

        if input.no_reply {
            self.finish_run(&input.session_id).await;
            return Ok(());
        }

        {
            let mut session_state = self.session_state.write().await;
            session_state.set_busy(&input.session_id);
        }

        let session_id = input.session_id.clone();
        let model_id = input
            .model
            .as_ref()
            .map(|m| m.model_id.clone())
            .unwrap_or_else(|| "default".to_string());
        let provider_id = input
            .model
            .as_ref()
            .map(|m| m.provider_id.clone())
            .unwrap_or_else(|| "anthropic".to_string());

        let result = Self::loop_inner(
            self,
            session_id.clone(),
            token,
            provider,
            model_id,
            provider_id,
            self.title_provider.clone(),
            self.title_model_id.clone(),
            &self.workspace_intelligence_policy,
            retrieval_perf,
            session,
            input.agent.as_deref(),
            input.variant.clone(),
            system_prompt,
            dynamic_context,
            tools,
            &agent_params,
            self.ask_callback.clone(),
            self.ask_question_callback.clone(),
            self.create_subsession_callback.clone(),
            self.prompt_subsession_callback.clone(),
            self.background_subsession_callback.clone(),
            self.experimental_background_subagents,
            self.resolve_subagent_callback.clone(),
            self.session_inspect_callback.clone(),
            self.lsp_registry.clone(),
            update_hook,
            queue_handoff,
        )
        .await;

        self.finish_run(&session_id).await;

        if let Err(e) = result {
            tracing::error!("Prompt loop error for session {}: {}", session_id, e);
            return Err(e);
        }

        Ok(())
    }

    async fn steer_queued_prompt(
        runner: &Self,
        handoff: Option<&QueueHandoff>,
        session: &mut Session,
        session_id: &str,
        update_hook: Option<&SessionUpdateHook>,
    ) {
        let Some(handoff) = handoff else {
            return;
        };
        let Some(steer) = handoff().await else {
            return;
        };
        // BUG-113: the queued prompt was already materialized at accept time in
        // shared session state, but this runner holds a clone from before it
        // existed. Adopt the canonical message (same id and part ids) so
        // create_user_message reuses it instead of creating a duplicate part.
        if session.get_message(&steer.message_id).is_none() {
            let mut materialized = steer.materialized.clone();
            materialized.id = steer.message_id.clone();
            materialized.session_id = session_id.to_string();
            materialized.metadata.remove("queued_pending");
            session.messages.push(materialized);
            session.touch();
        }
        let input = PromptInput {
            session_id: session_id.to_string(),
            message_id: Some(steer.message_id.clone()),
            model: steer.model.clone(),
            agent: steer.agent.clone(),
            no_reply: false,
            system: None,
            variant: steer.variant.clone(),
            parts: steer.parts,
            tools: None,
        };
        match runner.create_user_message(&input, session).await {
            Ok(()) => {
                session.touch();
                Self::emit_session_update(update_hook, session);
                tracing::info!(session = %session_id, message = %steer.message_id, "Steered queued prompt into the active turn");
            }
            Err(error) => {
                tracing::error!(session = %session_id, message = %steer.message_id, %error, "Failed to steer queued prompt");
            }
        }
    }

    pub async fn resume_session(
        &self,
        session_id: &str,
        session: &mut Session,
        provider: Arc<dyn Provider>,
        system_prompt: Option<String>,
        tools: Vec<ToolDefinition>,
        agent_params: AgentParams,
    ) -> anyhow::Result<()> {
        let token = self.resume(session_id).await;

        let token = match token {
            Some(t) => t,
            None => {
                return Err(anyhow::anyhow!(
                    "Session {} is not running, cannot resume",
                    session_id
                ));
            }
        };

        let model = session.messages.iter().rev().find_map(|m| match m.role {
            MessageRole::User => session
                .metadata
                .get("model_provider")
                .and_then(|p| p.as_str())
                .zip(session.metadata.get("model_id").and_then(|i| i.as_str()))
                .map(|(provider_id, model_id)| ModelRef {
                    provider_id: provider_id.to_string(),
                    model_id: model_id.to_string(),
                }),
            _ => None,
        });

        let model_id = model
            .as_ref()
            .map(|m| m.model_id.clone())
            .unwrap_or_else(|| "default".to_string());
        let provider_id = model
            .as_ref()
            .map(|m| m.provider_id.clone())
            .unwrap_or_else(|| "anthropic".to_string());

        let session_id = session_id.to_string();
        let resume_agent = session
            .metadata
            .get("agent")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let resume_variant = session
            .metadata
            .get("model_variant")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        {
            let mut session_state = self.session_state.write().await;
            session_state.set_busy(&session_id);
        }

        let result = Self::loop_inner(
            self,
            session_id.clone(),
            token,
            provider,
            model_id,
            provider_id,
            self.title_provider.clone(),
            self.title_model_id.clone(),
            &self.workspace_intelligence_policy,
            None,
            session,
            resume_agent.as_deref(),
            resume_variant,
            system_prompt,
            None,
            tools,
            &agent_params,
            self.ask_callback.clone(),
            self.ask_question_callback.clone(),
            self.create_subsession_callback.clone(),
            self.prompt_subsession_callback.clone(),
            self.background_subsession_callback.clone(),
            self.experimental_background_subagents,
            self.resolve_subagent_callback.clone(),
            self.session_inspect_callback.clone(),
            self.lsp_registry.clone(),
            None,
            None,
        )
        .await;

        self.finish_run(&session_id).await;

        if let Err(e) = result {
            tracing::error!("Resume prompt loop error for session {}: {}", session_id, e);
            return Err(e);
        }

        Ok(())
    }

    async fn loop_inner(
        runner: &Self,
        session_id: String,
        token: CancellationToken,
        provider: Arc<dyn Provider>,
        model_id: String,
        provider_id: String,
        title_provider: Option<Arc<dyn Provider>>,
        title_model_id: Option<String>,
        workspace_intelligence_policy: &opencode_scopemux::WorkspaceIntelligencePolicy,
        retrieval_perf: Option<opencode_util::perf::RetrievalPerf>,
        session: &mut Session,
        agent_name: Option<&str>,
        variant: Option<String>,
        system_prompt: Option<String>,
        dynamic_context: Option<String>,
        tools: Vec<ToolDefinition>,
        agent_params: &AgentParams,
        ask_callback: Option<opencode_tool::AskCallback>,
        ask_question_callback: Option<opencode_tool::QuestionCallback>,
        create_subsession_callback: Option<opencode_tool::CreateSubsessionCallback>,
        prompt_subsession_callback: Option<opencode_tool::PromptSubsessionCallback>,
        background_subsession_callback: Option<opencode_tool::BackgroundSubsessionCallback>,
        experimental_background_subagents: bool,
        resolve_subagent_callback: Option<opencode_tool::ResolveSubagentCallback>,
        session_inspect_callback: Option<opencode_tool::SessionInspectCallback>,
        lsp_registry: Option<Arc<opencode_lsp::LspClientRegistry>>,
        update_hook: Option<SessionUpdateHook>,
        queue_handoff: Option<QueueHandoff>,
    ) -> anyhow::Result<()> {
        let mut step = 0u32;
        let mut repetition_guard = RepetitionGuard::default();
        // FUTURE-PROOFING-019: resolve the temporary Qwen tool-reliability shim
        // activation once per turn. The repetition guard is universal; the
        // schema-flatten and repair shims are gated on the `qwen*` model class.
        let shim_activation = opencode_tool::shims::activation_for(&provider_id, &model_id);
        let provider_type = ProviderType::from_provider_id(&provider_id);
        let mut post_first_step_ran = false;
        let loaded_instructions = opencode_tool::LoadedInstructions::new();

        // FUTURE-PROOFING-018: continuous per-turn performance telemetry. The
        // guard emits exactly one sample when this function returns, however it
        // returns (completed, aborted, or error). It is a no-op when telemetry
        // is disabled via `OPENCODE_PERF_TELEMETRY=0` / `perfTelemetry.enabled`.
        let mut turn_perf = crate::perf::TurnPerf::new(
            session_id.clone(),
            model_id.clone(),
            provider_id.clone(),
            agent_name.map(|name| name.to_string()),
            Some(session.directory.clone()),
        );
        turn_perf.set_history(crate::perf::session_history_stats(session));
        turn_perf.set_retrieval(retrieval_perf);
        turn_perf.set_task_outcome(crate::perf::task_outcome_for(session));

        // Title generation is driven by the first *user* message, not the first
        // assistant step, so tool-first, aborted, and stream entrypoints all get
        // a durable title. `should_generate_title` re-reads the session on every
        // prompt, which lets a failed LLM upgrade retry later while a manual
        // rename (which clears the pending marker) is never overwritten.
        if session.should_generate_title() {
            let selected_title_provider =
                title_provider.clone().unwrap_or_else(|| provider.clone());
            let selected_title_model = title_model_id.as_deref().unwrap_or(model_id.as_str());
            Self::ensure_title(session, selected_title_provider, selected_title_model).await;
            Self::emit_session_update(update_hook.as_ref(), session);
        }

        // A resumed session may have been persisted mid-tool-turn (crash, kill,
        // or abort before cleanup ran), leaving an assistant tool call with no
        // result. Repair those with durable error results so the next request is
        // provider-valid and continuation proceeds from the latest persisted
        // state instead of replaying an older prompt (BUG-044).
        Self::append_missing_tool_results(
            session,
            "Tool execution did not complete before the previous run ended".to_string(),
        );

        // Resolve the model's token limits from the provider catalog up front.
        // ORT must never guess a context window (BUG-076): a model without a
        // provider-declared context window is not runnable, so fail here with an
        // actionable error instead of sending a request that will eventually
        // wedge the session. Compaction is never automatic (BUG-128).
        Self::resolve_model_limits(provider.as_ref(), &model_id, agent_params.max_tokens)?;

        loop {
            if token.is_cancelled() {
                tracing::info!("Prompt loop cancelled for session {}", session_id);
                break;
            }

            // BUG-079 step-boundary steering: at the start of every step after
            // the first, hand the next compatible queued prompt into the running
            // turn before the next provider request is built. The active prompt
            // is always answered first because the first iteration is skipped.
            // BUG-113: this is the single steering call site per step boundary;
            // each step consumes at most the next compatible queued prompt.
            if step > 0 {
                Self::steer_queued_prompt(
                    runner,
                    queue_handoff.as_ref(),
                    session,
                    &session_id,
                    update_hook.as_ref(),
                )
                .await;
            }

            let mut filtered_messages = Self::filter_compacted_messages(&session.messages);

            let last_user_idx = filtered_messages
                .iter()
                .rposition(|m| matches!(m.role, MessageRole::User));
            let last_assistant_idx = filtered_messages
                .iter()
                .rposition(|m| matches!(m.role, MessageRole::Assistant));

            let (last_user_idx, last_assistant_idx) = match (last_user_idx, last_assistant_idx) {
                (Some(ui), _) => (ui, last_assistant_idx),
                (None, _) => return Err(anyhow::anyhow!("No user message found")),
            };

            if Self::process_pending_subtasks(session, provider.clone(), &model_id, &provider_id)
                .await?
            {
                tracing::info!("Processed pending subtask parts for session {}", session_id);
                continue;
            }

            // A conversation that already ends in a finished assistant reply to the
            // newest user prompt has nothing left to answer. Compare *positions*
            // (assistant newer than user) rather than message ids: message ids are
            // random UUIDs (user) vs time/base62 (assistant) and are not ordered,
            // so an id comparison misfires on follow-up prompts and stalls the loop.
            if let Some(ai) = last_assistant_idx {
                if ai > last_user_idx {
                    let assistant = &filtered_messages[ai];
                    let has_finish = assistant.parts.iter().any(|p| match &p.part_type {
                        PartType::Text { text, .. } => !text.is_empty(),
                        _ => false,
                    });
                    if has_finish {
                        tracing::info!("Prompt loop complete for session {}", session_id);
                        break;
                    }
                }
            }

            // A configured step budget must end the turn visibly. The previous
            // behavior broke out with only a `tracing::warn!`, so the last
            // persisted message was a tool result and the TUI looked like the
            // assistant had silently stopped after tool calls (BUG-071).
            // `None` means no step cap; the wall-clock run budget still bounds
            // the turn.
            if let Some(limit) = agent_params.max_steps {
                if step >= limit {
                    let error = format!(
                        "step budget reached ({} steps); send a new prompt to continue",
                        limit
                    );
                    tracing::warn!(
                        session = %session_id,
                        limit,
                        "Prompt loop reached its step budget"
                    );
                    Self::finalize_incomplete_turn(session, "max-steps", &error);
                    Self::emit_session_update(update_hook.as_ref(), session);
                    break;
                }
            }

            step += 1;
            turn_perf.begin_step();

            tracing::info!("Prompt loop step {} for session {}", step, session_id);

            // Plugin hook: chat.messages.transform — let plugins modify messages before sending
            let message_hook_outputs = opencode_plugin::trigger_collect(
                HookContext::new(HookEvent::ChatMessagesTransform)
                    .with_session(&session_id)
                    .with_data("message_count", serde_json::json!(filtered_messages.len()))
                    .with_data("messages", serde_json::json!(&filtered_messages)),
            )
            .await;
            apply_chat_messages_hook_outputs(&mut filtered_messages, message_hook_outputs);

            let mut prompt_messages = filtered_messages;
            if let Some(agent) = agent_name {
                let plan = session_plan_reminder(session);
                let last_assistant_was_plan = last_assistant_was_plan(&prompt_messages);
                prompt_messages =
                    insert_reminders(&prompt_messages, agent, last_assistant_was_plan, &plan);
            }

            let mut chat_messages = Self::build_chat_messages(
                &prompt_messages,
                system_prompt.as_deref(),
                dynamic_context.as_deref(),
            )?;

            apply_caching(&mut chat_messages, provider_type);
            let mut resolved_tools =
                merge_tool_definitions(tools.clone(), Self::mcp_tools_from_session(session));
            if shim_activation.skill_schema_flatten {
                for tool in &mut resolved_tools {
                    opencode_tool::shims::flatten_tool_schema(&mut tool.parameters);
                }
                opencode_tool::shims::record_firing(opencode_tool::shims::Shim::SkillSchemaFlatten);
            }

            let mut provider_options = std::collections::HashMap::new();
            opencode_provider::inject_session_headers(
                &mut provider_options,
                &provider_id,
                &session_id,
            );

            let request = ChatRequest {
                model: model_id.clone(),
                messages: chat_messages,
                max_tokens: Some(agent_params.max_tokens.unwrap_or(8192)),
                temperature: agent_params.temperature,
                system: None,
                tools: if resolved_tools.is_empty() {
                    None
                } else {
                    Some(resolved_tools.clone())
                },
                stream: Some(true),
                top_p: agent_params.top_p,
                variant: variant.clone(),
                provider_options: if provider_options.is_empty() {
                    None
                } else {
                    Some(provider_options)
                },
            };

            // Stream the response (matching TS streamText approach).
            let stream = match provider.chat_stream(request).await {
                Ok(s) => s,
                Err(e) => {
                    // Compaction is exclusively user-initiated via `/compact`
                    // (BUG-128). On a provider overflow, surface a clear terminal
                    // error without mutating history or retrying.
                    if Self::provider_error_is_overflow(&e) {
                        let message = format!(
                            "Context overflow from provider {provider_id}/{model_id}. \
                             Automatic compaction is disabled; run /compact to compact this \
                             session or start a new session. Original error: {e}"
                        );
                        tracing::warn!(session = %session_id, "{}", message);
                        turn_perf.mark_error(message.clone());
                        return Err(anyhow::anyhow!(message));
                    }
                    tracing::error!("Provider error for session {}: {}", session_id, e);
                    turn_perf.mark_error(e.to_string());
                    return Err(anyhow::anyhow!("{}", e));
                }
            };

            // Bound each wait for a stream event so a provider that stops
            // sending without closing the connection cannot wedge the turn
            // forever. Without this, a mid-turn stall never reaches a terminal
            // state and the session stays `active` indefinitely (BUG-038).
            // The default matches vanilla's provider timeout; `0` disables it.
            let stream = with_idle_timeout(stream, stream_idle_timeout_from_env());
            // Opt-in whole-step budget for endless reasoning loops (BUG-046).
            // Disabled by default to match vanilla, which has no step budget.
            let mut stream = with_stream_budget(stream, stream_budget_from_env());

            // Create assistant message placeholder before consuming the stream so
            // callers can observe incremental output updates.
            let assistant_index = session.messages.len();
            let assistant_message_id =
                opencode_core::id::create(opencode_core::id::Prefix::Message, true, None);
            let mut assistant_metadata = HashMap::new();
            assistant_metadata.insert(
                "model_provider".to_string(),
                serde_json::json!(&provider_id),
            );
            assistant_metadata.insert("model_id".to_string(), serde_json::json!(&model_id));
            if let Some(agent) = agent_name {
                assistant_metadata.insert("agent".to_string(), serde_json::json!(agent));
                assistant_metadata.insert("mode".to_string(), serde_json::json!(agent));
            }
            session.messages.push(SessionMessage {
                id: assistant_message_id.clone(),
                session_id: session_id.clone(),
                role: MessageRole::Assistant,
                parts: Vec::new(),
                created_at: chrono::Utc::now(),
                metadata: assistant_metadata,
                usage: None,
            });
            session.touch();
            Self::emit_session_update(update_hook.as_ref(), session);

            // Consume stream events to build the assistant message incrementally.
            // tool_calls keyed by id: (name, input_json_fragments)
            let mut tool_calls: HashMap<String, (String, String)> = HashMap::new();
            let mut finish_reason: Option<String> = None;
            // Whether this step observed a terminal stream event (a
            // `finish_reason` on `FinishStep`, `Finish`, or `[DONE]`). A stream
            // that ends without one is a truncated reply, not a clean stop
            // (vanilla parity; see the post-loop check below).
            let mut saw_terminal_finish = false;
            let mut prompt_tokens: u64 = 0;
            let mut completion_tokens: u64 = 0;
            let mut cache_read_tokens: u64 = 0;
            let mut cache_miss_tokens: u64 = 0;
            let mut last_emit = Instant::now() - Duration::from_millis(50);

            loop {
                let event_result = tokio::select! {
                    _ = token.cancelled() => {
                        tracing::info!("Stream cancelled for session {}", session_id);
                        break;
                    }
                    next = stream.next() => match next {
                        Some(event) => event,
                        None => break,
                    },
                };
                match event_result {
                    Ok(StreamEvent::TextDelta(text)) => {
                        turn_perf.mark_token();
                        let mut offset = 0;
                        if let Some(assistant) = session.messages.get_mut(assistant_index) {
                            offset = Self::append_delta_part(assistant, false, &text);
                        }
                        session.touch();
                        Self::emit_delta(
                            update_hook.as_ref(),
                            &session_id,
                            &assistant_message_id,
                            "text",
                            offset,
                            &text,
                        );
                        Self::maybe_emit_session_update(
                            update_hook.as_ref(),
                            session,
                            &mut last_emit,
                            false,
                        );
                    }
                    Ok(StreamEvent::TextStart) | Ok(StreamEvent::TextEnd) => {}
                    Ok(StreamEvent::ReasoningStart { .. }) => {}
                    Ok(StreamEvent::ReasoningDelta { text, .. }) => {
                        turn_perf.mark_token();
                        let mut offset = 0;
                        if let Some(assistant) = session.messages.get_mut(assistant_index) {
                            offset = Self::append_delta_part(assistant, true, &text);
                        }
                        session.touch();
                        Self::emit_delta(
                            update_hook.as_ref(),
                            &session_id,
                            &assistant_message_id,
                            "reasoning",
                            offset,
                            &text,
                        );
                        Self::maybe_emit_session_update(
                            update_hook.as_ref(),
                            session,
                            &mut last_emit,
                            false,
                        );
                    }
                    Ok(StreamEvent::ReasoningEnd { .. }) => {}
                    Ok(StreamEvent::ToolCallStart { id, name }) => match tool_calls.entry(id) {
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            entry.insert((name, String::new()));
                        }
                        std::collections::hash_map::Entry::Occupied(mut entry) => {
                            if entry.get().0.is_empty() {
                                entry.get_mut().0 = name;
                            }
                        }
                    },
                    Ok(StreamEvent::ToolCallDelta { id, input }) => {
                        let entry = tool_calls
                            .entry(id)
                            .or_insert_with(|| (String::new(), String::new()));
                        entry.1.push_str(&input);
                    }
                    Ok(StreamEvent::ToolCallEnd { id, name, input }) => {
                        let args_str = serde_json::to_string(&input).unwrap_or_default();
                        tool_calls.insert(id, (name, args_str));
                    }
                    Ok(StreamEvent::ToolInputStart { id, tool_name }) => {
                        match tool_calls.entry(id) {
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                entry.insert((tool_name, String::new()));
                            }
                            std::collections::hash_map::Entry::Occupied(mut entry) => {
                                if entry.get().0.is_empty() {
                                    entry.get_mut().0 = tool_name;
                                }
                            }
                        }
                    }
                    Ok(StreamEvent::ToolInputDelta { id, delta }) => {
                        let entry = tool_calls
                            .entry(id)
                            .or_insert_with(|| (String::new(), String::new()));
                        entry.1.push_str(&delta);
                    }
                    Ok(StreamEvent::ToolInputEnd { .. }) => {}
                    Ok(StreamEvent::FinishStep {
                        finish_reason: fr,
                        usage,
                        ..
                    }) => {
                        // Vanilla parity: a provider that reports an
                        // interruption as the finish reason (DeepSeek's
                        // `network_error` / `insufficient_system_resource`, a
                        // generic `error`) did not complete the reply. Fail the
                        // turn loudly instead of finalizing the partial output
                        // as a completed stop (session/llm/ai-sdk.ts maps
                        // `network_error` to a ProviderResponseStreamError).
                        if let Some(reason) = fr.as_deref() {
                            if Self::finish_reason_is_stream_interruption(reason) {
                                let progress =
                                    Self::stream_progress(session.messages.get(assistant_index));
                                let error = Self::describe_interrupted_stream(
                                    &provider_id,
                                    &model_id,
                                    Some(reason),
                                    progress,
                                );
                                tracing::error!(
                                    session = %session_id,
                                    provider = %provider_id,
                                    model = %model_id,
                                    finish_reason = reason,
                                    reasoning_chars = progress.0,
                                    text_chars = progress.1,
                                    tool_calls = progress.2,
                                    "Provider stream ended with an interruption finish reason"
                                );
                                turn_perf.mark_error(error.clone());
                                return Err(anyhow::anyhow!(error));
                            }
                        }
                        if fr.is_some() {
                            saw_terminal_finish = true;
                        }
                        finish_reason = fr;
                        prompt_tokens = usage.prompt_tokens;
                        completion_tokens = usage.completion_tokens;
                        cache_read_tokens = usage.cache_read_tokens;
                        cache_miss_tokens =
                            usage.prompt_tokens.saturating_sub(usage.cache_read_tokens);
                    }
                    Ok(StreamEvent::Usage {
                        prompt_tokens: pt,
                        completion_tokens: ct,
                        cache_read_tokens: crt,
                        cache_miss_tokens: cmt,
                    }) => {
                        prompt_tokens = pt;
                        completion_tokens = ct;
                        cache_read_tokens = crt;
                        cache_miss_tokens = cmt;
                    }
                    Ok(StreamEvent::Done | StreamEvent::Finish) => {
                        saw_terminal_finish = true;
                        break;
                    }
                    Ok(StreamEvent::Start) => {}
                    Ok(StreamEvent::Error(msg)) => {
                        tracing::error!("Stream error for session {}: {}", session_id, msg);
                        turn_perf.mark_error(msg.clone());
                        return Err(anyhow::anyhow!("Provider error: {}", msg));
                    }
                    // ToolResult/ToolError come from Responses API; legacy stream
                    // doesn't produce them — tool execution is handled below.
                    Ok(StreamEvent::ToolResult { .. } | StreamEvent::ToolError { .. }) => {}
                    Ok(StreamEvent::StartStep) => {}
                    Err(e) => {
                        tracing::error!("Stream error for session {}: {}", session_id, e);
                        turn_perf.mark_error(e.to_string());
                        return Err(anyhow::anyhow!("{}", e));
                    }
                }
            }

            // Vanilla parity: a stream that closes without ever producing a
            // terminal finish event (no `finish_reason`, no `Finish`, no
            // `[DONE]`) is a truncated reply. Vanilla fails such an aggregate
            // with "Provider stream ended without a terminal finish event"
            // (llm/route/client.ts) and its streaming processor surfaces the
            // error; ORT previously fell through and marked the partial output
            // as a completed turn, so the user saw the model "just stop" with
            // no error (EPIC-001 body-close-without-finish gap).
            if !token.is_cancelled() && !saw_terminal_finish {
                let progress = Self::stream_progress(session.messages.get(assistant_index));
                let error =
                    Self::describe_interrupted_stream(&provider_id, &model_id, None, progress);
                tracing::error!(
                    session = %session_id,
                    provider = %provider_id,
                    model = %model_id,
                    reasoning_chars = progress.0,
                    text_chars = progress.1,
                    tool_calls = progress.2,
                    "Provider stream ended without a terminal finish event"
                );
                turn_perf.mark_error(error.clone());
                return Err(anyhow::anyhow!(error));
            }

            // Finalize the placeholder assistant message with tool calls and usage.
            if let Some(assistant_msg) = session.messages.get_mut(assistant_index) {
                for (tc_id, (tc_name, tc_args)) in &tool_calls {
                    let input: serde_json::Value =
                        serde_json::from_str(tc_args).unwrap_or(serde_json::json!({}));
                    assistant_msg.parts.push(crate::MessagePart {
                        id: opencode_core::id::create(opencode_core::id::Prefix::Part, true, None),
                        part_type: PartType::ToolCall {
                            id: tc_id.clone(),
                            name: tc_name.clone(),
                            input,
                        },
                        created_at: chrono::Utc::now(),
                        message_id: None,
                    });
                }
                if let Some(reason) = finish_reason.clone() {
                    assistant_msg
                        .metadata
                        .insert("finish_reason".to_string(), serde_json::json!(reason));
                }
                assistant_msg.metadata.insert(
                    "completed_at".to_string(),
                    serde_json::json!(chrono::Utc::now().timestamp_millis()),
                );
                assistant_msg.metadata.insert(
                    "usage".to_string(),
                    serde_json::json!({
                        "prompt_tokens": prompt_tokens,
                        "completion_tokens": completion_tokens,
                        "cache_read_tokens": cache_read_tokens,
                        "cache_miss_tokens": cache_miss_tokens,
                    }),
                );
                assistant_msg.usage = Some(crate::message::MessageUsage {
                    input_tokens: prompt_tokens,
                    output_tokens: completion_tokens,
                    cache_read_tokens,
                    ..Default::default()
                });
            }

            // FUTURE-PROOFING-018: close the step in the turn-performance guard
            // and stamp per-step decode metrics onto the assistant message so the
            // TUI can render a tok/s readout from the transcript it already has.
            turn_perf.end_step(completion_tokens, finish_reason.clone());
            turn_perf.set_input(prompt_tokens, cache_read_tokens);
            if let Some(assistant_msg) = session.messages.get_mut(assistant_index) {
                if let Some(tok_s) = turn_perf.step_tok_s() {
                    assistant_msg
                        .metadata
                        .insert("perf_tok_per_s".to_string(), serde_json::json!(tok_s));
                }
                if let Some(ttft_ms) = turn_perf.ttft_ms() {
                    assistant_msg
                        .metadata
                        .insert("perf_ttft_ms".to_string(), serde_json::json!(ttft_ms));
                }
                if let Some(decode_ms) = turn_perf.step_decode_ms() {
                    assistant_msg
                        .metadata
                        .insert("perf_decode_ms".to_string(), serde_json::json!(decode_ms));
                }
            }

            let aggregated_usage = session.get_usage();
            session.update_usage(aggregated_usage);

            let mut has_tool_calls = session
                .messages
                .get(assistant_index)
                .map(|message| {
                    message
                        .parts
                        .iter()
                        .any(|p| matches!(p.part_type, PartType::ToolCall { .. }))
                })
                .unwrap_or(false);

            // BUG-118: a completed step that produced no parts at all (no text,
            // reasoning, or tool call) is an empty provider response. Before the
            // Anthropic SSE parser fix this surfaced as a silent stop (the model
            // "does nothing"); make it a loud, durable error instead of a
            // no-content turn that silently ends the session.
            let is_empty_step = session
                .messages
                .get(assistant_index)
                .map(|message| message.parts.is_empty())
                .unwrap_or(false);
            // A step that explicitly declares `tool-calls` may legitimately hand
            // off at the step boundary (queued-prompt steering) before any tool
            // call is materialized, so only treat a truly contentless step as an
            // empty response when it did not declare a tool step.
            let declares_tool_step = finish_reason.as_deref() == Some("tool-calls");
            if is_empty_step && !declares_tool_step && !token.is_cancelled() {
                let error = format!(
                    "Provider returned an empty response (provider={}, model={}); the turn produced no content. Check the selected model and provider.",
                    provider_id, model_id
                );
                tracing::error!(
                    session = %session_id,
                    provider = %provider_id,
                    model = %model_id,
                    "Provider returned an empty assistant turn"
                );
                turn_perf.mark_error(error.clone());
                Self::finalize_incomplete_turn(session, "empty-response", &error);
                Self::emit_session_update(update_hook.as_ref(), session);
                return Err(anyhow::anyhow!(error));
            }

            session.touch();
            Self::emit_session_update(update_hook.as_ref(), session);

            if Self::should_run_first_step_postprocessing(post_first_step_ran, has_tool_calls) {
                let _ = Self::summarize_session(
                    session,
                    &session_id,
                    &provider_id,
                    &model_id,
                    provider.as_ref(),
                )
                .await;
                // FEAT-107: the first-step summary already produced a readable
                // per-message title. If the dedicated title model failed (or was
                // never resolved), promote that title as a durable, still-
                // upgradeable auto title instead of leaving the creation
                // placeholder stranded forever.
                Self::promote_auto_title_from_summary(session, update_hook.as_ref());
                post_first_step_ran = true;
            }

            // Plugin hook: chat.message — notify plugins of new assistant message
            if let Some(assistant_message) = session.messages.get(assistant_index).cloned() {
                let hook_outputs = opencode_plugin::trigger_collect(
                    HookContext::new(HookEvent::ChatMessage)
                        .with_session(&session_id)
                        .with_data("model_id", serde_json::json!(&model_id))
                        .with_data("provider_id", serde_json::json!(&provider_id))
                        .with_data("message_id", serde_json::json!(&assistant_message.id))
                        .with_data("has_tool_calls", serde_json::json!(has_tool_calls))
                        .with_data("message", serde_json::json!(&assistant_message))
                        .with_data("parts", serde_json::json!(&assistant_message.parts)),
                )
                .await;
                if let Some(current_message) = session.messages.get_mut(assistant_index) {
                    apply_chat_message_hook_outputs(current_message, hook_outputs);
                }
                has_tool_calls = session
                    .messages
                    .get(assistant_index)
                    .map(|message| {
                        message
                            .parts
                            .iter()
                            .any(|p| matches!(p.part_type, PartType::ToolCall { .. }))
                    })
                    .unwrap_or(false);
            }

            if has_tool_calls {
                tracing::info!("Processing tool calls for session {}", session_id);

                // BUG-096: trip before executing when the model repeats the
                // same completed `(tool, canonical input)` across steps. The
                // guard is universal across model classes, but keeps the
                // operator kill switch.
                if shim_activation.repetition_guard {
                    let step_calls: Vec<(String, serde_json::Value)> = session
                        .messages
                        .get(assistant_index)
                        .map(|message| {
                            message
                                .parts
                                .iter()
                                .filter_map(|part| match &part.part_type {
                                    PartType::ToolCall { name, input, .. } => {
                                        Some((name.clone(), input.clone()))
                                    }
                                    _ => None,
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut tripped: Option<(String, serde_json::Value)> = None;
                    for (tool_name, input) in &step_calls {
                        if repetition_guard.observe(tool_name, input) {
                            tripped = Some((tool_name.clone(), input.clone()));
                        }
                    }
                    if let Some((tool_name, input)) = tripped {
                        let canonical = canonical_tool_input(&input);
                        opencode_tool::shims::record_firing(
                            opencode_tool::shims::Shim::RepetitionGuard,
                        );
                        tracing::warn!(
                            session = %session_id,
                            tool = %tool_name,
                            input = %canonical,
                            threshold = REPETITION_GUARD_THRESHOLD,
                            "Repetition guard tripped: identical tool call repeated"
                        );
                        let error = format!(
                            "repetition guard stopped the turn: `{tool_name}` was called {REPETITION_GUARD_THRESHOLD} times in a row with identical arguments ({canonical})"
                        );
                        if let Some(assistant) = session.messages.get_mut(assistant_index) {
                            assistant.add_text(error.clone());
                        }
                        Self::finalize_incomplete_turn(session, "repetition-guard", &error);
                        Self::emit_session_update(update_hook.as_ref(), session);
                        break;
                    }
                }

                let plan_path = session_plan_reminder(session).path.display().to_string();
                let mut tool_context = opencode_tool::ToolContext::new(
                    session_id.clone(),
                    session
                        .messages
                        .last()
                        .map(|m| m.id.clone())
                        .unwrap_or_default(),
                    session.directory.clone(),
                )
                .with_agent(String::new())
                .with_abort(token.clone())
                .with_plan_path(Some(plan_path))
                .with_loaded_instructions(loaded_instructions.clone());
                tool_context.extra.insert(
                    opencode_tool::shims::TOOL_CALL_REPAIR_CONTEXT_KEY.to_string(),
                    serde_json::json!(shim_activation.tool_call_repair),
                );

                if let Some(lsp_registry) = lsp_registry.as_ref() {
                    tool_context = tool_context.with_lsp_registry(lsp_registry.clone());
                }

                // SCOPE-019: inject the map-backed search capability on the same
                // model scope the provider uses; every other model gets grep only.
                if let Some(workspace_search) = opencode_scopemux::workspace_search_for_with_policy(
                    Some(workspace_intelligence_policy),
                    Some(&provider_id),
                    Some(&model_id),
                ) {
                    tool_context = tool_context.with_workspace_search(Some(workspace_search));
                }

                if let Some(ask_callback) = ask_callback.clone() {
                    tool_context = tool_context.with_ask(move |request| {
                        let ask_callback = ask_callback.clone();
                        async move { ask_callback(request).await }
                    });
                }

                if let Some(ask_question_callback) = ask_question_callback.clone() {
                    tool_context = tool_context.with_ask_question(move |questions| {
                        let ask_question_callback = ask_question_callback.clone();
                        async move { ask_question_callback(questions).await }
                    });
                }

                if let Some(create_subsession_callback) = create_subsession_callback.clone() {
                    tool_context = tool_context.with_create_subsession(
                        move |agent, title, model, disabled_tools| {
                            let create_subsession_callback = create_subsession_callback.clone();
                            async move {
                                create_subsession_callback(agent, title, model, disabled_tools)
                                    .await
                            }
                        },
                    );
                }

                if let Some(prompt_subsession_callback) = prompt_subsession_callback.clone() {
                    tool_context =
                        tool_context.with_prompt_subsession(move |session_id, prompt| {
                            let prompt_subsession_callback = prompt_subsession_callback.clone();
                            async move { prompt_subsession_callback(session_id, prompt).await }
                        });
                }

                tool_context = tool_context
                    .with_experimental_background_subagents(experimental_background_subagents);

                if let Some(background_subsession_callback) = background_subsession_callback.clone()
                {
                    tool_context = tool_context.with_background_subsession(move |request| {
                        let background_subsession_callback = background_subsession_callback.clone();
                        async move { background_subsession_callback(request).await }
                    });
                }

                if let Some(session_inspect_callback) = session_inspect_callback.clone() {
                    tool_context = tool_context.with_session_inspect(move |request| {
                        let session_inspect_callback = session_inspect_callback.clone();
                        async move { session_inspect_callback(request).await }
                    });
                }

                if let Some(resolve_subagent_callback) = resolve_subagent_callback.clone() {
                    tool_context = tool_context.with_resolve_subagent(move |name| {
                        let resolve_subagent_callback = resolve_subagent_callback.clone();
                        async move { resolve_subagent_callback(name).await }
                    });
                }

                let registry = Arc::new(opencode_tool::create_default_registry().await);
                if let Err(e) = Self::execute_tool_calls(
                    session,
                    registry,
                    tool_context,
                    provider.clone(),
                    &provider_id,
                    &model_id,
                )
                .await
                {
                    tracing::error!("Tool execution error for session {}: {}", session_id, e);
                    Self::append_missing_tool_results(
                        session,
                        format!("Tool execution failed before producing a result: {}", e),
                    );
                }
                Self::append_missing_tool_results(
                    session,
                    "Tool execution ended before producing a result".to_string(),
                );
                session.touch();
                Self::emit_session_update(update_hook.as_ref(), session);
                continue;
            }

            if finish_reason.as_deref() != Some("tool-calls") {
                tracing::info!(
                    "Prompt loop complete for session {} with finish: {:?}",
                    session_id,
                    finish_reason
                );
                break;
            }
        }

        // Abort handling: mark any pending tool calls as error when cancelled.
        // Mirrors TS processor.ts lines 393-409 where incomplete tool parts
        // are set to error status with "Tool execution aborted".
        if token.is_cancelled() {
            Self::mark_aborted(session);
            Self::abort_pending_tool_calls(session);
            turn_perf.mark_aborted();
        } else {
            turn_perf.mark_completed();
        }

        turn_perf.set_history(crate::perf::session_history_stats(session));
        session.touch();
        Self::emit_session_update(update_hook.as_ref(), session);

        Ok(())
    }

    fn should_run_first_step_postprocessing(
        post_first_step_ran: bool,
        has_tool_calls: bool,
    ) -> bool {
        !post_first_step_ran && !has_tool_calls
    }

    /// FEAT-107: promote an already-computed summary title to the durable
    /// session title while it is still eligible for upgrade.
    ///
    /// The first-step summarizer always stores a best-effort `summary_title` on
    /// the user message (LLM output, or a cleaned local fallback). Using it as a
    /// machine-owned, still-pending title guarantees a readable session name
    /// even when the dedicated title request fails on every prompt.
    fn promote_auto_title_from_summary(
        session: &mut Session,
        update_hook: Option<&SessionUpdateHook>,
    ) {
        if !session.should_generate_title() {
            return;
        }

        let Some(title) = first_user_summary_title(session) else {
            return;
        };

        session.set_auto_title(title);
        Self::emit_session_update(update_hook, session);
    }

    fn emit_session_update(update_hook: Option<&SessionUpdateHook>, session: &Session) {
        if let Some(hook) = update_hook {
            hook(SessionUpdate::Snapshot(Box::new(session.clone())));
        }
    }

    /// Emit one incremental append for token-rate rendering.
    fn emit_delta(
        update_hook: Option<&SessionUpdateHook>,
        session_id: &str,
        message_id: &str,
        field: &str,
        offset: usize,
        delta: &str,
    ) {
        if delta.is_empty() {
            return;
        }
        if let Some(hook) = update_hook {
            hook(SessionUpdate::Delta(SessionDelta {
                session_id: session_id.to_string(),
                message_id: message_id.to_string(),
                field: field.to_string(),
                offset,
                delta: delta.to_string(),
            }));
        }
    }

    fn maybe_emit_session_update(
        update_hook: Option<&SessionUpdateHook>,
        session: &Session,
        last_emit: &mut Instant,
        force: bool,
    ) {
        let elapsed = last_emit.elapsed();
        if force || elapsed >= Duration::from_millis(50) {
            Self::emit_session_update(update_hook, session);
            *last_emit = Instant::now();
        }
    }

    /// Append `delta` to the trailing part of the requested kind and return the
    /// byte offset at which the append began (0 when a new part is created).
    fn append_delta_part(message: &mut SessionMessage, reasoning: bool, delta: &str) -> usize {
        if delta.is_empty() {
            return 0;
        }

        for part in message.parts.iter_mut().rev() {
            match (&mut part.part_type, reasoning) {
                (PartType::Reasoning { text }, true) => {
                    let offset = text.len();
                    text.push_str(delta);
                    return offset;
                }
                (PartType::Text { text, .. }, false) => {
                    let offset = text.len();
                    text.push_str(delta);
                    return offset;
                }
                _ => {}
            }
        }

        message.parts.push(crate::MessagePart {
            id: opencode_core::id::create(opencode_core::id::Prefix::Part, true, None),
            part_type: if reasoning {
                PartType::Reasoning {
                    text: delta.to_string(),
                }
            } else {
                PartType::Text {
                    text: delta.to_string(),
                    synthetic: None,
                    ignored: None,
                }
            },
            created_at: chrono::Utc::now(),
            message_id: None,
        });
        0
    }

    fn mark_aborted(session: &mut Session) {
        Self::mark_finished(session, "aborted", "aborted", "Aborted by user.");
    }

    /// Mark the session's last assistant turn as finished with the given reason
    /// and error, ensuring it carries provider-valid content.
    fn mark_finished(session: &mut Session, finish_reason: &str, error: &str, fallback_text: &str) {
        let assistant = session
            .messages
            .iter_mut()
            .rev()
            .find(|message| matches!(message.role, MessageRole::Assistant));
        let assistant = match assistant {
            Some(assistant) => assistant,
            None => {
                session
                    .messages
                    .push(SessionMessage::assistant(session.id.clone()));
                session.messages.last_mut().expect("just pushed assistant")
            }
        };

        assistant
            .metadata
            .insert("error".to_string(), serde_json::json!(error));
        assistant.metadata.insert(
            "finish_reason".to_string(),
            serde_json::json!(finish_reason),
        );
        // Stamp completion so a finalized-without-terminal run carries the same
        // durable terminal record shape as a normal finish (BUG-043).
        assistant.metadata.insert(
            "completed_at".to_string(),
            serde_json::json!(chrono::Utc::now().timestamp_millis()),
        );
        // Only real assistant output (text or a tool call) makes the message a
        // valid provider turn. A run interrupted during its thinking phase can
        // hold nothing but reasoning, and reasoning is not serialized as
        // assistant content, so such a turn must still receive visible text or
        // the next request fails with "content or tool_calls must be set".
        let has_valid_content = assistant.parts.iter().any(|part| match &part.part_type {
            PartType::Text { text, .. } => !text.is_empty(),
            PartType::ToolCall { .. } => true,
            _ => false,
        });
        if !has_valid_content {
            assistant.add_text(fallback_text);
        }
    }

    /// Force a run that ended without a terminal state (abort, panic, or
    /// timeout) into a durable, provider-valid terminal state: mark the last
    /// assistant turn finished with an error and resolve any tool calls that
    /// never produced a result.
    pub fn finalize_incomplete_turn(session: &mut Session, finish_reason: &str, error: &str) {
        let message = format!("Run ended before completion: {}", error);
        Self::mark_finished(session, finish_reason, error, &message);
        Self::resolve_pending_tool_calls(session, &message);
    }

    /// Mark any tool calls that lack a corresponding tool result as aborted.
    ///
    /// When the prompt loop is cancelled mid-execution, some tool calls in the
    /// assistant messages may not have received their results yet. This mirrors
    /// the TS abort handling in processor.ts that sets incomplete tool parts to
    /// error status with "Tool execution aborted".
    fn unresolved_tool_call_ids(session: &Session) -> Vec<String> {
        let mut resolved_call_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for msg in &session.messages {
            for part in &msg.parts {
                if let PartType::ToolResult { tool_call_id, .. } = &part.part_type {
                    resolved_call_ids.insert(tool_call_id.clone());
                }
            }
        }

        let mut pending_calls: Vec<String> = Vec::new();
        for msg in &session.messages {
            for part in &msg.parts {
                if let PartType::ToolCall { id, .. } = &part.part_type {
                    if !resolved_call_ids.contains(id) {
                        pending_calls.push(id.clone());
                    }
                }
            }
        }

        pending_calls
    }

    fn append_missing_tool_results(session: &mut Session, content: String) -> usize {
        let pending_calls = Self::unresolved_tool_call_ids(session);
        if pending_calls.is_empty() {
            return 0;
        }

        tracing::warn!(
            count = pending_calls.len(),
            "Appending error results for unresolved tool calls"
        );

        let repaired_count = pending_calls.len();
        let mut result_message = SessionMessage::assistant(session.id.clone());
        for call_id in pending_calls {
            result_message.add_tool_result(call_id, content.clone(), true);
        }
        session.messages.push(result_message);
        repaired_count
    }

    fn abort_pending_tool_calls(session: &mut Session) {
        Self::resolve_pending_tool_calls(session, "Tool execution aborted");
    }

    fn resolve_pending_tool_calls(session: &mut Session, content: &str) {
        let pending_calls = Self::unresolved_tool_call_ids(session);

        if pending_calls.is_empty() {
            return;
        }

        tracing::info!(
            count = pending_calls.len(),
            "Resolving pending tool calls with error results"
        );

        let mut result_message = SessionMessage::assistant(session.id.clone());
        for call_id in pending_calls {
            result_message.add_tool_result(call_id, content.to_string(), true);
        }
        session.messages.push(result_message);
    }

    pub async fn execute_tool_calls(
        session: &mut Session,
        tool_registry: Arc<opencode_tool::ToolRegistry>,
        ctx: opencode_tool::ToolContext,
        provider: Arc<dyn Provider>,
        provider_id: &str,
        model_id: &str,
    ) -> anyhow::Result<()> {
        let last_assistant = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant));

        let tool_calls: Vec<(String, String, serde_json::Value)> = match last_assistant {
            Some(msg) => msg
                .parts
                .iter()
                .filter_map(|p| match &p.part_type {
                    PartType::ToolCall { id, name, input } => {
                        Some((id.clone(), name.clone(), input.clone()))
                    }
                    _ => None,
                })
                .collect(),
            None => return Ok(()),
        };

        if tool_calls.is_empty() {
            return Ok(());
        }

        let subsessions = Arc::new(Mutex::new(Self::load_persisted_subsessions(session)));
        let default_model = format!("{}:{}", provider_id, model_id);
        // Prefer server-owned real child-session callbacks when the caller
        // installed them; only fall back to the in-memory `task_*` subsession
        // map otherwise. Without this guard the fallback would silently shadow
        // the server's real child sessions (FEAT-045).
        let ctx = if ctx.create_subsession.is_none() && ctx.prompt_subsession.is_none() {
            Self::with_persistent_subsession_callbacks(
                ctx,
                subsessions.clone(),
                provider,
                tool_registry.clone(),
                default_model,
            )
        } else {
            ctx
        };

        let tool_results_msg = {
            let mut msg = SessionMessage::assistant(ctx.session_id.clone());
            for (call_id, tool_name, input) in tool_calls {
                // BUG-057: once the prompt is cancelled, do not execute any
                // remaining parallel/sequential tool calls. Each unstarted call
                // gets an aborted error result instead of continuing work the
                // user just stopped.
                let result = if ctx.is_cancelled() {
                    ("Tool execution aborted".to_string(), true)
                } else {
                    let mut tool_ctx = ctx.clone();
                    tool_ctx.call_id = Some(call_id.clone());
                    match tool_registry.execute(&tool_name, input, tool_ctx).await {
                        Ok(result) => (result.output, false),
                        Err(opencode_tool::ToolError::Cancelled) => {
                            ("Tool execution aborted".to_string(), true)
                        }
                        Err(e) => (format!("Error: {}", e), true),
                    }
                };

                msg.parts.push(crate::MessagePart {
                    id: format!("prt_{}", uuid::Uuid::new_v4()),
                    part_type: PartType::ToolResult {
                        tool_call_id: call_id,
                        content: result.0,
                        is_error: result.1,
                    },
                    created_at: chrono::Utc::now(),
                    message_id: None,
                });
            }
            msg
        };

        session.messages.push(tool_results_msg);
        let persisted = subsessions.lock().await.clone();
        Self::save_persisted_subsessions(session, &persisted);
        Ok(())
    }

    fn mcp_tools_from_session(session: &Session) -> Vec<ToolDefinition> {
        session
            .metadata
            .get("mcp_tools")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let name = item.get("name").and_then(|v| v.as_str())?.to_string();
                        let description = item
                            .get("description")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let parameters = item
                            .get("parameters")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({"type":"object"}));
                        Some(ToolDefinition {
                            name,
                            description,
                            parameters,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn load_persisted_subsessions(session: &Session) -> HashMap<String, PersistedSubsession> {
        session
            .metadata
            .get("subsessions")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    fn save_persisted_subsessions(
        session: &mut Session,
        subsessions: &HashMap<String, PersistedSubsession>,
    ) {
        if subsessions.is_empty() {
            session.metadata.remove("subsessions");
            return;
        }
        if let Ok(value) = serde_json::to_value(subsessions) {
            session.metadata.insert("subsessions".to_string(), value);
        }
    }

    fn with_persistent_subsession_callbacks(
        ctx: opencode_tool::ToolContext,
        subsessions: Arc<Mutex<HashMap<String, PersistedSubsession>>>,
        provider: Arc<dyn Provider>,
        tool_registry: Arc<opencode_tool::ToolRegistry>,
        default_model: String,
    ) -> opencode_tool::ToolContext {
        let ctx = ctx.with_get_last_model({
            let default_model = default_model.clone();
            move |_session_id| {
                let default_model = default_model.clone();
                async move { Ok(Some(default_model)) }
            }
        });

        let ctx = ctx.with_create_subsession({
            let subsessions = subsessions.clone();
            move |agent, _title, model, disabled_tools| {
                let subsessions = subsessions.clone();
                async move {
                    let session_id = format!("task_{}_{}", agent, uuid::Uuid::new_v4().simple());
                    let mut state = subsessions.lock().await;
                    state.insert(
                        session_id.clone(),
                        PersistedSubsession {
                            agent,
                            model,
                            disabled_tools,
                            history: Vec::new(),
                        },
                    );
                    Ok(session_id)
                }
            }
        });

        ctx.with_prompt_subsession(move |session_id, prompt| {
            let subsessions = subsessions.clone();
            let provider = provider.clone();
            let tool_registry = tool_registry.clone();
            let default_model = default_model.clone();

            async move {
                let current = {
                    let state = subsessions.lock().await;
                    state.get(&session_id).cloned()
                }
                .ok_or_else(|| {
                    opencode_tool::ToolError::ExecutionError(format!(
                        "Unknown subagent session: {}. Start without task_id first.",
                        session_id
                    ))
                })?;

                let output = Self::execute_persisted_subsession_prompt(
                    &current,
                    &prompt,
                    provider,
                    tool_registry,
                    &default_model,
                )
                .await
                .map_err(|e| opencode_tool::ToolError::ExecutionError(e.to_string()))?;

                let mut state = subsessions.lock().await;
                if let Some(existing) = state.get_mut(&session_id) {
                    existing.history.push(PersistedSubsessionTurn {
                        prompt,
                        output: output.clone(),
                    });
                }
                Ok(opencode_tool::SubsessionPromptOutcome::Completed(output))
            }
        })
    }

    async fn execute_persisted_subsession_prompt(
        subsession: &PersistedSubsession,
        prompt: &str,
        provider: Arc<dyn Provider>,
        tool_registry: Arc<opencode_tool::ToolRegistry>,
        default_model: &str,
    ) -> anyhow::Result<String> {
        let mut model =
            Self::parse_model_string(subsession.model.as_deref().unwrap_or(default_model));
        if model.provider_id == "default" && model.model_id == "default" {
            model = Self::parse_model_string(default_model);
        }

        let composed_prompt = Self::compose_subsession_prompt(&subsession.history, prompt);
        let mut executor =
            SubtaskExecutor::new(&subsession.agent, &composed_prompt).with_model(model);
        executor.agent_params = AgentParams {
            max_tokens: Some(2048),
            temperature: Some(0.2),
            top_p: None,
            // Subtask execution goes through the agent executor, which already
            // applies the agent's own `max_steps`.
            max_steps: None,
        };

        executor
            .execute_inline(provider, &tool_registry, &subsession.disabled_tools)
            .await
    }

    fn parse_model_string(raw: &str) -> ModelRef {
        if let Some((provider_id, model_id)) = raw.split_once(':').or_else(|| raw.split_once('/')) {
            return ModelRef {
                provider_id: provider_id.to_string(),
                model_id: model_id.to_string(),
            };
        }
        if raw.is_empty() {
            return ModelRef {
                provider_id: "default".to_string(),
                model_id: "default".to_string(),
            };
        }
        ModelRef {
            provider_id: "default".to_string(),
            model_id: raw.to_string(),
        }
    }

    fn compose_subsession_prompt(history: &[PersistedSubsessionTurn], prompt: &str) -> String {
        if history.is_empty() {
            return prompt.to_string();
        }

        let history_text = history
            .iter()
            .rev()
            .take(8)
            .rev()
            .map(|turn| format!("User:\n{}\n\nAssistant:\n{}", turn.prompt, turn.output))
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");

        format!(
            "Continue this subtask session.\n\nPrevious conversation:\n{}\n\nNew request:\n{}",
            history_text, prompt
        )
    }

    fn build_chat_messages(
        session_messages: &[SessionMessage],
        system_prompt: Option<&str>,
        dynamic_context: Option<&str>,
    ) -> anyhow::Result<Vec<Message>> {
        let mut messages = Vec::new();

        // The stable system prompt leads so a date/environment/skills change
        // cannot rewrite the cached prefix; dynamic context follows as its own
        // system message and the conversation history stays byte-identical.
        if let Some(system) = system_prompt {
            messages.push(Message::system(system));
        }
        if let Some(dynamic) = dynamic_context {
            if !dynamic.is_empty() {
                messages.push(Message::system(dynamic));
            }
        }

        for msg in session_messages {
            let content = Self::parts_to_content(&msg.parts);
            let role = match msg.role {
                MessageRole::User => Role::User,
                MessageRole::Assistant => Role::Assistant,
                MessageRole::System => Role::System,
                MessageRole::Tool => Role::Tool,
            };

            messages.push(Message {
                role,
                content,
                cache_control: None,
                provider_options: None,
            });
        }

        Ok(messages)
    }

    fn parts_to_content(parts: &[crate::MessagePart]) -> Content {
        let has_parts = parts
            .iter()
            .any(|p| !matches!(p.part_type, PartType::Text { .. }));

        if !has_parts {
            let text = parts
                .iter()
                .filter_map(|p| match &p.part_type {
                    PartType::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            return Content::Text(text);
        }

        let content_parts: Vec<ContentPart> = parts
            .iter()
            .filter_map(|p| match &p.part_type {
                PartType::Text { text, .. } => Some(ContentPart {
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
                PartType::ToolCall { id, name, input } => Some(ContentPart {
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
                }),
                PartType::ToolResult {
                    tool_call_id,
                    content,
                    is_error,
                } => Some(ContentPart {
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
                PartType::Reasoning { text } => Some(ContentPart {
                    content_type: "reasoning".to_string(),
                    text: Some(text.clone()),
                    image_url: None,
                    tool_use: None,
                    tool_result: None,
                    cache_control: None,
                    filename: None,
                    media_type: None,
                    provider_options: None,
                }),
                PartType::Compaction { summary } => Some(ContentPart {
                    // The compaction summary replaces the dropped history, so it
                    // must reach the model as normal assistant context. Dropping
                    // it here would discard the only surviving trace of the prior
                    // conversation.
                    content_type: "text".to_string(),
                    text: Some(summary.clone()),
                    image_url: None,
                    tool_use: None,
                    tool_result: None,
                    cache_control: None,
                    filename: None,
                    media_type: None,
                    provider_options: None,
                }),
                PartType::File {
                    url,
                    filename,
                    mime,
                } => Some(ContentPart {
                    content_type: "file".to_string(),
                    text: None,
                    image_url: Some(opencode_provider::ImageUrl { url: url.clone() }),
                    tool_use: None,
                    tool_result: None,
                    cache_control: None,
                    filename: Some(filename.clone()),
                    media_type: Some(mime.clone()),
                    provider_options: None,
                }),
                _ => None,
            })
            .collect();

        Content::Parts(content_parts)
    }

    #[allow(dead_code)]
    fn process_response(response: &ChatResponse) -> SessionMessage {
        let now = chrono::Utc::now();

        let content = response
            .choices
            .first()
            .map(|c| c.message.content.clone())
            .unwrap_or(Content::Text(String::new()));

        let finish_reason = response
            .choices
            .first()
            .and_then(|c| c.finish_reason.clone());

        let parts = match content {
            Content::Text(text) => vec![crate::MessagePart {
                id: format!("prt_{}", uuid::Uuid::new_v4()),
                part_type: PartType::Text {
                    text,
                    synthetic: None,
                    ignored: None,
                },
                created_at: now,
                message_id: None,
            }],
            Content::Parts(content_parts) => content_parts
                .into_iter()
                .filter_map(|p| match p.content_type.as_str() {
                    "text" => p.text.map(|text| crate::MessagePart {
                        id: format!("prt_{}", uuid::Uuid::new_v4()),
                        part_type: PartType::Text {
                            text,
                            synthetic: None,
                            ignored: None,
                        },
                        created_at: now,
                        message_id: None,
                    }),
                    "tool_use" => p.tool_use.map(|tu| crate::MessagePart {
                        id: format!("prt_{}", uuid::Uuid::new_v4()),
                        part_type: PartType::ToolCall {
                            id: tu.id,
                            name: tu.name,
                            input: tu.input,
                        },
                        created_at: now,
                        message_id: None,
                    }),
                    _ => None,
                })
                .collect(),
        };

        SessionMessage {
            id: format!("msg_{}", uuid::Uuid::new_v4()),
            session_id: String::new(),
            role: MessageRole::Assistant,
            parts,
            created_at: now,
            metadata: {
                let mut m = HashMap::new();
                if let Some(usage) = &response.usage {
                    m.insert(
                        "tokens_input".to_string(),
                        serde_json::json!(usage.prompt_tokens),
                    );
                    m.insert(
                        "tokens_output".to_string(),
                        serde_json::json!(usage.completion_tokens),
                    );
                    m.insert(
                        "cache_read_tokens".to_string(),
                        serde_json::json!(usage.cache_read_tokens()),
                    );
                    m.insert(
                        "cache_miss_tokens".to_string(),
                        serde_json::json!(usage.cache_miss_tokens()),
                    );
                }
                if let Some(reason) = finish_reason {
                    m.insert("finish_reason".to_string(), serde_json::json!(reason));
                }
                m
            },
            usage: None,
        }
    }

    fn collect_pending_subtasks(message: &SessionMessage) -> Vec<PendingSubtask> {
        let metadata_by_id: HashMap<String, (String, String, String)> = message
            .metadata
            .get("pending_subtasks")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let id = item.get("id").and_then(|v| v.as_str())?.to_string();
                        let agent = item
                            .get("agent")
                            .and_then(|v| v.as_str())
                            .unwrap_or("build")
                            .to_string();
                        let prompt = item
                            .get("prompt")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let description = item
                            .get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        Some((id, (agent, prompt, description)))
                    })
                    .collect()
            })
            .unwrap_or_default();

        message
            .parts
            .iter()
            .enumerate()
            .filter_map(|(part_index, part)| match &part.part_type {
                PartType::Subtask {
                    id,
                    description,
                    status,
                } if status == "pending" => {
                    let (agent, prompt, meta_description) = metadata_by_id
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| (id.clone(), description.clone(), description.clone()));
                    let description = if meta_description.is_empty() {
                        description.clone()
                    } else {
                        meta_description
                    };
                    let prompt = if prompt.trim().is_empty() {
                        description.clone()
                    } else {
                        prompt
                    };
                    Some(PendingSubtask {
                        part_index,
                        subtask_id: id.clone(),
                        agent,
                        prompt,
                        description,
                    })
                }
                _ => None,
            })
            .collect()
    }

    async fn process_pending_subtasks(
        session: &mut Session,
        provider: Arc<dyn Provider>,
        model_id: &str,
        provider_id: &str,
    ) -> anyhow::Result<bool> {
        let last_user_idx = session
            .messages
            .iter()
            .rposition(|m| matches!(m.role, MessageRole::User));
        let Some(last_user_idx) = last_user_idx else {
            return Ok(false);
        };

        let pending = Self::collect_pending_subtasks(&session.messages[last_user_idx]);
        if pending.is_empty() {
            return Ok(false);
        }

        let mut results: Vec<(usize, String, bool, String, String)> = Vec::new();
        let tool_registry = Arc::new(opencode_tool::create_default_registry().await);
        let mut persisted = Self::load_persisted_subsessions(session);
        let default_model = format!("{}:{}", provider_id, model_id);
        let user_text = session.messages[last_user_idx].get_text();

        for subtask in &pending {
            let combined_prompt = if user_text.trim().is_empty() {
                subtask.prompt.clone()
            } else {
                format!("{}\n\nSubtask: {}", user_text, subtask.prompt)
            };
            let subsession_id = format!("task_subtask_{}", subtask.subtask_id);
            persisted
                .entry(subsession_id.clone())
                .or_insert_with(|| PersistedSubsession {
                    agent: subtask.agent.clone(),
                    model: Some(default_model.clone()),
                    disabled_tools: Vec::new(),
                    history: Vec::new(),
                });
            let state_snapshot =
                persisted
                    .get(&subsession_id)
                    .cloned()
                    .unwrap_or(PersistedSubsession {
                        agent: subtask.agent.clone(),
                        model: Some(default_model.clone()),
                        disabled_tools: Vec::new(),
                        history: Vec::new(),
                    });

            match Self::execute_persisted_subsession_prompt(
                &state_snapshot,
                &combined_prompt,
                provider.clone(),
                tool_registry.clone(),
                &default_model,
            )
            .await
            {
                Ok(output) => {
                    if let Some(existing) = persisted.get_mut(&subsession_id) {
                        existing.history.push(PersistedSubsessionTurn {
                            prompt: combined_prompt,
                            output: output.clone(),
                        });
                    }
                    results.push((
                        subtask.part_index,
                        subtask.subtask_id.clone(),
                        false,
                        subtask.description.clone(),
                        output,
                    ));
                }
                Err(error) => {
                    results.push((
                        subtask.part_index,
                        subtask.subtask_id.clone(),
                        true,
                        subtask.description.clone(),
                        error.to_string(),
                    ));
                }
            }
        }

        for (part_index, subtask_id, is_error, description, output) in results {
            if let Some(part) = session.messages[last_user_idx].parts.get_mut(part_index) {
                if let PartType::Subtask { status, .. } = &mut part.part_type {
                    *status = if is_error {
                        "error".to_string()
                    } else {
                        "completed".to_string()
                    };
                }
            }

            let assistant = session.add_assistant_message();
            assistant
                .metadata
                .insert("subtask_id".to_string(), serde_json::json!(subtask_id));
            assistant.metadata.insert(
                "subtask_status".to_string(),
                serde_json::json!(if is_error { "error" } else { "completed" }),
            );
            assistant.add_text(format!(
                "Subtask `{}` {}:\n{}",
                description,
                if is_error { "failed" } else { "completed" },
                output
            ));
        }

        Self::save_persisted_subsessions(session, &persisted);

        Ok(true)
    }

    fn filter_compacted_messages(messages: &[SessionMessage]) -> Vec<SessionMessage> {
        let start = messages
            .iter()
            .rposition(|m| {
                m.parts
                    .iter()
                    .any(|p| matches!(p.part_type, PartType::Compaction { .. }))
            })
            .unwrap_or(0);
        messages[start..].to_vec()
    }

    /// Resolve the model's context/output limits from the provider's model
    /// catalog. Limits are never guessed by model name (BUG-076): a model with
    /// no provider-declared context window is not runnable and the caller must
    /// refuse it rather than assume a window such as 128k.
    fn resolve_model_limits(
        provider: &dyn Provider,
        model_id: &str,
        max_output_tokens: Option<u64>,
    ) -> anyhow::Result<ModelLimits> {
        let model = provider.get_model(model_id).ok_or_else(|| {
            anyhow::anyhow!(
                "Model '{model_id}' has no provider-declared token limits; ORT refuses to run \
                 models with unknown context windows. Add provider.<id>.models.{model_id}.limit.{{context,output}} \
                 to your config or select a model that publishes its limits."
            )
        })?;

        if model.context_window == 0 {
            return Err(anyhow::anyhow!(
                "Model '{model_id}' is missing a provider-declared context limit \
                 (limit.context); ORT refuses to run models with unknown context windows. \
                 Set provider.<id>.models.{model_id}.limit.context or use a catalog model."
            ));
        }

        let max_output = max_output_tokens
            .or_else(|| Some(model.max_output_tokens).filter(|value| *value > 0))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Model '{model_id}' is missing a provider-declared output limit \
                     (limit.output) and no max_tokens is configured; set \
                     provider.<id>.models.{model_id}.limit.output or use a catalog model."
                )
            })?;

        Ok(ModelLimits {
            context: model.context_window,
            max_input: None,
            max_output,
        })
    }

    /// Whether a provider error means the request exceeded the model's context
    /// window. Checks the typed variant and the formatted message, because not
    /// every provider module maps its 400 into `ProviderError::ContextOverflow`.
    fn provider_error_is_overflow(error: &ProviderError) -> bool {
        matches!(error, ProviderError::ContextOverflow(_))
            || ProviderError::is_overflow(&error.to_string())
    }

    /// Whether a provider finish reason signals an interrupted/aborted stream
    /// rather than a completed reply. Mirrors the interruption cases vanilla
    /// turns into a `ProviderResponseStreamError` (`network_error`) plus the
    /// DeepSeek overload marker, which also means the response is incomplete.
    fn finish_reason_is_stream_interruption(reason: &str) -> bool {
        matches!(
            reason,
            "network_error" | "insufficient_system_resource" | "server_error" | "error"
        )
    }

    /// Count the visible progress of a partially-built assistant message so an
    /// interrupted-stream error can explain exactly how much output was cut off.
    fn stream_progress(message: Option<&SessionMessage>) -> (usize, usize, usize) {
        let mut reasoning_chars = 0usize;
        let mut text_chars = 0usize;
        let mut tool_calls = 0usize;
        if let Some(message) = message {
            for part in &message.parts {
                match &part.part_type {
                    PartType::Reasoning { text } => reasoning_chars += text.chars().count(),
                    PartType::Text { text, .. } => text_chars += text.chars().count(),
                    PartType::ToolCall { .. } => tool_calls += 1,
                    _ => {}
                }
            }
        }
        (reasoning_chars, text_chars, tool_calls)
    }

    /// Build a descriptive, provider-tagged error for an interrupted stream so
    /// the failure is actionable (which provider/model, how much output arrived,
    /// what ended it) instead of a generic "Provider error".
    fn describe_interrupted_stream(
        provider_id: &str,
        model_id: &str,
        finish_reason: Option<&str>,
        (reasoning_chars, text_chars, tool_calls): (usize, usize, usize),
    ) -> String {
        let received = format!(
            "{reasoning_chars} reasoning char(s), {text_chars} text char(s), {tool_calls} tool call(s)"
        );
        match finish_reason {
            Some(reason) => format!(
                "Provider stream interrupted by finish_reason \"{reason}\" from {provider_id}/{model_id} after {received}; the provider aborted a response that was not complete. Re-issue the prompt to retry."
            ),
            None => format!(
                "Provider stream ended without a terminal finish event from {provider_id}/{model_id} after {received}: the connection closed without a finish_reason or [DONE] marker, so the reply is truncated. Re-issue the prompt to retry."
            ),
        }
    }

    async fn ensure_title(session: &mut Session, provider: Arc<dyn Provider>, model_id: &str) {
        let session_id = session.id.clone();
        let Some(first_user_text) = session_title_source(session) else {
            return;
        };

        let Some(title) =
            generate_session_title_llm(&first_user_text, provider, model_id, &session_id).await
        else {
            return;
        };

        // A manual rename may have landed while the title model was running.
        if !session.should_generate_title() {
            return;
        }

        let title = title.trim();
        if title.is_empty() {
            return;
        }

        session.finalize_auto_title(title);
    }

    fn to_message_with_parts(
        messages: &[SessionMessage],
        provider_id: &str,
        model_id: &str,
    ) -> Vec<MessageWithParts> {
        let mut out = Vec::with_capacity(messages.len());
        let mut last_user_id = String::new();

        for msg in messages {
            let created = msg.created_at.timestamp_millis();
            let mut parts: Vec<V2Part> = msg
                .parts
                .iter()
                .filter_map(|part| match &part.part_type {
                    PartType::Text { text, .. } => Some(V2Part::Text {
                        id: part.id.clone(),
                        session_id: msg.session_id.clone(),
                        message_id: msg.id.clone(),
                        text: text.clone(),
                        synthetic: None,
                        ignored: None,
                        time: None,
                        metadata: None,
                    }),
                    PartType::File {
                        url,
                        filename,
                        mime,
                    } => Some(V2Part::File(crate::message_v2::FilePart {
                        id: part.id.clone(),
                        session_id: msg.session_id.clone(),
                        message_id: msg.id.clone(),
                        mime: mime.clone(),
                        url: url.clone(),
                        filename: Some(filename.clone()),
                        source: None,
                    })),
                    PartType::Compaction { .. } => Some(V2Part::Compaction(V2CompactionPart {
                        id: part.id.clone(),
                        session_id: msg.session_id.clone(),
                        message_id: msg.id.clone(),
                        auto: false,
                    })),
                    _ => None,
                })
                .collect();

            if let Some(snapshot) = msg
                .metadata
                .get("step_start_snapshot")
                .or_else(|| msg.metadata.get("snapshot"))
                .and_then(|v| v.as_str())
            {
                parts.push(V2Part::StepStart(StepStartPart {
                    id: format!("prt_{}", uuid::Uuid::new_v4()),
                    session_id: msg.session_id.clone(),
                    message_id: msg.id.clone(),
                    snapshot: Some(snapshot.to_string()),
                }));
            }
            if let Some(snapshot) = msg
                .metadata
                .get("step_finish_snapshot")
                .and_then(|v| v.as_str())
            {
                let input = msg
                    .metadata
                    .get("tokens_input")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .clamp(0, i32::MAX as i64) as i32;
                let output = msg
                    .metadata
                    .get("tokens_output")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    .clamp(0, i32::MAX as i64) as i32;
                parts.push(V2Part::StepFinish(StepFinishPart {
                    id: format!("prt_{}", uuid::Uuid::new_v4()),
                    session_id: msg.session_id.clone(),
                    message_id: msg.id.clone(),
                    reason: msg
                        .metadata
                        .get("finish_reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("stop")
                        .to_string(),
                    snapshot: Some(snapshot.to_string()),
                    cost: msg
                        .metadata
                        .get("cost")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0),
                    tokens: StepTokens {
                        total: Some(input.saturating_add(output)),
                        input,
                        output,
                        reasoning: 0,
                        cache: CacheTokens { read: 0, write: 0 },
                    },
                }));
            }

            let info = match msg.role {
                MessageRole::User => {
                    last_user_id = msg.id.clone();
                    MessageInfo::User {
                        id: msg.id.clone(),
                        session_id: msg.session_id.clone(),
                        time: UserTime { created },
                        agent: msg
                            .metadata
                            .get("agent")
                            .and_then(|v| v.as_str())
                            .unwrap_or("build")
                            .to_string(),
                        model: V2ModelRef {
                            provider_id: msg
                                .metadata
                                .get("model_provider")
                                .and_then(|v| v.as_str())
                                .unwrap_or(provider_id)
                                .to_string(),
                            model_id: msg
                                .metadata
                                .get("model_id")
                                .and_then(|v| v.as_str())
                                .unwrap_or(model_id)
                                .to_string(),
                        },
                        format: None,
                        summary: None,
                        system: None,
                        tools: None,
                        variant: msg
                            .metadata
                            .get("variant")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    }
                }
                _ => {
                    let input = msg
                        .metadata
                        .get("tokens_input")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0)
                        .clamp(0, i32::MAX as i64) as i32;
                    let output = msg
                        .metadata
                        .get("tokens_output")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0)
                        .clamp(0, i32::MAX as i64) as i32;
                    MessageInfo::Assistant {
                        id: msg.id.clone(),
                        session_id: msg.session_id.clone(),
                        time: AssistantTime {
                            created,
                            completed: Some(created),
                        },
                        parent_id: if last_user_id.is_empty() {
                            msg.id.clone()
                        } else {
                            last_user_id.clone()
                        },
                        model_id: msg
                            .metadata
                            .get("model_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or(model_id)
                            .to_string(),
                        provider_id: msg
                            .metadata
                            .get("model_provider")
                            .and_then(|v| v.as_str())
                            .unwrap_or(provider_id)
                            .to_string(),
                        mode: msg
                            .metadata
                            .get("mode")
                            .and_then(|v| v.as_str())
                            .unwrap_or("default")
                            .to_string(),
                        agent: msg
                            .metadata
                            .get("agent")
                            .and_then(|v| v.as_str())
                            .unwrap_or("build")
                            .to_string(),
                        path: MessagePath {
                            cwd: ".".to_string(),
                            root: ".".to_string(),
                        },
                        summary: None,
                        cost: msg
                            .metadata
                            .get("cost")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0),
                        tokens: AssistantTokens {
                            total: Some(input.saturating_add(output)),
                            input,
                            output,
                            reasoning: 0,
                            cache: CacheTokens { read: 0, write: 0 },
                        },
                        error: None,
                        structured: None,
                        variant: msg
                            .metadata
                            .get("variant")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                        finish: msg
                            .metadata
                            .get("finish_reason")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string()),
                    }
                }
            };

            out.push(MessageWithParts { info, parts });
        }

        out
    }

    async fn summarize_session(
        session: &mut Session,
        session_id: &str,
        provider_id: &str,
        model_id: &str,
        provider: &dyn Provider,
    ) -> anyhow::Result<()> {
        let directory = session.directory.clone();
        let worktree = std::path::Path::new(&directory);
        let last_user = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::User))
            .map(|m| m.id.clone())
            .unwrap_or_default();
        let messages = Self::to_message_with_parts(&session.messages, provider_id, model_id);
        summarize_into_session(
            &SummarizeInput {
                session_id: session_id.to_string(),
                message_id: last_user,
            },
            session,
            &messages,
            worktree,
            Some(provider),
            Some(model_id),
            None,
        )
        .await?;

        Ok(())
    }

    /// Summarize the history that precedes the newest user prompt and insert a
    /// compaction marker immediately *before* that prompt.
    ///
    /// This is only reachable through the manual `/compact` entry point
    /// ([`compact_session_history`]); ORT never compacts automatically
    /// (BUG-128).
    ///
    /// The marker must sit before the newest user message, not at the end:
    /// `filter_compacted_messages` keeps everything from the last compaction
    /// part onward, so inserting at the end would drop the pending prompt (and
    /// the follow-up `last_user_idx` lookup would fail). Inserting before the
    /// prompt drops the overflowing history while preserving the request the
    /// user is waiting on.
    fn compact_history(session: &mut Session) -> Option<String> {
        let insert_at = session
            .messages
            .iter()
            .rposition(|m| matches!(m.role, MessageRole::User))?;
        let has_tail = session.messages.len() > insert_at + 1;
        if insert_at == 0 && !has_tail {
            // Nothing older than the newest user prompt and no current-turn
            // tail to trim (for example a single oversized paste). The caller
            // must surface a terminal error instead of looping.
            return None;
        }

        let summary = Self::build_local_compaction_summary(&session.messages, insert_at);

        // Never carry an unbounded current-turn tool-result tail across a
        // compaction retry. Truncate result content in place so every tool call
        // keeps its paired result and the pending user prompt is untouched
        // (BUG-114).
        Self::trim_current_turn_tail(&mut session.messages, insert_at + 1);

        // Persist the compaction summary as a Compaction part on a new assistant
        // message placed just before the pending user prompt, mirroring the TS
        // behavior where compaction creates an assistant message with
        // summary=true and a compaction part.
        let mut compaction_msg = SessionMessage::assistant(session.id.clone());
        compaction_msg.parts.push(crate::MessagePart {
            id: format!("prt_{}", uuid::Uuid::new_v4()),
            part_type: PartType::Compaction {
                summary: summary.clone(),
            },
            created_at: chrono::Utc::now(),
            message_id: None,
        });
        session.messages.insert(insert_at, compaction_msg);
        Self::normalize_message_timestamps(&mut session.messages);

        // Set the compacting timestamp on the session.
        session.time.compacting = Some(chrono::Utc::now().timestamp_millis());
        session.touch();

        Some(summary)
    }

    /// Build the local, user-visible compaction payload.
    ///
    /// This is injected into the model verbatim as the replacement for the
    /// dropped history, so it must describe the conversation without synthetic
    /// context (ScopeMux retrieval reminders, attached-file bodies, instruction
    /// reminders) and without the old 500-character cliff.
    fn build_local_compaction_summary(messages: &[SessionMessage], insert_at: usize) -> String {
        const MAX_SUMMARY_CHARS: usize = 8_000;
        const MAX_MESSAGE_CHARS: usize = 1_000;
        const MAX_RECENT_MESSAGES: usize = 16;
        const MAX_FILES: usize = 24;
        const MAX_TOOLS: usize = 24;

        let compacted = insert_at;
        let pending_prompt = messages
            .get(insert_at)
            .is_some_and(|message| matches!(message.role, MessageRole::User));
        let tail = &messages[insert_at.saturating_add(1)..];
        let tool_results = tail
            .iter()
            .flat_map(|message| message.parts.iter())
            .filter(|part| matches!(part.part_type, PartType::ToolResult { .. }))
            .count();

        let mut retained = Vec::new();
        if pending_prompt {
            retained.push("pending user prompt".to_string());
        }
        if !tail.is_empty() {
            retained.push(format!("{} current-turn messages", tail.len()));
        }
        if tool_results > 0 {
            retained.push(format!("{} tool results", tool_results));
        }

        let mut compacted_header = format!("Compacted {} messages.", compacted);
        if !retained.is_empty() {
            compacted_header.push_str(&format!(" Retained: {}.", retained.join(", ")));
        }
        let mut sections = vec![compacted_header];

        let mut goal: Option<String> = None;
        let mut recent: Vec<String> = Vec::new();
        let mut files: Vec<String> = Vec::new();
        let mut seen_files: HashSet<String> = HashSet::new();
        let mut tools: Vec<String> = Vec::new();
        let mut seen_tools: HashSet<String> = HashSet::new();

        for message in &messages[..insert_at] {
            for part in &message.parts {
                match &part.part_type {
                    PartType::Text {
                        text,
                        synthetic,
                        ignored,
                    } => {
                        // Synthetic and ignored text is real model context, but
                        // it is not user-authored conversation. It must not
                        // consume the visible summary budget (BUG-135).
                        if synthetic == &Some(true) || ignored == &Some(true) {
                            continue;
                        }
                        let text = text.trim();
                        if text.is_empty() {
                            continue;
                        }
                        let role = match message.role {
                            MessageRole::User => "User",
                            MessageRole::Assistant => "Assistant",
                            _ => continue,
                        };
                        if goal.is_none() && matches!(message.role, MessageRole::User) {
                            goal = Some(Self::truncate_summary_text(text, MAX_MESSAGE_CHARS));
                        }
                        if recent.len() == MAX_RECENT_MESSAGES {
                            recent.remove(0);
                        }
                        recent.push(format!(
                            "{}: {}",
                            role,
                            Self::truncate_summary_text(text, MAX_MESSAGE_CHARS)
                        ));
                    }
                    PartType::File { filename, .. } => {
                        let filename = filename.trim();
                        if !filename.is_empty()
                            && files.len() < MAX_FILES
                            && seen_files.insert(filename.to_string())
                        {
                            files.push(filename.to_string());
                        }
                    }
                    PartType::ToolCall { name, .. } => {
                        let is_new = tools.len() < MAX_TOOLS
                            && !name.trim().is_empty()
                            && seen_tools.insert(name.clone());
                        if is_new {
                            tools.push(name.clone());
                        }
                    }
                    _ => {}
                }
            }
        }

        if let Some(goal) = goal {
            sections.push(format!("## Goal\n{}", goal));
        }
        if !recent.is_empty() {
            sections.push(format!("## Recent conversation\n{}", recent.join("\n")));
        }
        if !tools.is_empty() {
            sections.push(format!("## Tools used\n{}", tools.join(", ")));
        }
        if !files.is_empty() {
            sections.push(format!("## Files referenced\n{}", files.join("\n")));
        }

        let summary = sections.join("\n\n");
        Self::truncate_summary_text(&summary, MAX_SUMMARY_CHARS)
    }

    fn truncate_summary_text(text: &str, max_chars: usize) -> String {
        let text = text.trim();
        if text.chars().count() <= max_chars {
            return text.to_string();
        }
        let mut truncated: String = text.chars().take(max_chars).collect();
        truncated.push_str("...");
        truncated
    }

    /// Bound the tool-result content produced after the pending user prompt so
    /// a single long agentic turn cannot retain a multi-megabyte tail across
    /// compaction. Results keep their `tool_call_id`, preserving provider-valid
    /// call/result pairing; only their text is truncated.
    fn trim_current_turn_tail(messages: &mut [SessionMessage], tail_start: usize) -> usize {
        const MAX_TAIL_CHARS: usize = 32 * 1024;
        const MAX_SINGLE_RESULT_CHARS: usize = 4 * 1024;

        let locations: Vec<(usize, usize)> = messages
            .iter()
            .enumerate()
            .skip(tail_start)
            .flat_map(|(message_index, message)| {
                message
                    .parts
                    .iter()
                    .enumerate()
                    .filter(|(_, part)| matches!(part.part_type, PartType::ToolResult { .. }))
                    .map(move |(part_index, _)| (message_index, part_index))
            })
            .collect();

        let mut remaining = MAX_TAIL_CHARS;
        let mut truncated = 0usize;
        for (message_index, part_index) in locations.into_iter().rev() {
            let Some(part) = messages[message_index].parts.get_mut(part_index) else {
                continue;
            };
            let PartType::ToolResult { content, .. } = &mut part.part_type else {
                continue;
            };
            let char_count = content.chars().count();
            let keep = remaining.min(MAX_SINGLE_RESULT_CHARS);
            if char_count > keep {
                let kept: String = content.chars().take(keep).collect();
                let omitted = char_count.saturating_sub(keep);
                *content = format!(
                    "{}\n...[tool result truncated by compaction: {keep} of {char_count} chars kept, {omitted} omitted]",
                    kept
                );
                truncated += 1;
            }
            remaining = remaining.saturating_sub(char_count.min(keep));
        }
        truncated
    }

    /// Ensure `created_at` ordering matches the in-memory message order at
    /// millisecond precision, so persistence/reload cannot reorder a compaction
    /// marker relative to the messages around it (BUG-127).
    pub fn normalize_message_timestamps(messages: &mut [SessionMessage]) {
        for index in 1..messages.len() {
            let previous_ms = messages[index - 1].created_at.timestamp_millis();
            let current_ms = messages[index].created_at.timestamp_millis();
            if current_ms <= previous_ms {
                if let Some(adjusted) =
                    chrono::DateTime::from_timestamp_millis(previous_ms.saturating_add(1))
                {
                    messages[index].created_at = adjusted;
                }
            }
        }
    }
}

/// Compact a persisted session's history for the manual `/compact` command.
/// This is the only way compaction may be triggered (BUG-128).
///
/// Returns the generated summary when compaction ran, or `None` when there is
/// nothing older than the newest user prompt to compact (for example a single
/// oversized paste, or an empty session).
pub fn compact_session_history(session: &mut Session) -> Option<String> {
    SessionPrompt::compact_history(session)
}

impl Default for SessionPrompt {
    fn default() -> Self {
        Self::new(Arc::new(RwLock::new(SessionStateManager::new())))
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum PromptError {
    #[error("Session is busy: {0}")]
    Busy(String),
    #[error("No user message found")]
    NoUserMessage,
    #[error("Provider error: {0}")]
    Provider(String),
    #[error("Cancelled")]
    Cancelled,
    #[error("{0}")]
    InvalidAgentMention(String),
}

/// Regex that matches `@reference` patterns. We use a capturing group for the
/// preceding character instead of a lookbehind (unsupported by the `regex` crate).
/// Group 1 = preceding char (or empty at start of string), Group 2 = the reference name.
const FILE_REFERENCE_REGEX: &str = r"(?:^|([^\w`]))@(\.?[^\s`,.]*(?:\.[^\s`,.]+)*)";

/// Resolve `@`-references in a prompt template into [`PartInput`]s.
///
/// Mirrors the reference `resolvePromptParts` file-first fallback: a token that
/// resolves to a real path becomes a [`PartInput::File`]; otherwise, if it names
/// a registered `@agent`, it becomes a [`PartInput::Agent`] that routes the turn
/// to that subagent. `subagent_agents` holds the names that are valid task
/// subagents; `non_subagent_agents` holds the other registered names, whose
/// mention is rejected with a clear error instead of silently falling through.
pub async fn resolve_prompt_parts(
    template: &str,
    worktree: &std::path::Path,
    subagent_agents: &[String],
    non_subagent_agents: &[String],
) -> Result<Vec<PartInput>, PromptError> {
    let mut parts = vec![PartInput::Text {
        text: template.to_string(),
    }];

    let re = regex::Regex::new(FILE_REFERENCE_REGEX).unwrap();
    let mut seen = std::collections::HashSet::new();

    for cap in re.captures_iter(template) {
        // Group 1 is the preceding char — if it matched a word char or backtick
        // the overall pattern wouldn't match (they're excluded by [^\w`]).
        // Group 2 is the actual reference name.
        if let Some(name) = cap.get(2) {
            let name = name.as_str();
            if name.is_empty() || seen.contains(name) {
                continue;
            }
            seen.insert(name.to_string());

            let filepath = if name.starts_with("~/") {
                if let Some(home) = dirs::home_dir() {
                    home.join(&name[2..])
                } else {
                    continue;
                }
            } else {
                worktree.join(name)
            };

            if let Ok(metadata) = tokio::fs::metadata(&filepath).await {
                let url = format!("file://{}", filepath.display());

                if metadata.is_dir() {
                    parts.push(PartInput::File {
                        url,
                        filename: Some(name.to_string()),
                        mime: Some("application/x-directory".to_string()),
                    });
                } else {
                    parts.push(PartInput::File {
                        url,
                        filename: Some(name.to_string()),
                        mime: Some("text/plain".to_string()),
                    });
                }
            } else if subagent_agents.iter().any(|a| a == name) {
                // Not a file — route to a subagent-capable agent.
                parts.push(PartInput::Agent {
                    name: name.to_string(),
                });
            } else if non_subagent_agents.iter().any(|a| a == name) {
                // A registered agent that cannot be a subagent (e.g. a primary
                // or hidden agent). Fail clearly instead of silently ignoring.
                return Err(PromptError::InvalidAgentMention(format!(
                    "Agent '@{}' is not a subagent-capable agent and cannot be mentioned as a subagent",
                    name
                )));
            }
        }
    }

    Ok(parts)
}

pub fn extract_file_references(template: &str) -> Vec<String> {
    let re = regex::Regex::new(FILE_REFERENCE_REGEX).unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();

    for cap in re.captures_iter(template) {
        if let Some(name) = cap.get(2) {
            let name = name.as_str().to_string();
            if !name.is_empty() && !seen.contains(&name) {
                seen.insert(name.clone());
                result.push(name);
            }
        }
    }

    result
}

pub fn tool_definitions_from_schemas(schemas: Vec<ToolSchema>) -> Vec<ToolDefinition> {
    schemas
        .into_iter()
        .map(|s| ToolDefinition {
            name: s.name,
            description: Some(s.description),
            parameters: s.parameters,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

pub struct SubtaskExecutor {
    pub agent_name: String,
    pub prompt: String,
    pub description: Option<String>,
    pub model: Option<ModelRef>,
    pub agent_params: AgentParams,
    session_id: String,
}

impl SubtaskExecutor {
    pub fn new(agent_name: &str, prompt: &str) -> Self {
        Self {
            agent_name: agent_name.to_string(),
            prompt: prompt.to_string(),
            description: None,
            model: None,
            agent_params: AgentParams::default(),
            session_id: uuid::Uuid::new_v4().to_string(),
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    pub fn with_description(mut self, description: &str) -> Self {
        self.description = Some(description.to_string());
        self
    }

    pub fn with_model(mut self, model: ModelRef) -> Self {
        self.model = Some(model);
        self
    }

    pub async fn execute(
        &self,
        provider: Arc<dyn Provider>,
        tool_registry: &opencode_tool::ToolRegistry,
        ctx: &opencode_tool::ToolContext,
    ) -> anyhow::Result<String> {
        let model = self.model.as_ref().cloned().unwrap_or(ModelRef {
            provider_id: "default".to_string(),
            model_id: "default".to_string(),
        });
        let model_ref = format!("{}:{}", model.provider_id, model.model_id);
        let title = self
            .description
            .clone()
            .unwrap_or_else(|| "Subtask".to_string());

        let subsession_id = ctx
            .do_create_subsession(
                self.agent_name.clone(),
                Some(title.clone()),
                Some(model_ref),
                vec!["todowrite".to_string(), "todoread".to_string()],
            )
            .await
            .unwrap_or_else(|_| format!("task_{}_{}", self.agent_name, uuid::Uuid::new_v4()));

        if let Ok(outcome) = ctx
            .do_prompt_subsession(subsession_id.clone(), self.prompt.clone())
            .await
        {
            return Ok(format!(
                "task_id: {} (for resuming to continue this task if needed)\n\n<task_result>\n{}\n</task_result>",
                subsession_id,
                outcome.text()
            ));
        }

        let output = self.execute_inline(provider, tool_registry, &[]).await?;
        Ok(format!(
            "task_id: {} (for resuming to continue this task if needed)\n\n<task_result>\n{}\n</task_result>",
            subsession_id, output
        ))
    }

    pub async fn execute_inline(
        &self,
        provider: Arc<dyn Provider>,
        tool_registry: &opencode_tool::ToolRegistry,
        disabled_tools: &[String],
    ) -> anyhow::Result<String> {
        let model = self.model.as_ref().cloned().unwrap_or(ModelRef {
            provider_id: "default".to_string(),
            model_id: "default".to_string(),
        });
        let disabled: HashSet<&str> = disabled_tools.iter().map(|s| s.as_str()).collect();
        let tools = tool_registry.list_schemas().await;
        let tool_defs: Vec<ToolDefinition> = tools
            .into_iter()
            .filter(|s| !disabled.contains(s.name.as_str()))
            .map(|s| ToolDefinition {
                name: s.name,
                description: Some(s.description),
                parameters: s.parameters,
            })
            .collect();

        let mut provider_options = std::collections::HashMap::new();
        opencode_provider::inject_session_headers(
            &mut provider_options,
            &model.provider_id,
            &self.session_id,
        );

        let messages = vec![Message::user(&self.prompt)];

        let request = ChatRequest {
            model: model.model_id,
            messages,
            max_tokens: Some(self.agent_params.max_tokens.unwrap_or(8192)),
            temperature: self.agent_params.temperature,
            system: None,
            tools: Some(tool_defs),
            stream: Some(false),
            top_p: self.agent_params.top_p,
            variant: None,
            provider_options: if provider_options.is_empty() {
                None
            } else {
                Some(provider_options)
            },
        };

        let response = provider.chat(request).await?;

        let output = response
            .choices
            .first()
            .and_then(|c| match &c.message.content {
                Content::Text(text) => Some(text.clone()),
                Content::Parts(parts) => parts.first().and_then(|p| p.text.clone()),
            })
            .unwrap_or_default();

        Ok(output)
    }
}

fn hook_payload_object(
    payload: &serde_json::Value,
) -> Option<&serde_json::Map<String, serde_json::Value>> {
    payload
        .get("output")
        .and_then(|value| value.as_object())
        .or_else(|| payload.as_object())
        .or_else(|| payload.get("data").and_then(|value| value.as_object()))
}

fn apply_chat_messages_hook_outputs(
    messages: &mut Vec<SessionMessage>,
    hook_outputs: Vec<opencode_plugin::HookOutput>,
) {
    for output in hook_outputs {
        let Some(payload) = output.payload.as_ref() else {
            continue;
        };
        let Some(object) = hook_payload_object(payload) else {
            continue;
        };
        let Some(next_messages) = object.get("messages").and_then(|value| value.as_array()) else {
            continue;
        };
        let parsed = serde_json::from_value::<Vec<SessionMessage>>(serde_json::Value::Array(
            next_messages.clone(),
        ));
        if let Ok(next) = parsed {
            *messages = next;
        }
    }
}

fn apply_chat_message_hook_outputs(
    message: &mut SessionMessage,
    hook_outputs: Vec<opencode_plugin::HookOutput>,
) {
    for output in hook_outputs {
        let Some(payload) = output.payload.as_ref() else {
            continue;
        };
        let Some(object) = hook_payload_object(payload) else {
            continue;
        };
        if let Some(next_message) = object.get("message") {
            if let Ok(parsed) = serde_json::from_value::<SessionMessage>(next_message.clone()) {
                *message = parsed;
            }
        }
        if let Some(next_parts) = object.get("parts").and_then(|value| value.as_array()) {
            let parsed = serde_json::from_value::<Vec<crate::MessagePart>>(
                serde_json::Value::Array(next_parts.clone()),
            );
            if let Ok(parts) = parsed {
                message.parts = parts;
            }
        }
    }
}

// Additional prompt functions for advanced features

const STRUCTURED_OUTPUT_DESCRIPTION: &str = r#"Use this tool to return your final response in the requested structured format.

IMPORTANT:
- You MUST call this tool exactly once at the end of your response
- The input must be valid JSON matching the required schema
- Complete all necessary research and tool calls BEFORE calling this tool
- This tool provides your final answer - no further actions are taken after calling it"#;

const STRUCTURED_OUTPUT_SYSTEM_PROMPT: &str = r#"IMPORTANT: The user has requested structured output. You MUST use the StructuredOutput tool to provide your final response. Do NOT respond with plain text - you MUST call the StructuredOutput tool with your answer formatted according to the schema."#;

pub struct StructuredOutputConfig {
    pub schema: serde_json::Value,
}

pub fn create_structured_output_tool(schema: serde_json::Value) -> ToolDefinition {
    let mut tool_schema = schema;
    if let Some(obj) = tool_schema.as_object_mut() {
        obj.remove("$schema");
    }

    ToolDefinition {
        name: "StructuredOutput".to_string(),
        description: Some(STRUCTURED_OUTPUT_DESCRIPTION.to_string()),
        parameters: tool_schema,
    }
}

pub fn structured_output_system_prompt() -> String {
    STRUCTURED_OUTPUT_SYSTEM_PROMPT.to_string()
}

pub fn extract_structured_output(parts: &[crate::MessagePart]) -> Option<serde_json::Value> {
    for part in parts {
        if let PartType::ToolCall { name, input, .. } = &part.part_type {
            if name == "StructuredOutput" {
                return Some(input.clone());
            }
        }
    }
    None
}

/// Ported `session/prompt/plan-mode.txt`. `${planInfo}` is replaced with the
/// resolved plan path and its create-vs-edit wording when the reminder is
/// injected.
const PLAN_MODE: &str = r#"<system-reminder>
Plan mode is active. The user indicated that they do not want you to execute yet -- you MUST NOT make any edits (with the exception of the plan file mentioned below), run any non-readonly tools (including changing configs or making commits), or otherwise make any changes to the system. This supersedes any other instructions you have received.

## Plan File Info:
${planInfo}
You should build your plan incrementally by writing to or editing this file. NOTE that this is the only file you are allowed to edit - other than this you are only allowed to take READ-ONLY actions.

## Plan Workflow

### Phase 1: Initial Understanding
Goal: Gain a comprehensive understanding of the user's request by reading through code and asking them questions. Critical: In this phase you should only use the explore subagent type.

1. Focus on understanding the user's request and the code associated with their request

2. **Launch up to 3 explore agents IN PARALLEL** (single message, multiple tool calls) to efficiently explore the codebase.
 - Use 1 agent when the task is isolated to known files, the user provided specific file paths, or you're making a small targeted change.
 - Use multiple agents when: the scope is uncertain, multiple areas of the codebase are involved, or you need to understand existing patterns before planning.
 - Quality over quantity - 3 agents maximum, but you should try to use the minimum number of agents necessary (usually just 1)
 - If using multiple agents: Provide each agent with a specific search focus or area to explore. Example: One agent searches for existing implementations, another explores related components, a third investigates testing patterns

3. After exploring the code, use the question tool to clarify ambiguities in the user request up front.

### Phase 2: Design
Goal: Design an implementation approach.

Launch general agent(s) to design the implementation based on the user's intent and your exploration results from Phase 1.

You can launch up to 1 agent(s) in parallel.

**Guidelines:**
- **Default**: Launch at least 1 Plan agent for most tasks - it helps validate your understanding and consider alternatives
- **Skip agents**: Only for truly trivial tasks (typo fixes, single-line changes, simple renames)

Examples of when to use multiple agents:
- The task touches multiple parts of the codebase
- It's a large refactor or architectural change
- There are many edge cases to consider
- You'd benefit from exploring different approaches

Example perspectives by task type:
- New feature: simplicity vs performance vs maintainability
- Bug fix: root cause vs workaround vs prevention
- Refactoring: minimal change vs clean architecture

In the agent prompt:
- Provide comprehensive background context from Phase 1 exploration including filenames and code path traces
- Describe requirements and constraints
- Request a detailed implementation plan

### Phase 3: Review
Goal: Review the plan(s) from Phase 2 and ensure alignment with the user's intentions.
1. Read the critical files identified by agents to deepen your understanding
2. Ensure that the plans align with the user's original request
3. Use question tool to clarify any remaining questions with the user

### Phase 4: Final Plan
Goal: Write your final plan to the plan file (the only file you can edit).
- Include only your recommended approach, not all alternatives
- Ensure that the plan file is concise enough to scan quickly, but detailed enough to execute effectively
- Include the paths of critical files to be modified
- Include a verification section describing how to test the changes end-to-end (run the code, use MCP tools, run tests)

### Phase 5: Call plan_exit tool
At the very end of your turn, once you have asked the user questions and are happy with your final plan file - you should always call plan_exit to indicate to the user that you are done planning.
This is critical - your turn should only end with either asking the user a question or calling plan_exit. Do not stop unless it's for these 2 reasons.

**Important:** Use question tool to clarify requirements/approach, use plan_exit to request plan approval. Do NOT use question tool to ask "Is this plan okay?" - that's what plan_exit does.

NOTE: At any point in time through this workflow you should feel free to ask the user questions or clarifications. Don't make large assumptions about user intent. The goal is to present a well researched plan to the user, and tie any loose ends before implementation begins.
</system-reminder>"#;

/// Ported `session/prompt/build-switch.txt`.
const BUILD_SWITCH: &str = r#"<system-reminder>
Your operational mode has changed from plan to build.
You are no longer in read-only mode.
You are permitted to make file changes, run shell commands, and utilize your arsenal of tools as needed.
</system-reminder>"#;

/// Plan-file context for the injected plan-mode reminder.
#[derive(Debug, Clone)]
pub struct PlanReminder {
    pub path: std::path::PathBuf,
    pub exists: bool,
}

fn push_synthetic_reminder(message: &mut SessionMessage, text: String) {
    message.parts.push(crate::MessagePart {
        id: format!("prt_{}", uuid::Uuid::new_v4()),
        part_type: PartType::Text {
            text,
            synthetic: Some(true),
            ignored: None,
        },
        created_at: chrono::Utc::now(),
        message_id: None,
    });
}

/// Resolve the session's plan file path and whether it already exists, using the
/// shared `opencode_core::plan_file_path` helper so the reminder, the plan tools,
/// and the permission allow-list all reference one path.
pub fn session_plan_reminder(session: &Session) -> PlanReminder {
    let worktree = Path::new(&session.directory);
    let data_dir = opencode_core::opencode_data_dir().unwrap_or_else(|| worktree.join(".opencode"));
    let path =
        opencode_core::plan_file_path(worktree, &data_dir, &session.slug, session.time.created);
    let exists = path.exists();
    PlanReminder { path, exists }
}

/// Whether the most recent assistant message ran under the `plan` agent.
///
/// Mirrors the reference `assistantMessage?.info.agent === "plan"` transition
/// check used to decide plan-mode entry and the build switch.
pub fn last_assistant_was_plan(messages: &[SessionMessage]) -> bool {
    messages
        .iter()
        .rev()
        .find(|m| matches!(m.role, MessageRole::Assistant))
        .and_then(|m| m.metadata.get("agent"))
        .and_then(|agent| agent.as_str())
        == Some("plan")
}

/// Inject plan-mode reminders onto the last user message.
///
/// Mirrors the reference `SessionReminders.apply` experimental plan-mode branch:
/// entering plan mode injects the ported `plan-mode.txt` with the resolved plan
/// path and create-vs-edit wording (creating the plans directory first when the
/// file is absent); leaving plan mode injects `build-switch.txt`, plus the
/// "a plan file exists" line when a plan file is present.
pub fn insert_reminders(
    messages: &[SessionMessage],
    agent_name: &str,
    last_assistant_was_plan: bool,
    plan: &PlanReminder,
) -> Vec<SessionMessage> {
    let Some(idx) = messages
        .iter()
        .rposition(|m| matches!(m.role, MessageRole::User))
    else {
        return messages.to_vec();
    };

    let mut messages = messages.to_vec();

    if agent_name != "plan" && last_assistant_was_plan {
        let text = if plan.exists {
            format!(
                "{}\n\nA plan file exists at {}. You should execute on the plan defined within it",
                BUILD_SWITCH,
                plan.path.display()
            )
        } else {
            BUILD_SWITCH.to_string()
        };
        push_synthetic_reminder(&mut messages[idx], text);
        return messages;
    }

    if agent_name != "plan" || last_assistant_was_plan {
        return messages;
    }

    if !plan.exists {
        if let Some(parent) = plan.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let plan_info = if plan.exists {
        format!(
            "A plan file already exists at {}. You can read it and make incremental edits using the edit tool.",
            plan.path.display()
        )
    } else {
        format!(
            "No plan file exists yet. You should create your plan at {} using the write tool.",
            plan.path.display()
        )
    };
    push_synthetic_reminder(
        &mut messages[idx],
        PLAN_MODE.replace("${planInfo}", &plan_info),
    );

    messages
}

pub struct ResolvedTool {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

pub fn merge_tool_definitions(
    base: Vec<ToolDefinition>,
    extra: Vec<ToolDefinition>,
) -> Vec<ToolDefinition> {
    let mut merged: HashMap<String, ToolDefinition> = HashMap::new();
    for tool in base.into_iter().chain(extra) {
        merged.insert(tool.name.clone(), tool);
    }

    let mut tools: Vec<ToolDefinition> = merged.into_values().collect();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    tools
}

pub async fn resolve_tools_with_mcp(
    tool_registry: &opencode_tool::ToolRegistry,
    mcp_tools: Vec<ToolDefinition>,
) -> Vec<ToolDefinition> {
    let base = tool_registry
        .list_schemas()
        .await
        .into_iter()
        .map(|s| ToolDefinition {
            name: s.name,
            description: Some(s.description),
            parameters: s.parameters,
        })
        .collect();

    merge_tool_definitions(base, mcp_tools)
}

pub async fn resolve_tools_with_mcp_registry(
    tool_registry: &opencode_tool::ToolRegistry,
    mcp_registry: Option<&opencode_mcp::McpToolRegistry>,
) -> Vec<ToolDefinition> {
    let dynamic_mcp_tools = if let Some(registry) = mcp_registry {
        registry
            .list()
            .await
            .into_iter()
            .map(|tool| ToolDefinition {
                name: tool.full_name,
                description: tool.description,
                parameters: tool.input_schema,
            })
            .collect()
    } else {
        Vec::new()
    };

    resolve_tools_with_mcp(tool_registry, dynamic_mcp_tools).await
}

pub async fn resolve_tools(tool_registry: &opencode_tool::ToolRegistry) -> Vec<ToolDefinition> {
    resolve_tools_with_mcp_registry(tool_registry, None).await
}

/// Best readable title already persisted on the first user message.
///
/// `summarize_message_for_session` writes this during first-step postprocessing
/// (LLM output, or a cleaned local fallback), so it is the natural durable
/// backstop for the session title when dedicated generation fails.
pub fn summary_title_hint(messages: &[SessionMessage]) -> Option<String> {
    messages
        .iter()
        .filter(|message| matches!(message.role, MessageRole::User))
        .filter_map(|message| {
            message
                .metadata
                .get("summary_title")
                .and_then(|value| value.as_str())
        })
        .map(str::trim)
        .find(|title| !title.is_empty())
        .map(str::to_string)
}

fn first_user_summary_title(session: &Session) -> Option<String> {
    summary_title_hint(&session.messages)
}

/// Returns the user text a session should be titled from, or `None` when the
/// session is not eligible.
///
/// Eligibility is gated only on session shape: a root session whose title is
/// still the default/auto placeholder (`should_generate_title`). The title is
/// always derived from the *first* non-empty user message.
///
/// Do not re-add a "exactly one user message" guard. Vanilla only titles on the
/// first step, but this product must retry a failed title on a later prompt:
/// when the first title attempt fails (denied model, 403, rate limit, empty
/// reasoning-only output), the placeholder remains and the user will send more
/// messages. Gating on a single user message strands the placeholder forever
/// once a second message exists (the recurring auto-rename defect). A manual
/// rename clears `should_generate_title`, so retries never clobber a user title.
pub fn session_title_source(session: &Session) -> Option<String> {
    if session.parent_id.is_some() || !session.should_generate_title() {
        return None;
    }

    session
        .messages
        .iter()
        .filter(|message| matches!(message.role, MessageRole::User))
        .map(|message| message.get_text())
        .find(|text| !text.trim().is_empty())
}

/// First-line fallback derived from user input.
///
/// This is kept for compatibility and echo detection only. Generated titles
/// must never be sourced from this value; a failed generation leaves the
/// session's default title in place so a later prompt can retry.
pub fn generate_session_title(first_user_message: &str) -> String {
    let first_line = first_user_message.lines().next().unwrap_or("").trim();

    if first_line.is_empty() {
        "New Session".to_string()
    } else {
        truncate_session_title(first_line)
    }
}

fn truncate_session_title(title: &str) -> String {
    if title.chars().count() > 100 {
        let truncated: String = title.chars().take(97).collect();
        format!("{truncated}...")
    } else {
        title.to_string()
    }
}

fn clean_session_title(text: &str) -> Option<String> {
    let think = regex::Regex::new(r"(?is)<think>.*?</think>\s*").ok()?;
    let without_thinking = think.replace_all(text, "");
    let title = without_thinking
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    Some(truncate_session_title(title))
}

/// Upper bound on the title-generation output budget.
///
/// This must be large enough for a reasoning model to finish its hidden
/// reasoning and still emit the short visible title, but not so large that a
/// provider gateway treats the request as an over-quota burst. Some gateways
/// (for example OpenCode Go) reject very large `max_tokens` values with a 429
/// while the same request at a few thousand tokens succeeds.
const SESSION_TITLE_MAX_OUTPUT_TOKENS: u64 = 4096;

/// Bound on establishing the title request (includes the provider retry loop).
const SESSION_TITLE_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Bound on consuming the title stream. A reasoning model may emit hidden
/// reasoning before the short visible title, so this is intentionally larger
/// than a normal per-chunk idle timeout but still finite.
const SESSION_TITLE_STREAM_TIMEOUT: Duration = Duration::from_secs(60);

/// Generate a session title with the vanilla title-agent prompt and model
/// priority (agent/utility model when the caller supplied one, otherwise the
/// session model). Returns `None` on failure or when the model only echoes the
/// user's own text, so callers keep the placeholder and may retry later.
pub async fn generate_session_title_llm(
    first_user_message: &str,
    provider: Arc<dyn Provider>,
    model_id: &str,
    session_id: &str,
) -> Option<String> {
    let mut provider_options = std::collections::HashMap::new();
    opencode_provider::inject_session_headers(&mut provider_options, provider.id(), session_id);

    // Vanilla does not cap title generation at a tiny fixed budget: reasoning
    // models spend output tokens on hidden reasoning before emitting the visible
    // title, so a 100-token cap can end the turn with empty content and leave the
    // session on its placeholder. Use the model's advertised limit, bounded so a
    // provider gateway with per-request output meters does not reject the call.
    let title_max_tokens = provider
        .get_model(model_id)
        .map(|model| model.max_output_tokens)
        .filter(|limit| *limit > 0)
        .unwrap_or(SESSION_TITLE_MAX_OUTPUT_TOKENS)
        .min(SESSION_TITLE_MAX_OUTPUT_TOKENS);

    let request = ChatRequest {
        model: model_id.to_string(),
        messages: vec![
            Message {
                role: Role::User,
                content: Content::Text("Generate a title for this conversation:\n".to_string()),
                cache_control: None,
                provider_options: None,
            },
            Message {
                role: Role::User,
                content: Content::Text(first_user_message.to_string()),
                cache_control: None,
                provider_options: None,
            },
        ],
        tools: None,
        system: Some(opencode_core::SESSION_TITLE_PROMPT.to_string()),
        max_tokens: Some(title_max_tokens),
        temperature: Some(0.5),
        top_p: None,
        stream: Some(true),
        provider_options: if provider_options.is_empty() {
            None
        } else {
            Some(provider_options)
        },
        variant: None,
    };

    let retry_config = opencode_provider::RetryConfig {
        max_attempts: 3,
        initial_delay: 250,
        backoff_factor: 2,
        ..Default::default()
    };
    // Title generation must never be able to wedge a turn. It runs at the very
    // start of the prompt loop (`ensure_title`), so a provider that accepts the
    // connection and then stalls would otherwise park the whole session busy
    // with no assistant message. Bound both the request and the stream and fall
    // back to the placeholder (retryable on the next prompt).
    let stream_result = match tokio::time::timeout(
        SESSION_TITLE_REQUEST_TIMEOUT,
        opencode_provider::with_retry(&retry_config, || {
            let provider = provider.clone();
            let request = request.clone();
            async move { provider.chat_stream(request).await }
        }),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => {
            tracing::warn!(
                session_id = %session_id,
                provider_id = %provider.id(),
                model_id = %model_id,
                "Title request timed out; keeping default title and retrying on a later prompt"
            );
            return None;
        }
    };

    let mut stream = match stream_result {
        Ok(stream) => stream,
        Err(error) => {
            tracing::warn!(
                error = %error,
                session_id = %session_id,
                provider_id = %provider.id(),
                model_id = %model_id,
                "Failed to generate title via LLM; keeping default title"
            );
            return None;
        }
    };

    // Stream like vanilla (`llm.stream`) instead of issuing a non-streaming
    // completion: some gateways (for example OpenCode Go) rate-limit
    // non-streaming requests far more aggressively, and a reasoning model only
    // emits the visible title after its reasoning deltas finish.
    let mut text = String::new();
    let collected = tokio::time::timeout(SESSION_TITLE_STREAM_TIMEOUT, async {
        while let Some(event) = stream.next().await {
            match event {
                Ok(StreamEvent::TextDelta(delta)) => text.push_str(&delta),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        session_id = %session_id,
                        provider_id = %provider.id(),
                        model_id = %model_id,
                        "Failed to generate title via LLM; keeping default title"
                    );
                    return None;
                }
            }
        }
        Some(())
    })
    .await;
    match collected {
        Ok(Some(())) => {}
        Ok(None) => return None,
        Err(_) => {
            tracing::warn!(
                session_id = %session_id,
                provider_id = %provider.id(),
                model_id = %model_id,
                "Title stream timed out; keeping default title and retrying on a later prompt"
            );
            return None;
        }
    }

    let cleaned = clean_session_title(&text)?;

    // Never persist the user's own text as the generated title.
    let verbatim = generate_session_title(first_user_message);
    if cleaned.trim().eq_ignore_ascii_case(verbatim.trim()) {
        return None;
    }

    Some(cleaned)
}

/// Input for the `shell()` function.
#[derive(Debug, Clone)]
pub struct ShellInput {
    pub session_id: String,
    pub command_str: String,
    pub agent: Option<String>,
    pub model: Option<ModelRef>,
    pub abort: Option<CancellationToken>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ShellInvocation {
    program: String,
    args: Vec<String>,
}

fn resolve_shell_invocation(shell_env: Option<&str>, command: &str) -> ShellInvocation {
    let shell = shell_env
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("/bin/bash")
        .to_string();
    let shell_name = Path::new(&shell)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_lowercase();
    let escaped = serde_json::to_string(command).unwrap_or_else(|_| "\"\"".to_string());

    let args = match shell_name.as_str() {
        "nu" | "fish" => vec!["-c".to_string(), command.to_string()],
        "zsh" => vec![
            "-c".to_string(),
            "-l".to_string(),
            format!(
                r#"
[[ -f ~/.zshenv ]] && source ~/.zshenv >/dev/null 2>&1 || true
[[ -f "${{ZDOTDIR:-$HOME}}/.zshrc" ]] && source "${{ZDOTDIR:-$HOME}}/.zshrc" >/dev/null 2>&1 || true
eval {}
"#,
                escaped
            ),
        ],
        "bash" => vec![
            "-c".to_string(),
            "-l".to_string(),
            format!(
                r#"
shopt -s expand_aliases
[[ -f ~/.bashrc ]] && source ~/.bashrc >/dev/null 2>&1 || true
eval {}
"#,
                escaped
            ),
        ],
        "cmd" => vec!["/c".to_string(), command.to_string()],
        "powershell" | "pwsh" => vec![
            "-NoProfile".to_string(),
            "-Command".to_string(),
            command.to_string(),
        ],
        _ => vec!["-c".to_string(), command.to_string()],
    };

    ShellInvocation {
        program: shell,
        args,
    }
}

/// Execute a shell command in the session context (matching TS `SessionPrompt.shell`).
///
/// Creates a user message + assistant message with a tool call part recording
/// the shell execution and its output. The command is provided by the user
/// through the session UI and is intentionally executed as-is.
pub async fn shell_exec(input: &ShellInput, session: &mut Session) -> anyhow::Result<String> {
    // Create synthetic user message
    let _user_msg = session.add_user_message("The following tool was executed by the user");

    // Create assistant message with tool call
    let assistant_msg = session.add_assistant_message();
    let call_id = format!("call_{}", uuid::Uuid::new_v4());
    assistant_msg.add_tool_call(
        &call_id,
        "bash",
        serde_json::json!({ "command": input.command_str }),
    );

    let invocation =
        resolve_shell_invocation(std::env::var("SHELL").ok().as_deref(), &input.command_str);
    let abort = input.abort.clone().unwrap_or_else(CancellationToken::new);

    let mut command = tokio::process::Command::new(&invocation.program);
    command
        .args(&invocation.args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = command.spawn()?;
    let mut stdout = String::new();
    let mut stderr = String::new();

    let stdout_task = child.stdout.take().map(|mut pipe| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).to_string()
        })
    });
    let stderr_task = child.stderr.take().map(|mut pipe| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).to_string()
        })
    });

    let mut aborted = false;
    tokio::select! {
        _ = child.wait() => {}
        _ = abort.cancelled() => {
            aborted = true;
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }

    if let Some(task) = stdout_task {
        if let Ok(out) = task.await {
            stdout = out;
        }
    }
    if let Some(task) = stderr_task {
        if let Ok(out) = task.await {
            stderr = out;
        }
    }

    let mut result = if stderr.is_empty() {
        stdout
    } else if stdout.is_empty() {
        stderr
    } else {
        format!("{}\n{}", stdout, stderr)
    };
    if aborted {
        result.push_str("\n\n<metadata>\nUser aborted the command\n</metadata>");
    }

    // Record the tool result
    assistant_msg.add_tool_result(&call_id, &result, aborted);

    Ok(result)
}

/// Input for the `command()` function.
#[derive(Debug, Clone)]
pub struct CommandInput {
    pub session_id: String,
    pub command: String,
    pub arguments: String,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub message_id: Option<String>,
    pub variant: Option<String>,
}

/// Resolve a command template with arguments (matching TS `SessionPrompt.command`).
///
/// Replaces `$1`, `$2`, etc. placeholders with positional arguments,
/// and `$ARGUMENTS` with the full argument string.
pub fn resolve_command_template(template: &str, arguments: &str) -> String {
    let args: Vec<&str> = arguments.split_whitespace().collect();

    // Find the highest placeholder index
    let mut max_index = 0u32;
    let placeholder_re = regex::Regex::new(r"\$(\d+)").unwrap();
    for cap in placeholder_re.captures_iter(template) {
        if let Ok(idx) = cap[1].parse::<u32>() {
            if idx > max_index {
                max_index = idx;
            }
        }
    }

    let has_arguments_placeholder = template.contains("$ARGUMENTS");

    // Replace $N placeholders
    let mut result = placeholder_re
        .replace_all(template, |caps: &regex::Captures| {
            let idx: usize = caps[1].parse().unwrap_or(0);
            if idx == 0 || idx > args.len() {
                return String::new();
            }
            let arg_idx = idx - 1;
            // Last placeholder swallows remaining args
            if idx as u32 == max_index {
                args[arg_idx..].join(" ")
            } else {
                args.get(arg_idx).unwrap_or(&"").to_string()
            }
        })
        .to_string();

    // Replace $ARGUMENTS
    result = result.replace("$ARGUMENTS", arguments);

    // If no placeholders and user provided arguments, append them
    if max_index == 0 && !has_arguments_placeholder && !arguments.trim().is_empty() {
        result = format!("{}\n\n{}", result, arguments);
    }

    result.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use futures::stream;
    use opencode_provider::{
        ChatRequest, ChatResponse, ModelInfo, ProviderError, StreamEvent, StreamResult, StreamUsage,
    };
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::Mutex as StdMutex;

    struct StaticModelProvider {
        model: Option<ModelInfo>,
    }

    impl StaticModelProvider {
        fn with_model(model_id: &str, context_window: u64, max_output_tokens: u64) -> Self {
            Self {
                model: Some(ModelInfo {
                    id: model_id.to_string(),
                    name: "Static Model".to_string(),
                    provider: "mock".to_string(),
                    context_window,
                    max_output_tokens,
                    supports_vision: false,
                    supports_tools: false,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                }),
            }
        }
    }

    #[async_trait]
    impl Provider for StaticModelProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            self.model.clone().into_iter().collect()
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            self.model.as_ref().filter(|model| model.id == id)
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, _request: ChatRequest) -> Result<StreamResult, ProviderError> {
            Ok(Box::pin(stream::empty()))
        }
    }

    struct ScriptedStreamProvider {
        model: ModelInfo,
        events: Vec<StreamEvent>,
        chat_text: Option<String>,
    }

    #[async_trait]
    impl Provider for ScriptedStreamProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            match &self.chat_text {
                Some(text) => Ok(ChatResponse {
                    id: "chat_mock".to_string(),
                    model: self.model.id.clone(),
                    choices: vec![opencode_provider::Choice {
                        index: 0,
                        message: Message {
                            role: Role::Assistant,
                            content: Content::Text(text.clone()),
                            cache_control: None,
                            provider_options: None,
                        },
                        finish_reason: Some("stop".to_string()),
                    }],
                    usage: None,
                }),
                None => Err(ProviderError::InvalidRequest(
                    "chat() not used in this test".to_string(),
                )),
            }
        }

        async fn chat_stream(&self, _request: ChatRequest) -> Result<StreamResult, ProviderError> {
            if let Some(text) = &self.chat_text {
                let events = vec![StreamEvent::TextDelta(text.clone())];
                return Ok(Box::pin(stream::iter(
                    events
                        .into_iter()
                        .map(Result::<StreamEvent, ProviderError>::Ok),
                )));
            }
            Ok(Box::pin(stream::iter(
                self.events
                    .clone()
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    struct SteeringSequenceProvider {
        model: ModelInfo,
        calls: std::sync::atomic::AtomicUsize,
        requests: Arc<StdMutex<Vec<Vec<String>>>>,
    }

    #[async_trait]
    impl Provider for SteeringSequenceProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
            let texts: Vec<String> = request
                .messages
                .iter()
                .map(|message| match &message.content {
                    Content::Text(text) => text.clone(),
                    _ => String::new(),
                })
                .collect();
            self.requests.lock().unwrap().push(texts);
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let events = if call == 0 {
                vec![
                    StreamEvent::Start,
                    StreamEvent::FinishStep {
                        finish_reason: Some("tool-calls".to_string()),
                        usage: StreamUsage::default(),
                        provider_metadata: None,
                    },
                    StreamEvent::Done,
                ]
            } else {
                vec![
                    StreamEvent::Start,
                    StreamEvent::TextDelta("done".to_string()),
                    StreamEvent::FinishStep {
                        finish_reason: Some("stop".to_string()),
                        usage: StreamUsage::default(),
                        provider_metadata: None,
                    },
                    StreamEvent::Done,
                ]
            };
            Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
        }
    }

    #[test]
    fn first_step_postprocessing_waits_for_tool_free_step() {
        assert!(!SessionPrompt::should_run_first_step_postprocessing(
            false, true
        ));
        assert!(SessionPrompt::should_run_first_step_postprocessing(
            false, false
        ));
        assert!(!SessionPrompt::should_run_first_step_postprocessing(
            true, false
        ));
    }

    fn title_test_provider_model() -> ModelInfo {
        ModelInfo {
            id: "test-model".to_string(),
            name: "Test Model".to_string(),
            provider: "mock".to_string(),
            context_window: 8192,
            max_output_tokens: 1024,
            supports_vision: false,
            supports_tools: false,
            cost_per_million_input: 0.0,
            cost_per_million_output: 0.0,
        }
    }

    fn title_test_provider() -> Arc<dyn Provider> {
        Arc::new(ScriptedStreamProvider {
            chat_text: Some("Flaky test investigation".to_string()),
            model: title_test_provider_model(),
            events: Vec::new(),
        })
    }

    struct HeaderCapturingProvider {
        captured: Arc<StdMutex<Option<HashMap<String, serde_json::Value>>>>,
        model: ModelInfo,
    }

    #[async_trait]
    impl Provider for HeaderCapturingProvider {
        fn id(&self) -> &str {
            "opencode-go"
        }

        fn name(&self) -> &str {
            "OpenCode Go"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }

        async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            *self.captured.lock().unwrap() = request.provider_options;
            Ok(ChatResponse {
                id: "chat_mock".to_string(),
                model: self.model.id.clone(),
                choices: vec![opencode_provider::Choice {
                    index: 0,
                    message: Message {
                        role: Role::Assistant,
                        content: Content::Text("Go title".to_string()),
                        cache_control: None,
                        provider_options: None,
                    },
                    finish_reason: Some("stop".to_string()),
                }],
                usage: None,
            })
        }

        async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
            *self.captured.lock().unwrap() = request.provider_options;
            let events = vec![StreamEvent::TextDelta("Go title".to_string())];
            Ok(Box::pin(stream::iter(
                events
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    #[tokio::test]
    async fn title_request_carries_opencode_session_header() {
        let captured = Arc::new(StdMutex::new(None));
        let provider: Arc<dyn Provider> = Arc::new(HeaderCapturingProvider {
            captured: captured.clone(),
            model: title_test_provider_model(),
        });

        let title = generate_session_title_llm(
            "Investigate flaky tests",
            provider,
            "test-model",
            "ses_abc",
        )
        .await;

        assert_eq!(title.as_deref(), Some("Go title"));
        let options = captured
            .lock()
            .unwrap()
            .clone()
            .expect("provider options captured");
        assert_eq!(
            options["headers"]["x-opencode-session"],
            serde_json::json!("ses_abc")
        );
    }

    struct TitleBudgetProvider {
        model: ModelInfo,
        captured_max_tokens: Arc<StdMutex<Option<u64>>>,
        reasoning_tokens: u64,
    }

    #[async_trait]
    impl Provider for TitleBudgetProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }

        async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            *self.captured_max_tokens.lock().unwrap() = request.max_tokens;
            let budget = request.max_tokens.unwrap_or(0);
            // Emulate a reasoning model: too small a visible budget is spent
            // entirely on hidden reasoning and produces no title text.
            let answered = budget > self.reasoning_tokens;
            Ok(ChatResponse {
                id: "chat_mock".to_string(),
                model: self.model.id.clone(),
                choices: vec![opencode_provider::Choice {
                    index: 0,
                    message: Message {
                        role: Role::Assistant,
                        content: Content::Text(if answered {
                            "Flaky login test investigation".to_string()
                        } else {
                            String::new()
                        }),
                        cache_control: None,
                        provider_options: None,
                    },
                    finish_reason: Some(if answered { "stop" } else { "length" }.to_string()),
                }],
                usage: None,
            })
        }

        async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
            *self.captured_max_tokens.lock().unwrap() = request.max_tokens;
            let budget = request.max_tokens.unwrap_or(0);
            // Emulate a reasoning model: too small a visible budget is spent
            // entirely on hidden reasoning and produces no title text.
            let answered = budget > self.reasoning_tokens;
            let events = if answered {
                vec![StreamEvent::TextDelta(
                    "Flaky login test investigation".to_string(),
                )]
            } else {
                Vec::new()
            };
            Ok(Box::pin(stream::iter(
                events
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    #[tokio::test]
    async fn title_request_uses_model_output_budget_not_a_tiny_cap() {
        let captured = Arc::new(StdMutex::new(None));
        let mut model = title_test_provider_model();
        model.max_output_tokens = 384_000;
        let provider: Arc<dyn Provider> = Arc::new(TitleBudgetProvider {
            model,
            captured_max_tokens: captured.clone(),
            reasoning_tokens: 300,
        });

        let title = generate_session_title_llm(
            "Investigate flaky login tests",
            provider,
            "test-model",
            "ses_budget",
        )
        .await;

        assert_eq!(title.as_deref(), Some("Flaky login test investigation"));
        assert_eq!(
            *captured.lock().unwrap(),
            Some(SESSION_TITLE_MAX_OUTPUT_TOKENS)
        );
    }

    #[tokio::test]
    async fn title_request_respects_smaller_model_output_limit() {
        let captured = Arc::new(StdMutex::new(None));
        let mut model = title_test_provider_model();
        model.max_output_tokens = 1024;
        let provider: Arc<dyn Provider> = Arc::new(TitleBudgetProvider {
            model,
            captured_max_tokens: captured.clone(),
            reasoning_tokens: 300,
        });

        let _ = generate_session_title_llm(
            "Investigate flaky login tests",
            provider,
            "test-model",
            "ses_budget_small",
        )
        .await;

        assert_eq!(*captured.lock().unwrap(), Some(1024));
    }

    #[tokio::test]
    async fn ensure_title_titles_tool_first_session_from_first_user_message() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("Investigate the flaky test");
        // Simulate a first assistant turn that only called tools. Title generation
        // must not depend on `should_run_first_step_postprocessing`.
        let assistant = session.add_assistant_message();
        assistant.add_tool_call(
            "call_1",
            "read".to_string(),
            serde_json::json!({ "filePath": "src/lib.rs" }),
        );

        SessionPrompt::ensure_title(&mut session, title_test_provider(), "test-model").await;

        assert!(!session.is_default_title());
        assert_eq!(session.title, "Flaky test investigation");
        assert!(!session.is_auto_title_pending());
    }

    #[tokio::test]
    async fn ensure_title_never_overwrites_user_rename() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("Investigate the flaky test");
        session.set_title("My own title");
        session.mark_title_user_owned();

        SessionPrompt::ensure_title(&mut session, title_test_provider(), "test-model").await;

        assert_eq!(session.title, "My own title");
        assert!(!session.should_generate_title());
    }

    #[tokio::test]
    async fn ensure_title_upgrades_pending_fallback_to_generated_title() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("Investigate the flaky test");
        session.set_auto_title("Investigate the flaky test");

        SessionPrompt::ensure_title(&mut session, title_test_provider(), "test-model").await;

        assert_eq!(session.title, "Flaky test investigation");
        assert!(!session.is_auto_title_pending());
    }

    #[tokio::test]
    async fn ensure_title_keeps_default_title_when_generation_fails() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("Investigate the flaky test");

        let failing = Arc::new(ScriptedStreamProvider {
            chat_text: None,
            model: title_test_provider_model(),
            events: Vec::new(),
        });
        SessionPrompt::ensure_title(&mut session, failing, "test-model").await;

        assert!(session.is_default_title());
        assert!(!session.title.contains("Investigate the flaky test"));
    }

    #[test]
    fn promotes_summary_title_to_durable_auto_title_when_placeholder() {
        let mut session = Session::new("proj", ".");
        {
            let message = session.add_user_message("why do jasper and lapis not appear");
            message.metadata.insert(
                "summary_title".to_string(),
                serde_json::json!("Jasper and Lapis Run Actions"),
            );
        }

        SessionPrompt::promote_auto_title_from_summary(&mut session, None);

        assert_eq!(session.title, "Jasper and Lapis Run Actions");
        assert!(session.is_auto_title_pending());
        assert!(
            session.should_generate_title(),
            "a promoted summary title must remain upgradeable by a later LLM pass"
        );
    }

    #[test]
    fn promotion_never_overwrites_user_rename() {
        let mut session = Session::new("proj", ".");
        session.set_title("My own title");
        session.mark_title_user_owned();
        {
            let message = session.add_user_message("why do jasper and lapis not appear");
            message.metadata.insert(
                "summary_title".to_string(),
                serde_json::json!("Jasper and Lapis Run Actions"),
            );
        }

        SessionPrompt::promote_auto_title_from_summary(&mut session, None);

        assert_eq!(session.title, "My own title");
        assert!(!session.is_auto_title_pending());
    }

    #[test]
    fn summary_title_hint_uses_first_non_empty_user_summary() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("first");
        {
            let assistant = session.add_assistant_message();
            assistant.metadata.insert(
                "summary_title".to_string(),
                serde_json::json!("Assistant title is ignored"),
            );
        }
        {
            let second = session.add_user_message("second");
            second.metadata.insert(
                "summary_title".to_string(),
                serde_json::json!("Second title"),
            );
        }

        assert_eq!(
            summary_title_hint(&session.messages).as_deref(),
            Some("Second title")
        );
    }

    #[tokio::test]
    async fn ensure_title_rejects_verbatim_echo() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("Investigate the flaky test");

        let echoing = Arc::new(ScriptedStreamProvider {
            chat_text: Some("Investigate the flaky test".to_string()),
            model: title_test_provider_model(),
            events: Vec::new(),
        });
        SessionPrompt::ensure_title(&mut session, echoing, "test-model").await;

        assert!(session.is_default_title());
        assert!(!session.title.contains("Investigate the flaky test"));
    }

    #[tokio::test]
    async fn ensure_title_retries_multiple_user_message_session_from_first_message_only() {
        let mut session = Session::new("proj", ".");
        session.add_user_message("first request");
        session.add_assistant_message();
        session.add_user_message("second request");

        // A failed first title attempt must stay retryable even after the user
        // sends more messages; the source is always the first user message.
        assert_eq!(
            session_title_source(&session).as_deref(),
            Some("first request")
        );

        let first = Arc::new(ScriptedStreamProvider {
            chat_text: Some("First Request Investigation".to_string()),
            model: title_test_provider_model(),
            events: Vec::new(),
        });
        SessionPrompt::ensure_title(&mut session, first, "test-model").await;
        assert_eq!(session.title, "First Request Investigation");
        assert!(!session.should_generate_title());
    }

    #[test]
    fn clean_session_title_strips_think_blocks_and_caps_length() {
        let cleaned =
            clean_session_title("<think>planning</think>\n  Flaky test investigation  \n")
                .expect("title should parse");
        assert_eq!(cleaned, "Flaky test investigation");

        let long = "a".repeat(120);
        let capped = clean_session_title(&long).expect("long title should parse");
        assert_eq!(capped.chars().count(), 100);
        assert!(capped.ends_with("..."));
    }

    #[test]
    fn filter_compacted_messages_keeps_tail_after_last_compaction() {
        let session_id = "ses_test".to_string();
        let before = SessionMessage::user(session_id.clone(), "before");
        let mut compact = SessionMessage::assistant(session_id.clone());
        compact.parts.push(crate::MessagePart {
            id: "prt_compact".to_string(),
            part_type: PartType::Compaction {
                summary: "summary".to_string(),
            },
            created_at: chrono::Utc::now(),
            message_id: None,
        });
        let after = SessionMessage::user(session_id, "after");

        let filtered = SessionPrompt::filter_compacted_messages(&[before, compact, after]);
        assert_eq!(filtered.len(), 2);
        assert!(filtered[0]
            .parts
            .iter()
            .any(|p| matches!(p.part_type, PartType::Compaction { .. })));
    }

    #[test]
    fn manual_compaction_preserves_pending_user_prompt() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();

        for i in 0..12 {
            session
                .messages
                .push(SessionMessage::user(session_id.clone(), format!("old {i}")));
            session
                .messages
                .push(SessionMessage::assistant(session_id.clone()));
        }
        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "continue"));

        let summary = compact_session_history(&mut session)
            .expect("history before the pending prompt is compactable");
        assert!(!summary.is_empty());

        let filtered = SessionPrompt::filter_compacted_messages(&session.messages);
        let texts: Vec<String> = filtered.iter().map(collect_text).collect();
        assert!(
            texts.iter().any(|text| text == "continue"),
            "pending user prompt must survive compaction; got {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text.starts_with("old ")),
            "compacted history must be dropped; got {texts:?}"
        );
        assert!(filtered[0]
            .parts
            .iter()
            .any(|p| matches!(p.part_type, PartType::Compaction { .. })));
    }

    #[test]
    fn manual_compaction_excludes_synthetic_reminders() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();

        let mut user = SessionMessage::user(
            session_id.clone(),
            "Investigate the compass calibration bug",
        );
        user.add_synthetic_text(
            "<system-reminder>\nScopeMux delta context (evidence only):\n- [high] src/compass.rs\n</system-reminder>",
        );
        session.messages.push(user);

        let mut assistant = SessionMessage::assistant(session_id.clone());
        assistant.add_text("The calibration table is stale in src/compass.rs.");
        session.messages.push(assistant);
        session
            .messages
            .push(SessionMessage::user(session_id, "continue"));

        let summary = compact_session_history(&mut session)
            .expect("history before the pending prompt is compactable");

        assert!(
            !summary.contains("ScopeMux"),
            "synthetic ScopeMux context must not enter the summary: {summary}"
        );
        assert!(
            !summary.contains("<system-reminder>"),
            "system-reminder markup must not enter the summary: {summary}"
        );
        assert!(
            summary.contains("compass calibration bug"),
            "real user text must be summarized: {summary}"
        );
        assert!(
            summary.contains("calibration table is stale"),
            "real assistant text must be summarized: {summary}"
        );
    }

    #[test]
    fn manual_compaction_summary_is_structured_beyond_old_cap() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();

        session.messages.push(SessionMessage::user(
            session_id.clone(),
            "Plan the release workflow migration",
        ));
        for i in 0..6 {
            let mut assistant = SessionMessage::assistant(session_id.clone());
            assistant.add_text(format!(
                "Step {i}: inspected the deployment pipeline and recorded the constraints for the migration."
            ));
            session.messages.push(assistant);
            session.messages.push(SessionMessage::user(
                session_id.clone(),
                format!("Continue with release migration detail number {i}"),
            ));
        }
        session
            .messages
            .push(SessionMessage::user(session_id, "final pending prompt"));

        let summary = compact_session_history(&mut session)
            .expect("history before the pending prompt is compactable");

        assert!(
            summary.chars().count() > 500,
            "the summary must not stop at the old 500-character cap"
        );
        assert!(
            summary.contains("## Goal"),
            "the summary should have a goal section: {summary}"
        );
        assert!(
            summary.contains("## Recent conversation"),
            "the summary should retain recent conversation context: {summary}"
        );
        assert!(
            !summary.contains("final pending prompt"),
            "the pending prompt is retained separately and must not be summarized"
        );
    }

    #[test]
    fn manual_compaction_returns_none_without_older_history() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();
        session
            .messages
            .push(SessionMessage::user(session_id, "single oversized prompt"));

        assert!(compact_session_history(&mut session).is_none());
    }

    #[test]
    fn manual_compaction_trims_oversized_current_turn_tail_and_preserves_pairing() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();
        for i in 0..3 {
            session
                .messages
                .push(SessionMessage::user(session_id.clone(), format!("old {i}")));
            session
                .messages
                .push(SessionMessage::assistant(session_id.clone()));
        }
        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "pending prompt"));
        let mut tail = SessionMessage::assistant(session_id.clone());
        tail.add_tool_call(
            "call_big",
            "read",
            serde_json::json!({"file_path": "/tmp/huge.png"}),
        );
        tail.add_tool_result("call_big", "A".repeat(2_000_000), false);
        session.messages.push(tail);

        let summary = compact_session_history(&mut session)
            .expect("history before pending prompt is compactable");
        assert!(!summary.is_empty());

        let filtered = SessionPrompt::filter_compacted_messages(&session.messages);
        let texts: Vec<String> = filtered.iter().map(collect_text).collect();
        assert!(texts.iter().any(|text| text == "pending prompt"));

        let mut saw_call = false;
        let mut saw_result = false;
        for message in &filtered {
            for part in &message.parts {
                match &part.part_type {
                    PartType::ToolCall { id, .. } if id == "call_big" => saw_call = true,
                    PartType::ToolResult {
                        tool_call_id,
                        content,
                        ..
                    } if tool_call_id == "call_big" => {
                        saw_result = true;
                        assert!(
                            content.chars().count() < 10_000,
                            "oversized tail result must be truncated, got {} chars",
                            content.chars().count()
                        );
                        assert!(content.contains("truncated by compaction"));
                    }
                    _ => {}
                }
            }
        }
        assert!(
            saw_call && saw_result,
            "tool call/result pairing must survive"
        );
    }

    #[test]
    fn manual_compaction_trims_tail_even_without_older_history() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();
        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "pending prompt"));
        let mut tail = SessionMessage::assistant(session_id);
        tail.add_tool_call("call_big", "read", serde_json::json!({}));
        tail.add_tool_result("call_big", "B".repeat(200_000), false);
        session.messages.push(tail);

        let summary = compact_session_history(&mut session)
            .expect("current-turn tail is compactable even without older turns");
        assert!(!summary.is_empty());
        let filtered = SessionPrompt::filter_compacted_messages(&session.messages);
        let result_len = filtered
            .iter()
            .flat_map(|m| m.parts.iter())
            .find_map(|p| match &p.part_type {
                PartType::ToolResult { content, .. } => Some(content.chars().count()),
                _ => None,
            })
            .unwrap();
        assert!(result_len < 10_000);
    }

    #[test]
    fn compact_session_history_inserts_visible_marker() {
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();
        for i in 0..3 {
            session
                .messages
                .push(SessionMessage::user(session_id.clone(), format!("old {i}")));
            session
                .messages
                .push(SessionMessage::assistant(session_id.clone()));
        }
        session
            .messages
            .push(SessionMessage::user(session_id, "latest"));

        let summary = compact_session_history(&mut session)
            .expect("manual compaction should run on multi-turn history");
        assert!(!summary.is_empty());
        assert!(
            session.messages.iter().any(|m| m
                .parts
                .iter()
                .any(|p| matches!(p.part_type, PartType::Compaction { .. }))),
            "manual compaction must insert a visible Compaction part"
        );
        let filtered = SessionPrompt::filter_compacted_messages(&session.messages);
        assert!(collect_text(filtered.last().unwrap()).contains("latest"));
    }

    fn collect_text(message: &SessionMessage) -> String {
        message
            .parts
            .iter()
            .filter_map(|p| match &p.part_type {
                PartType::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn temp_plan_reminder(exists: bool) -> PlanReminder {
        let path = std::env::temp_dir()
            .join(format!("opencode-plan-reminder-{}", std::process::id()))
            .join("plans")
            .join("1-x.md");
        PlanReminder { path, exists }
    }

    #[test]
    fn insert_reminders_adds_plan_mode_with_create_wording() {
        let messages = vec![SessionMessage::user("ses_test", "plan this")];
        let plan = temp_plan_reminder(false);
        let output = insert_reminders(&messages, "plan", false, &plan);
        let injected = collect_text(output.last().unwrap());
        assert!(injected.contains("Plan mode is active"));
        assert!(injected.contains(&plan.path.display().to_string()));
        assert!(injected.contains("No plan file exists yet"));
    }

    #[test]
    fn insert_reminders_adds_plan_mode_with_incremental_wording() {
        let messages = vec![SessionMessage::user("ses_test", "plan this")];
        let plan = temp_plan_reminder(true);
        let output = insert_reminders(&messages, "plan", false, &plan);
        let injected = collect_text(output.last().unwrap());
        assert!(injected.contains("A plan file already exists at"));
        assert!(injected.contains(&plan.path.display().to_string()));
    }

    #[test]
    fn insert_reminders_adds_build_switch_after_plan() {
        let mut user = SessionMessage::user("ses_test", "execute this");
        user.metadata
            .insert("agent".to_string(), serde_json::json!("plan"));
        let plan = temp_plan_reminder(true);
        let output = insert_reminders(&[user], "build", true, &plan);
        let injected = collect_text(output.last().unwrap());
        assert!(injected.contains("Your operational mode has changed from plan to build"));
        assert!(injected.contains(&plan.path.display().to_string()));
    }

    #[test]
    fn insert_reminders_skips_plan_reminder_when_already_in_plan() {
        let messages = vec![SessionMessage::user("ses_test", "continue")];
        let plan = temp_plan_reminder(true);
        let output = insert_reminders(&messages, "plan", true, &plan);
        let injected = collect_text(output.last().unwrap());
        assert!(!injected.contains("Plan mode is active"));
    }

    #[tokio::test]
    async fn prompt_with_update_hook_emits_incremental_snapshots() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let provider = Arc::new(ScriptedStreamProvider {
            chat_text: None,
            model: ModelInfo {
                id: "test-model".to_string(),
                name: "Test Model".to_string(),
                provider: "mock".to_string(),
                context_window: 8192,
                max_output_tokens: 1024,
                supports_vision: false,
                supports_tools: false,
                cost_per_million_input: 0.0,
                cost_per_million_output: 0.0,
            },
            events: vec![
                StreamEvent::Start,
                StreamEvent::TextDelta("Hel".to_string()),
                StreamEvent::TextDelta("lo".to_string()),
                StreamEvent::FinishStep {
                    finish_reason: Some("stop".to_string()),
                    usage: StreamUsage {
                        prompt_tokens: 3,
                        completion_tokens: 2,
                        ..Default::default()
                    },
                    provider_metadata: None,
                },
                StreamEvent::Done,
            ],
        });

        let snapshots = Arc::new(StdMutex::new(Vec::<Session>::new()));
        let snapshot_sink = snapshots.clone();
        let deltas = Arc::new(StdMutex::new(Vec::<(String, usize, String)>::new()));
        let delta_sink = deltas.clone();
        let hook: SessionUpdateHook = Arc::new(move |update| match update {
            SessionUpdate::Snapshot(snapshot) => snapshot_sink
                .lock()
                .expect("snapshot lock should not poison")
                .push(*snapshot),
            SessionUpdate::Delta(delta) => delta_sink
                .lock()
                .expect("delta lock should not poison")
                .push((delta.field, delta.offset, delta.delta)),
        });

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            parts: vec![PartInput::Text {
                text: "Say hello".to_string(),
            }],
            tools: None,
        };

        prompt
            .prompt_with_update_hook(
                input,
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                Some(hook),
            )
            .await
            .expect("prompt_with_update_hook should succeed");

        let snapshots_guard = snapshots.lock().expect("snapshot lock should not poison");
        assert!(snapshots_guard.len() >= 3);
        let saw_partial = snapshots_guard.iter().any(|snap| {
            snap.messages
                .iter()
                .rev()
                .find(|m| matches!(m.role, MessageRole::Assistant))
                .map(|m| m.get_text() == "Hel")
                .unwrap_or(false)
        });
        assert!(
            saw_partial,
            "expected at least one streamed partial assistant snapshot"
        );
        drop(snapshots_guard);

        let deltas_guard = deltas.lock().expect("delta lock should not poison");
        assert_eq!(
            deltas_guard.as_slice(),
            &[
                ("text".to_string(), 0, "Hel".to_string()),
                ("text".to_string(), 3, "lo".to_string()),
            ],
            "streamed text must surface as incremental deltas with byte offsets"
        );
        drop(deltas_guard);

        let final_text = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant))
            .map(SessionMessage::get_text)
            .unwrap_or_default();
        assert_eq!(final_text, "Hello");
    }

    #[tokio::test]
    async fn step_boundary_handoff_steers_queued_prompt_into_running_turn() {
        let requests = Arc::new(StdMutex::new(Vec::<Vec<String>>::new()));
        let provider = Arc::new(SteeringSequenceProvider {
            model: ModelInfo {
                id: "test-model".to_string(),
                name: "Test Model".to_string(),
                provider: "mock".to_string(),
                context_window: 8192,
                max_output_tokens: 1024,
                supports_vision: false,
                supports_tools: false,
                cost_per_million_input: 0.0,
                cost_per_million_output: 0.0,
            },
            calls: std::sync::atomic::AtomicUsize::new(0),
            requests: requests.clone(),
        });
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        session.set_title("Steering test");

        let mut materialized = SessionMessage::user(&session.id, "steered prompt");
        materialized.id = "msg_steer".to_string();
        let materialized_part_id = materialized.parts[0].id.clone();
        let materialized_for_handoff = materialized.clone();

        let handed_off = Arc::new(StdMutex::new(false));
        let handoff_flag = handed_off.clone();
        let handoff: QueueHandoff = Arc::new(move || {
            let flag = handoff_flag.clone();
            let materialized = materialized_for_handoff.clone();
            Box::pin(async move {
                let mut done = flag.lock().unwrap();
                if *done {
                    return None;
                }
                *done = true;
                Some(SteerInput {
                    message_id: "msg_steer".to_string(),
                    materialized,
                    parts: vec![PartInput::Text {
                        text: "steered prompt".to_string(),
                    }],
                    model: Some(ModelRef {
                        provider_id: "mock".to_string(),
                        model_id: "test-model".to_string(),
                    }),
                    agent: None,
                    variant: None,
                })
            })
        });

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            parts: vec![PartInput::Text {
                text: "active prompt".to_string(),
            }],
            tools: None,
        };

        prompt
            .prompt_with_update_hook_and_handoff(
                input,
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
                Some(handoff),
            )
            .await
            .expect("steering prompt should succeed");

        let requests = requests.lock().unwrap();
        assert!(requests.len() >= 2, "expected at least two model steps");
        assert!(
            requests[1]
                .iter()
                .any(|text| text.contains("steered prompt")),
            "the second model request must include the steered prompt: {:?}",
            requests
        );
        drop(requests);

        let steered = session.get_message("msg_steer").expect("steered message");
        assert_eq!(
            steered.get_text(),
            "steered prompt",
            "the steered prompt must appear exactly once"
        );
        let text_parts: Vec<_> = steered
            .parts
            .iter()
            .filter(|part| matches!(part.part_type, PartType::Text { .. }))
            .collect();
        assert_eq!(
            text_parts.len(),
            1,
            "steering must reuse the accept-time materialized text part"
        );
        assert_eq!(
            text_parts[0].id, materialized_part_id,
            "the runner must keep the canonical materialized part id"
        );
    }

    #[tokio::test]
    async fn step_boundary_steers_at_most_one_queued_prompt_per_boundary() {
        let requests = Arc::new(StdMutex::new(Vec::<Vec<String>>::new()));
        let provider = Arc::new(SteeringSequenceProvider {
            model: ModelInfo {
                id: "test-model".to_string(),
                name: "Test Model".to_string(),
                provider: "mock".to_string(),
                context_window: 8192,
                max_output_tokens: 1024,
                supports_vision: false,
                supports_tools: false,
                cost_per_million_input: 0.0,
                cost_per_million_output: 0.0,
            },
            calls: std::sync::atomic::AtomicUsize::new(0),
            requests: requests.clone(),
        });
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        session.set_title("Single handoff test");
        let session_id = session.id.clone();

        let make_steer = |id: &str, text: &str| {
            let mut materialized = SessionMessage::user(&session_id, text);
            materialized.id = id.to_string();
            SteerInput {
                message_id: id.to_string(),
                materialized,
                parts: vec![PartInput::Text {
                    text: text.to_string(),
                }],
                model: Some(ModelRef {
                    provider_id: "mock".to_string(),
                    model_id: "test-model".to_string(),
                }),
                agent: None,
                variant: None,
            }
        };
        let handoffs = Arc::new(StdMutex::new(std::collections::VecDeque::from([
            make_steer("msg_first", "first queued prompt"),
            make_steer("msg_second", "second queued prompt"),
        ])));
        let handoff_calls = Arc::new(StdMutex::new(0usize));
        let handoff_calls_for_callback = handoff_calls.clone();
        let handoff: QueueHandoff = Arc::new(move || {
            let handoffs = handoffs.clone();
            let calls = handoff_calls_for_callback.clone();
            Box::pin(async move {
                *calls.lock().unwrap() += 1;
                handoffs.lock().unwrap().pop_front()
            })
        });

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            parts: vec![PartInput::Text {
                text: "active prompt".to_string(),
            }],
            tools: None,
        };

        prompt
            .prompt_with_update_hook_and_handoff(
                input,
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
                Some(handoff),
            )
            .await
            .expect("single-step boundary steering should succeed");

        assert_eq!(
            *handoff_calls.lock().unwrap(),
            1,
            "a step boundary must call the queue handoff once"
        );
        assert!(session.get_message("msg_first").is_some());
        assert!(
            session.get_message("msg_second").is_none(),
            "only the next queued prompt may be steered at a boundary"
        );
        let requests = requests.lock().unwrap();
        assert!(requests.len() >= 2);
        assert!(requests[1]
            .iter()
            .any(|text| text.contains("first queued prompt")));
        assert!(
            requests[1]
                .iter()
                .all(|text| !text.contains("second queued prompt")),
            "the second queued prompt must wait for the next boundary: {:?}",
            requests[1]
        );
    }

    #[tokio::test]
    async fn stalled_stream_error_fails_the_turn_visibly() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let provider = Arc::new(ScriptedStreamProvider {
            chat_text: None,
            model: ModelInfo {
                id: "test-model".to_string(),
                name: "Test Model".to_string(),
                provider: "mock".to_string(),
                context_window: 8192,
                max_output_tokens: 1024,
                supports_vision: false,
                supports_tools: true,
                cost_per_million_input: 0.0,
                cost_per_million_output: 0.0,
            },
            // Reasoning then partial text, then the idle-timeout wrapper
            // reports the stream stalled: the BUG-038 shape where no tool call,
            // finish reason, or completion ever arrives.
            events: vec![
                StreamEvent::Start,
                StreamEvent::ReasoningStart {
                    id: "reasoning-0".to_string(),
                },
                StreamEvent::ReasoningDelta {
                    id: "reasoning-0".to_string(),
                    text: "Let me look for board files".to_string(),
                },
                StreamEvent::ReasoningEnd {
                    id: "reasoning-0".to_string(),
                },
                StreamEvent::TextDelta("I'll look".to_string()),
                StreamEvent::Error(
                    "Provider stream stalled: no events received for 90s".to_string(),
                ),
            ],
        });

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "find the board".to_string(),
            }],
        };

        let result = prompt
            .prompt_with_update_hook(
                input,
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
            )
            .await;

        assert!(
            result.is_err(),
            "a stalled stream must fail the turn instead of hanging silently"
        );
        let error = result.err().expect("error checked above").to_string();
        assert!(
            error.contains("stalled"),
            "the failure must name the stall: {error}"
        );
    }

    #[tokio::test]
    async fn empty_stop_step_surfaces_error_instead_of_silent_stop() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let provider = Arc::new(ScriptedStreamProvider {
            chat_text: None,
            model: ModelInfo {
                id: "test-model".to_string(),
                name: "Test Model".to_string(),
                provider: "mock".to_string(),
                context_window: 8192,
                max_output_tokens: 1024,
                supports_vision: false,
                supports_tools: true,
                cost_per_million_input: 0.0,
                cost_per_million_output: 0.0,
            },
            // A clean step that carries no text, reasoning, or tool call — the
            // BUG-118 shape where the model appeared to "do nothing" and the
            // session stopped silently.
            events: vec![
                StreamEvent::Start,
                StreamEvent::FinishStep {
                    finish_reason: Some("stop".to_string()),
                    usage: StreamUsage::default(),
                    provider_metadata: None,
                },
                StreamEvent::Done,
            ],
        });

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "do the thing".to_string(),
            }],
        };

        let result = prompt
            .prompt_with_update_hook(
                input,
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
            )
            .await;

        let error = result
            .expect_err("an empty assistant turn must fail loudly, not stop silently")
            .to_string();
        assert!(
            error.contains("empty response"),
            "the failure must name the empty response: {error}"
        );
        let last = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant))
            .expect("an assistant message should be recorded");
        assert!(
            last.metadata.get("finish_reason").and_then(|v| v.as_str()) == Some("empty-response"),
            "the durable turn should be marked empty-response, got {:?}",
            last.metadata.get("finish_reason")
        );
    }

    #[tokio::test]
    async fn text_only_prompt_triggers_retrieval_metadata_for_active_profile() {
        let prompt = SessionPrompt::default();
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let mut session = Session::new("proj", temp_dir.path().to_string_lossy().into_owned());
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "ollama".to_string(),
                model_id: "qwen3:30b".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "what does helper define?".to_string(),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("text-only prompt should succeed");
        let message = session.messages.last().expect("user message should exist");
        assert!(session
            .metadata
            .contains_key("workspace_intelligence_profile"));
        assert!(matches!(
            message
                .metadata
                .get("retrieval_provider")
                .and_then(|value| value.as_str()),
            Some("generic" | "scopemux")
        ));
        assert!(message.metadata.contains_key("retrieval_representation"));
        assert_eq!(
            message
                .metadata
                .get("retrieval_candidates")
                .and_then(|value| value.as_array()),
            Some(&Vec::new())
        );
        assert!(message.metadata.contains_key("retrieval_fallback_reason"));
    }

    #[tokio::test]
    async fn text_only_prompt_without_matching_profile_skips_retrieval() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "no profile matches this model".to_string(),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("text-only prompt should succeed");
        let message = session.messages.last().expect("user message should exist");
        assert!(!session
            .metadata
            .contains_key("workspace_intelligence_profile"));
        assert!(!message.metadata.contains_key("retrieval_provider"));
        assert!(!message.metadata.contains_key("retrieval_fallback_reason"));
    }

    #[test]
    fn retrieval_telemetry_labels_cover_fallback_and_freshness() {
        use opencode_types::{MapFreshness, RetrievalFallbackReason};
        assert_eq!(retrieval_fallback_reason_label(None), "none");
        assert_eq!(
            retrieval_fallback_reason_label(Some(RetrievalFallbackReason::UnsupportedLanguage)),
            "unsupported_language"
        );
        assert_eq!(
            retrieval_fallback_reason_label(Some(RetrievalFallbackReason::NoMatches)),
            "no_matches"
        );
        assert_eq!(
            retrieval_fallback_reason_label(Some(RetrievalFallbackReason::ProviderUnavailable)),
            "provider_unavailable"
        );
        assert_eq!(
            retrieval_fallback_reason_label(Some(RetrievalFallbackReason::StaleMap)),
            "stale_map"
        );
        assert_eq!(
            crate::retrieval::freshness_label(MapFreshness::Fresh),
            "fresh"
        );
        assert_eq!(
            crate::retrieval::freshness_label(MapFreshness::Lagging),
            "lagging"
        );
        assert_eq!(
            crate::retrieval::freshness_label(MapFreshness::Stale),
            "stale"
        );
        assert_eq!(
            crate::retrieval::freshness_label(MapFreshness::Unknown),
            "unknown"
        );
    }

    #[tokio::test]
    async fn active_profile_returns_retrieval_perf_for_turn_telemetry() {
        let prompt = SessionPrompt::default();
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let mut session = Session::new("proj", temp_dir.path().to_string_lossy().into_owned());
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "ollama".to_string(),
                model_id: "qwen3:30b".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "what does helper define?".to_string(),
            }],
        };

        let perf = prompt
            .create_user_message_with_retrieval(&input, &mut session)
            .await
            .expect("text-only prompt should succeed")
            .expect("matching profile should emit retrieval dimensions");
        assert!(perf.activated);
        assert_eq!(perf.profile.as_deref(), Some("qwen-ollama-experiment"));
        assert!(matches!(
            perf.provider.as_deref(),
            Some("generic" | "scopemux")
        ));
        assert!(perf.representation.is_some());
        assert!(perf.budget.is_some());
        assert!(perf.latency_ms.is_some());
        assert!(perf.fallback_reason.is_some());
        assert!(perf.injected_tokens.is_some());
    }

    #[tokio::test]
    async fn no_matching_profile_returns_no_retrieval_perf() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "no profile matches this model".to_string(),
            }],
        };

        let perf = prompt
            .create_user_message_with_retrieval(&input, &mut session)
            .await
            .expect("text-only prompt should succeed");
        assert!(perf.is_none());
    }

    #[tokio::test]
    async fn active_profile_without_objective_emits_skipped_retrieval_perf() {
        let prompt = SessionPrompt::default();
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let mut session = Session::new("proj", temp_dir.path().to_string_lossy().into_owned());
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "ollama".to_string(),
                model_id: "qwen3:30b".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::File {
                url: "data:text/plain;base64,aGVsbG8=".to_string(),
                filename: Some("note.txt".to_string()),
                mime: Some("text/plain".to_string()),
            }],
        };

        let perf = prompt
            .create_user_message_with_retrieval(&input, &mut session)
            .await
            .expect("data-only prompt should succeed")
            .expect("matching profile should emit retrieval dimensions");
        assert!(!perf.activated);
        assert_eq!(perf.provider.as_deref(), Some("none"));
        assert_eq!(perf.profile.as_deref(), Some("qwen-ollama-experiment"));
        assert_eq!(perf.skip_reason.as_deref(), Some("no_objective"));
        assert!(perf.latency_ms.is_none());
        assert!(perf.injected_tokens.is_none());

        let message = session.messages.last().expect("user message should exist");
        assert_eq!(
            message.metadata.get("retrieval_activated"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            message
                .metadata
                .get("retrieval_provider")
                .and_then(|value| value.as_str()),
            Some("none")
        );
        assert_eq!(
            message
                .metadata
                .get("retrieval_profile")
                .and_then(|value| value.as_str()),
            Some("qwen-ollama-experiment")
        );
        assert_eq!(
            message
                .metadata
                .get("retrieval_skip_reason")
                .and_then(|value| value.as_str()),
            Some("no_objective")
        );
        for absent in [
            "retrieval_representation",
            "retrieval_candidates",
            "retrieval_fallback_reason",
            "retrieval_freshness",
        ] {
            assert!(
                !message.metadata.contains_key(absent),
                "skipped retrieval must not fabricate {absent}"
            );
        }
    }

    #[test]
    fn retrieval_message_metadata_surfaces_negative_and_fallback_cases() {
        use opencode_types::{
            MapFreshness, RetrievalFallbackReason, RetrievalRepresentation, RetrievalResponse,
        };

        // A matched profile skipped because text retrieval is not active.
        let mut session = Session::new("proj", ".");
        {
            let msg = session.add_user_message("hello");
            write_retrieval_message_metadata(msg, "generic-profile", false, false, None);
        }
        let msg = session.messages.last().unwrap();
        assert_eq!(
            msg.metadata.get("retrieval_skip_reason"),
            Some(&serde_json::json!("no_seeds"))
        );
        assert!(!msg.metadata.contains_key("retrieval_fallback_reason"));
        assert!(!msg.metadata.contains_key("retrieval_candidates"));

        // Retrieval attempted but failed completely.
        let mut session = Session::new("proj", ".");
        {
            let msg = session.add_user_message("hello");
            write_retrieval_message_metadata(msg, "qwen-profile", true, true, None);
        }
        let msg = session.messages.last().unwrap();
        assert_eq!(
            msg.metadata.get("retrieval_activated"),
            Some(&serde_json::json!(true))
        );
        assert_eq!(
            msg.metadata
                .get("retrieval_provider")
                .and_then(|v| v.as_str()),
            Some("none")
        );
        assert_eq!(
            msg.metadata
                .get("retrieval_fallback_reason")
                .and_then(|v| v.as_str()),
            Some("provider_unavailable")
        );
        assert!(!msg.metadata.contains_key("retrieval_skip_reason"));
        assert!(!msg.metadata.contains_key("retrieval_candidates"));

        // Stale map fallback preserves the stale_map reason and freshness.
        let response = RetrievalResponse {
            candidates: Vec::new(),
            provider: "generic".to_string(),
            representation: RetrievalRepresentation::Search,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: Some(RetrievalFallbackReason::StaleMap),
            freshness: Some(MapFreshness::Stale),
        };
        let mut session = Session::new("proj", ".");
        {
            let msg = session.add_user_message("hello");
            write_retrieval_message_metadata(msg, "qwen-profile", true, true, Some(&response));
        }
        let msg = session.messages.last().unwrap();
        assert_eq!(
            msg.metadata
                .get("retrieval_provider")
                .and_then(|v| v.as_str()),
            Some("generic")
        );
        assert_eq!(
            msg.metadata
                .get("retrieval_fallback_reason")
                .and_then(|v| v.as_str()),
            Some("stale_map")
        );
        assert_eq!(
            msg.metadata
                .get("retrieval_freshness")
                .and_then(|v| v.as_str()),
            Some("stale")
        );
        assert_eq!(
            msg.metadata.get("retrieval_candidates"),
            Some(&serde_json::json!([]))
        );

        // A successful response with no fallback reason records "none".
        let clean = RetrievalResponse {
            provider: "scopemux".to_string(),
            freshness: Some(MapFreshness::Lagging),
            fallback_reason: None,
            ..response.clone()
        };
        let mut session = Session::new("proj", ".");
        {
            let msg = session.add_user_message("hello");
            write_retrieval_message_metadata(msg, "qwen-profile", true, true, Some(&clean));
        }
        let msg = session.messages.last().unwrap();
        assert_eq!(
            msg.metadata
                .get("retrieval_fallback_reason")
                .and_then(|v| v.as_str()),
            Some("none")
        );
        assert_eq!(
            msg.metadata
                .get("retrieval_freshness")
                .and_then(|v| v.as_str()),
            Some("lagging")
        );

        // A no-match response records its specific fallback reason and measured freshness.
        let fresh = RetrievalResponse {
            provider: "scopemux".to_string(),
            freshness: Some(MapFreshness::Fresh),
            fallback_reason: Some(RetrievalFallbackReason::NoMatches),
            ..response
        };
        let mut session = Session::new("proj", ".");
        {
            let msg = session.add_user_message("hello");
            write_retrieval_message_metadata(msg, "qwen-profile", true, true, Some(&fresh));
        }
        let msg = session.messages.last().unwrap();
        assert_eq!(
            msg.metadata
                .get("retrieval_fallback_reason")
                .and_then(|v| v.as_str()),
            Some("no_matches")
        );
        assert_eq!(
            msg.metadata
                .get("retrieval_freshness")
                .and_then(|v| v.as_str()),
            Some("fresh")
        );
        assert_eq!(
            msg.metadata.get("retrieval_representation"),
            Some(&serde_json::json!(RetrievalRepresentation::Search))
        );
    }

    #[tokio::test]
    async fn create_user_message_reuses_materialized_message_exactly_once() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let materialized = session.add_user_message_with_id("msg_materialized", "queued text");
        materialized
            .metadata
            .insert("queued_pending".to_string(), serde_json::json!(true));

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: Some("msg_materialized".to_string()),
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "queued text".to_string(),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("materialized message should be consumed");

        let user_messages: Vec<&SessionMessage> = session
            .messages
            .iter()
            .filter(|message| matches!(message.role, MessageRole::User))
            .collect();
        assert_eq!(
            user_messages.len(),
            1,
            "accept-time materialization must not create a second user message"
        );
        assert_eq!(user_messages[0].id, "msg_materialized");
        assert!(
            user_messages[0].metadata.get("queued_pending").is_none(),
            "the queued marker clears once the runner consumes the message"
        );
    }

    #[tokio::test]
    async fn create_user_message_creates_one_message_for_requested_id() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: Some("msg_requested".to_string()),
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Text {
                text: "fresh prompt".to_string(),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("prompt should be materialized");

        let user_messages: Vec<&SessionMessage> = session
            .messages
            .iter()
            .filter(|message| matches!(message.role, MessageRole::User))
            .collect();
        assert_eq!(user_messages.len(), 1);
        assert_eq!(user_messages[0].id, "msg_requested");
    }

    #[tokio::test]
    async fn create_user_message_persists_pending_subtask_payload() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::Subtask {
                prompt: "Inspect codegen path".to_string(),
                description: Some("Inspect codegen".to_string()),
                agent: "explore".to_string(),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("create_user_message should succeed");

        let msg = session.messages.last().expect("user message should exist");
        let pending = msg
            .metadata
            .get("pending_subtasks")
            .and_then(|v| v.as_array())
            .expect("pending_subtasks metadata should exist");
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].get("agent").and_then(|v| v.as_str()),
            Some("explore")
        );
        assert_eq!(
            pending[0].get("prompt").and_then(|v| v.as_str()),
            Some("Inspect codegen path")
        );
        assert!(msg.parts.iter().any(|p| match &p.part_type {
            PartType::Subtask { status, .. } => status == "pending",
            _ => false,
        }));
    }

    #[tokio::test]
    async fn create_user_message_decodes_text_data_url() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::File {
                url: "data:text/plain;base64,SGVsbG8=".to_string(),
                filename: Some("inline.txt".to_string()),
                mime: Some("text/plain".to_string()),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("create_user_message should succeed");

        let message = session.messages.last().expect("message should exist");
        let text = message
            .parts
            .iter()
            .filter_map(|part| match &part.part_type {
                PartType::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("Hello"));

        let synthetic = message
            .parts
            .iter()
            .filter_map(|part| match &part.part_type {
                PartType::Text {
                    text,
                    synthetic: Some(true),
                    ..
                } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            synthetic
                .iter()
                .any(|text| text.starts_with("Called the Read tool")),
            "data-url attachment header must be synthetic"
        );
        assert!(
            synthetic.iter().any(|text| text.contains("Hello")),
            "data-url attachment body must be synthetic"
        );
        assert!(
            message
                .parts
                .iter()
                .any(|part| matches!(part.part_type, PartType::File { .. })),
            "the attachment badge part must remain"
        );
    }

    #[tokio::test]
    async fn create_user_message_file_url_with_range_reads_only_requested_lines() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let file_path = temp_dir.path().join("sample.rs");
        let content = (1..=30)
            .map(|n| format!("L{:02}", n))
            .collect::<Vec<_>>()
            .join("\n");
        tokio::fs::write(&file_path, content)
            .await
            .expect("write should succeed");

        let mut url = url::Url::from_file_path(&file_path).expect("file path should convert");
        url.set_query(Some("start=10&end=20"));

        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::File {
                url: url.to_string(),
                filename: Some("sample.rs".to_string()),
                mime: Some("text/plain".to_string()),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("create_user_message should succeed");

        let message = session.messages.last().expect("message should exist");
        let text = message
            .parts
            .iter()
            .filter_map(|part| match &part.part_type {
                PartType::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("L10"));
        assert!(text.contains("L20"));
        assert!(!text.contains("L09"));
        assert!(!text.contains("L21"));
    }

    #[tokio::test]
    async fn create_user_message_file_url_injects_nearby_instructions() {
        let prompt = SessionPrompt::default();
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let project_root = temp_dir.path().to_path_buf();
        let src_dir = project_root.join("src");
        tokio::fs::create_dir_all(&src_dir)
            .await
            .expect("src directory should create");
        tokio::fs::write(src_dir.join("AGENTS.md"), "Prefer immutable updates")
            .await
            .expect("instructions should write");

        let file_path = src_dir.join("sample.rs");
        tokio::fs::write(&file_path, "fn main() {}")
            .await
            .expect("file should write");

        let mut session = Session::new("proj", project_root.to_string_lossy().to_string());
        let file_url = url::Url::from_file_path(&file_path)
            .expect("file path should convert")
            .to_string();
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::File {
                url: file_url,
                filename: Some("sample.rs".to_string()),
                mime: Some("text/plain".to_string()),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("create_user_message should succeed");

        let message = session.messages.last().expect("message should exist");
        let text = message
            .parts
            .iter()
            .filter_map(|part| match &part.part_type {
                PartType::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("<system-reminder>"));
        assert!(text.contains("Instructions from:"));
        assert!(text.contains("Prefer immutable updates"));

        let header = message
            .parts
            .iter()
            .find(|part| {
                matches!(&part.part_type, PartType::Text { text, .. }
                    if text.starts_with("Called the Read tool"))
            })
            .expect("read header part");
        assert!(
            matches!(
                &header.part_type,
                PartType::Text {
                    synthetic: Some(true),
                    ..
                }
            ),
            "read header must be synthetic so the transcript hides it"
        );
        let body = message
            .parts
            .iter()
            .find(|part| {
                matches!(&part.part_type, PartType::Text { text, .. }
                    if text.contains("fn main()"))
            })
            .expect("file body part");
        assert!(
            matches!(
                &body.part_type,
                PartType::Text {
                    synthetic: Some(true),
                    ..
                }
            ),
            "attached file body must be synthetic"
        );
        let instructions = message
            .parts
            .iter()
            .find(|part| {
                matches!(&part.part_type, PartType::Text { text, .. }
                    if text.contains("Instructions from:"))
            })
            .expect("instruction part");
        assert!(
            matches!(
                &instructions.part_type,
                PartType::Text {
                    synthetic: Some(true),
                    ..
                }
            ),
            "AGENTS.md reminder must be synthetic"
        );
        assert!(
            message
                .parts
                .iter()
                .any(|part| matches!(part.part_type, PartType::File { .. })),
            "the attachment badge part must remain"
        );
    }

    #[tokio::test]
    async fn create_user_message_file_url_dedupes_instruction_injection_per_message() {
        let prompt = SessionPrompt::default();
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let project_root = temp_dir.path().to_path_buf();
        let src_dir = project_root.join("src");
        tokio::fs::create_dir_all(&src_dir)
            .await
            .expect("src directory should create");
        tokio::fs::write(src_dir.join("AGENTS.md"), "Shared file rules")
            .await
            .expect("instructions should write");

        let file_a = src_dir.join("a.rs");
        let file_b = src_dir.join("b.rs");
        tokio::fs::write(&file_a, "fn a() {}")
            .await
            .expect("file a should write");
        tokio::fs::write(&file_b, "fn b() {}")
            .await
            .expect("file b should write");

        let mut session = Session::new("proj", project_root.to_string_lossy().to_string());
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![
                PartInput::File {
                    url: url::Url::from_file_path(&file_a)
                        .expect("file a path should convert")
                        .to_string(),
                    filename: Some("a.rs".to_string()),
                    mime: Some("text/plain".to_string()),
                },
                PartInput::File {
                    url: url::Url::from_file_path(&file_b)
                        .expect("file b path should convert")
                        .to_string(),
                    filename: Some("b.rs".to_string()),
                    mime: Some("text/plain".to_string()),
                },
            ],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("create_user_message should succeed");

        let message = session.messages.last().expect("message should exist");
        let text = message
            .parts
            .iter()
            .filter_map(|part| match &part.part_type {
                PartType::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert_eq!(text.matches("Instructions from:").count(), 1);
    }

    #[tokio::test]
    async fn create_user_message_file_url_injects_agents_but_not_claude_for_file_scope() {
        let prompt = SessionPrompt::default();
        let temp_dir = tempfile::tempdir().expect("tempdir should create");
        let project_root = temp_dir.path().to_path_buf();
        let src_dir = project_root.join("src");
        tokio::fs::create_dir_all(&src_dir)
            .await
            .expect("src directory should create");
        tokio::fs::write(project_root.join("AGENTS.md"), "Root agents rule")
            .await
            .expect("root AGENTS should write");
        tokio::fs::write(src_dir.join("CLAUDE.md"), "src claude rule")
            .await
            .expect("src CLAUDE should write");

        let file_path = src_dir.join("sample.rs");
        tokio::fs::write(&file_path, "fn main() {}")
            .await
            .expect("file should write");

        let mut session = Session::new("proj", project_root.to_string_lossy().to_string());
        let file_url = url::Url::from_file_path(&file_path)
            .expect("file path should convert")
            .to_string();
        let input = PromptInput {
            session_id: session.id.clone(),
            message_id: None,
            model: None,
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            tools: None,
            parts: vec![PartInput::File {
                url: file_url,
                filename: Some("sample.rs".to_string()),
                mime: Some("text/plain".to_string()),
            }],
        };

        prompt
            .create_user_message(&input, &mut session)
            .await
            .expect("create_user_message should succeed");

        let message = session.messages.last().expect("message should exist");
        let text = message
            .parts
            .iter()
            .filter_map(|part| match &part.part_type {
                PartType::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("Root agents rule"));
        assert!(!text.contains("src claude rule"));
    }

    #[test]
    fn shell_exec_uses_zsh_login_invocation() {
        let invocation = resolve_shell_invocation(Some("/bin/zsh"), "echo hello");
        assert_eq!(invocation.program, "/bin/zsh");
        assert_eq!(invocation.args[0], "-c");
        assert_eq!(invocation.args[1], "-l");
        assert!(invocation.args[2].contains(".zshenv"));
        assert!(invocation.args[2].contains("eval"));
    }

    #[test]
    fn shell_exec_uses_bash_login_invocation() {
        let invocation = resolve_shell_invocation(Some("/bin/bash"), "echo hello");
        assert_eq!(invocation.program, "/bin/bash");
        assert_eq!(invocation.args[0], "-c");
        assert_eq!(invocation.args[1], "-l");
        assert!(invocation.args[2].contains("shopt -s expand_aliases"));
        assert!(invocation.args[2].contains(".bashrc"));
    }

    #[test]
    fn persisted_subsessions_roundtrip_via_session_metadata() {
        let mut session = Session::new("proj", ".");
        let mut map = HashMap::new();
        map.insert(
            "task_explore_1".to_string(),
            PersistedSubsession {
                agent: "explore".to_string(),
                model: Some("anthropic:claude".to_string()),
                disabled_tools: vec!["task".to_string()],
                history: vec![PersistedSubsessionTurn {
                    prompt: "Inspect src".to_string(),
                    output: "Done".to_string(),
                }],
            },
        );

        SessionPrompt::save_persisted_subsessions(&mut session, &map);
        let loaded = SessionPrompt::load_persisted_subsessions(&session);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded["task_explore_1"].agent, "explore");
        assert_eq!(loaded["task_explore_1"].history.len(), 1);
    }

    #[test]
    fn parse_model_string_supports_provider_prefix() {
        let model = SessionPrompt::parse_model_string("openai:gpt-4o");
        assert_eq!(model.provider_id, "openai");
        assert_eq!(model.model_id, "gpt-4o");
    }

    #[test]
    fn compose_subsession_prompt_includes_recent_history() {
        let history = vec![PersistedSubsessionTurn {
            prompt: "Find files".to_string(),
            output: "Found 10 files".to_string(),
        }];
        let composed = SessionPrompt::compose_subsession_prompt(&history, "Continue");
        assert!(composed.contains("Previous conversation"));
        assert!(composed.contains("Find files"));
        assert!(composed.contains("Continue"));
    }

    #[tokio::test]
    async fn resolve_tools_with_mcp_registry_merges_dynamic_tools() {
        let tool_registry = opencode_tool::create_default_registry().await;
        let mcp_registry = opencode_mcp::McpToolRegistry::new();
        mcp_registry
            .register(opencode_mcp::McpTool::new(
                "github",
                "search",
                Some("Search GitHub".to_string()),
                serde_json::json!({
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"}
                    }
                }),
            ))
            .await;

        let tools = resolve_tools_with_mcp_registry(&tool_registry, Some(&mcp_registry)).await;
        assert!(tools.iter().any(|t| t.name == "github_search"));
    }

    #[test]
    fn mcp_tools_from_session_reads_runtime_metadata() {
        let mut session = Session::new("proj", ".");
        session.metadata.insert(
            "mcp_tools".to_string(),
            serde_json::json!([{
                "name": "repo_search",
                "description": "Search repository",
                "parameters": {"type":"object","properties":{"q":{"type":"string"}}}
            }]),
        );

        let tools = SessionPrompt::mcp_tools_from_session(&session);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "repo_search");
    }

    #[tokio::test]
    async fn end_of_turn_does_not_rewrite_tool_results() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();

        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "old user message"));

        let mut old_assistant = SessionMessage::assistant(session_id.clone());
        old_assistant.add_tool_call("call_a", "bash", serde_json::json!({"command": "echo a"}));
        old_assistant.add_tool_result("call_a", "A".repeat(140_000), false);
        old_assistant.add_tool_call("call_b", "bash", serde_json::json!({"command": "echo b"}));
        old_assistant.add_tool_result("call_b", "B".repeat(140_000), false);
        session.messages.push(old_assistant);

        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "new user one"));
        session
            .messages
            .push(SessionMessage::assistant(session_id.clone()));
        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "new user two"));
        session
            .messages
            .push(SessionMessage::assistant(session_id.clone()));

        let provider = Arc::new(CapturingStopProvider::new("test-model", 1_000_000, 1_000));
        prompt
            .prompt_with_update_hook(
                test_prompt_input(&session.id, "latest prompt"),
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
            )
            .await
            .expect("prompt should complete");

        let contents: Vec<String> = session
            .messages
            .iter()
            .flat_map(|m| m.parts.iter())
            .filter_map(|p| match &p.part_type {
                PartType::ToolResult { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert!(
            contents.iter().any(|c| c == &"A".repeat(140_000)),
            "old tool results must not be rewritten at end of turn"
        );
        assert!(
            contents
                .iter()
                .all(|c| !c.contains("[tool result compacted]")),
            "no automatic tool-result pruning marker may be written"
        );
        assert!(
            !session
                .messages
                .iter()
                .flat_map(|m| m.parts.iter())
                .any(|p| matches!(p.part_type, PartType::Compaction { .. })),
            "no compaction part may be inserted automatically"
        );
    }

    #[test]
    fn resolve_model_limits_uses_provider_catalog() {
        let provider = StaticModelProvider::with_model("catalog-model", 1_048_576, 131_072);
        let limits = SessionPrompt::resolve_model_limits(&provider, "catalog-model", None).unwrap();
        assert_eq!(limits.context, 1_048_576);
        assert_eq!(limits.max_output, 131_072);
    }

    #[test]
    fn resolve_model_limits_refuses_unknown_context_window() {
        // A model registered with a 0 context window has no provider-declared
        // limit; ORT must refuse to run it instead of guessing 128k (BUG-076).
        let provider = StaticModelProvider::with_model("undeclared-model", 0, 4_096);
        let err = SessionPrompt::resolve_model_limits(&provider, "undeclared-model", None)
            .expect_err("unknown context window must be refused");
        assert!(
            err.to_string().contains("context limit"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn resolve_model_limits_refuses_model_not_in_catalog() {
        let provider = StaticModelProvider::with_model("catalog-model", 1_048_576, 131_072);
        let err = SessionPrompt::resolve_model_limits(&provider, "not-registered", None)
            .expect_err("unregistered model must be refused");
        assert!(
            err.to_string()
                .contains("no provider-declared token limits"),
            "unexpected error: {err}"
        );
    }

    // ── PartInput serde round-trip tests ──

    #[test]
    fn part_input_text_round_trip() {
        let part = PartInput::Text {
            text: "hello".to_string(),
        };
        let json = serde_json::to_value(&part).unwrap();
        assert_eq!(json["type"], "text");
        assert_eq!(json["text"], "hello");

        let back: PartInput = serde_json::from_value(json).unwrap();
        assert!(matches!(back, PartInput::Text { text } if text == "hello"));
    }

    #[test]
    fn part_input_file_round_trip() {
        let part = PartInput::File {
            url: "file:///tmp/test.rs".to_string(),
            filename: Some("test.rs".to_string()),
            mime: Some("text/plain".to_string()),
        };
        let json = serde_json::to_value(&part).unwrap();
        assert_eq!(json["type"], "file");
        assert_eq!(json["url"], "file:///tmp/test.rs");
        assert_eq!(json["filename"], "test.rs");

        let back: PartInput = serde_json::from_value(json).unwrap();
        assert!(matches!(back, PartInput::File { url, .. } if url == "file:///tmp/test.rs"));
    }

    #[test]
    fn part_input_agent_round_trip() {
        let part = PartInput::Agent {
            name: "explore".to_string(),
        };
        let json = serde_json::to_value(&part).unwrap();
        assert_eq!(json["type"], "agent");
        assert_eq!(json["name"], "explore");

        let back: PartInput = serde_json::from_value(json).unwrap();
        assert!(matches!(back, PartInput::Agent { name } if name == "explore"));
    }

    #[test]
    fn part_input_subtask_round_trip() {
        let part = PartInput::Subtask {
            prompt: "do stuff".to_string(),
            description: Some("stuff".to_string()),
            agent: "build".to_string(),
        };
        let json = serde_json::to_value(&part).unwrap();
        assert_eq!(json["type"], "subtask");
        assert_eq!(json["agent"], "build");

        let back: PartInput = serde_json::from_value(json).unwrap();
        assert!(matches!(back, PartInput::Subtask { agent, .. } if agent == "build"));
    }

    #[test]
    fn part_input_try_from_value() {
        let val = serde_json::json!({"type": "text", "text": "hi"});
        let part = PartInput::try_from(val).unwrap();
        assert!(matches!(part, PartInput::Text { text } if text == "hi"));
    }

    #[test]
    fn part_input_try_from_invalid_value() {
        let val = serde_json::json!({"type": "unknown", "data": 42});
        assert!(PartInput::try_from(val).is_err());
    }

    #[test]
    fn part_input_parse_array_mixed() {
        let arr = serde_json::json!([
            {"type": "text", "text": "hello"},
            {"type": "agent", "name": "explore"},
            {"type": "bogus"},
            {"type": "file", "url": "file:///x", "filename": "x", "mime": "text/plain"}
        ]);
        let parts = PartInput::parse_array(&arr);
        assert_eq!(parts.len(), 3); // bogus entry skipped
        assert!(matches!(&parts[0], PartInput::Text { text } if text == "hello"));
        assert!(matches!(&parts[1], PartInput::Agent { name } if name == "explore"));
        assert!(matches!(&parts[2], PartInput::File { url, .. } if url == "file:///x"));
    }

    #[test]
    fn part_input_parse_array_non_array() {
        let val = serde_json::json!("not an array");
        assert!(PartInput::parse_array(&val).is_empty());
    }

    #[test]
    fn part_input_file_skips_none_fields_in_json() {
        let part = PartInput::File {
            url: "file:///tmp/x".to_string(),
            filename: None,
            mime: None,
        };
        let json = serde_json::to_value(&part).unwrap();
        assert!(json.get("filename").is_none());
        assert!(json.get("mime").is_none());
    }

    // ── resolve_prompt_parts tests ──

    #[tokio::test]
    async fn resolve_prompt_parts_plain_text() {
        let parts = resolve_prompt_parts("just plain text", std::path::Path::new("/tmp"), &[], &[])
            .await
            .unwrap();
        assert_eq!(parts.len(), 1);
        assert!(matches!(&parts[0], PartInput::Text { text } if text == "just plain text"));
    }

    #[tokio::test]
    async fn resolve_prompt_parts_agent_fallback() {
        // @explore doesn't exist as a file, but is a known subagent.
        let subagents = vec!["explore".to_string(), "general".to_string()];
        let primaries = vec!["build".to_string(), "plan".to_string()];
        let parts = resolve_prompt_parts(
            "check @explore for details",
            std::path::Path::new("/tmp"),
            &subagents,
            &primaries,
        )
        .await
        .unwrap();
        assert_eq!(parts.len(), 2);
        assert!(matches!(&parts[0], PartInput::Text { .. }));
        assert!(matches!(&parts[1], PartInput::Agent { name } if name == "explore"));
    }

    #[tokio::test]
    async fn resolve_prompt_parts_routes_each_subagent_once() {
        let subagents = vec!["explore".to_string(), "general".to_string()];
        let parts = resolve_prompt_parts(
            "see @general then @explore",
            std::path::Path::new("/tmp"),
            &subagents,
            &[],
        )
        .await
        .unwrap();
        assert_eq!(parts.len(), 3);
        assert!(matches!(&parts[1], PartInput::Agent { name } if name == "general"));
        assert!(matches!(&parts[2], PartInput::Agent { name } if name == "explore"));
    }

    #[tokio::test]
    async fn resolve_prompt_parts_deduplicates() {
        let parts = resolve_prompt_parts(
            "see @explore and @explore again",
            std::path::Path::new("/tmp"),
            &["explore".to_string()],
            &[],
        )
        .await
        .unwrap();
        // text + one agent (deduplicated)
        assert_eq!(parts.len(), 2);
    }

    #[tokio::test]
    async fn resolve_prompt_parts_rejects_non_subagent_mention() {
        let error = resolve_prompt_parts(
            "please @build this",
            std::path::Path::new("/tmp"),
            &["explore".to_string()],
            &["build".to_string()],
        )
        .await
        .expect_err("primary mention must not silently fall through");
        assert!(
            matches!(error, PromptError::InvalidAgentMention(ref message)
            if message.contains("@build") && message.contains("not a subagent-capable agent"))
        );
    }

    #[tokio::test]
    async fn resolve_prompt_parts_leaves_unknown_mentions_as_text() {
        // A token that is neither a file nor a registered agent is not an agent
        // mention; it stays as plain prompt text.
        let parts = resolve_prompt_parts(
            "ping @nobody about it",
            std::path::Path::new("/tmp"),
            &["explore".to_string()],
            &["build".to_string()],
        )
        .await
        .unwrap();
        assert_eq!(parts.len(), 1);
        assert!(matches!(&parts[0], PartInput::Text { .. }));
    }

    #[tokio::test]
    async fn resolve_prompt_parts_real_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.rs");
        tokio::fs::write(&file, "fn main() {}").await.unwrap();

        let parts = resolve_prompt_parts("look at @test.rs", dir.path(), &[], &[])
            .await
            .unwrap();
        assert_eq!(parts.len(), 2);
        assert!(
            matches!(&parts[1], PartInput::File { mime, .. } if mime.as_deref() == Some("text/plain"))
        );
    }

    #[tokio::test]
    async fn resolve_prompt_parts_directory() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("src");
        tokio::fs::create_dir(&sub).await.unwrap();

        let parts = resolve_prompt_parts("look at @src", dir.path(), &[], &[])
            .await
            .unwrap();
        assert_eq!(parts.len(), 2);
        assert!(
            matches!(&parts[1], PartInput::File { mime, .. } if mime.as_deref() == Some("application/x-directory"))
        );
    }

    #[test]
    fn abort_pending_tool_calls_marks_unresolved_calls_as_error() {
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();

        // Add a user message
        session
            .messages
            .push(SessionMessage::user(sid.clone(), "do something"));

        // Add an assistant message with two tool calls but only one result
        let mut assistant = SessionMessage::assistant(sid.clone());
        assistant.add_tool_call("call_1", "bash", serde_json::json!({"command": "echo a"}));
        assistant.add_tool_call("call_2", "read_file", serde_json::json!({"path": "foo.rs"}));
        assistant.add_tool_result("call_1", "output a", false);
        // call_2 has no result — simulates abort mid-execution
        session.messages.push(assistant);

        SessionPrompt::abort_pending_tool_calls(&mut session);

        // call_2 should now have an error result
        let last_assistant = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant))
            .unwrap();

        let error_results: Vec<_> = last_assistant
            .parts
            .iter()
            .filter(|p| matches!(
                &p.part_type,
                PartType::ToolResult { tool_call_id, is_error, content, .. }
                    if tool_call_id == "call_2" && *is_error && content == "Tool execution aborted"
            ))
            .collect();

        assert_eq!(error_results.len(), 1, "call_2 should have an error result");
    }

    #[test]
    fn finalize_incomplete_turn_marks_terminal_and_resolves_calls() {
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();
        session
            .messages
            .push(SessionMessage::user(sid.clone(), "do something"));

        let mut assistant = SessionMessage::assistant(sid.clone());
        assistant.add_tool_call("call_1", "bash", serde_json::json!({"command": "echo a"}));
        assistant.add_tool_call("call_2", "read_file", serde_json::json!({"path": "foo.rs"}));
        assistant.add_tool_result("call_1", "output a", false);
        session.messages.push(assistant);

        SessionPrompt::finalize_incomplete_turn(
            &mut session,
            "error",
            "internal error (run panicked)",
        );

        let marked = session
            .messages
            .iter()
            .find(|m| m.metadata.get("finish_reason").is_some())
            .expect("a terminal assistant message");
        assert_eq!(
            marked.metadata.get("finish_reason"),
            Some(&serde_json::json!("error"))
        );
        assert_eq!(
            marked.metadata.get("error"),
            Some(&serde_json::json!("internal error (run panicked)"))
        );

        let last_assistant = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant))
            .unwrap();
        let resolved = last_assistant.parts.iter().any(|p| {
            matches!(
                &p.part_type,
                PartType::ToolResult { tool_call_id, is_error, .. }
                    if tool_call_id == "call_2" && *is_error
            )
        });
        assert!(resolved, "call_2 should be resolved with an error result");
    }

    #[test]
    fn mark_aborted_records_durable_error_state() {
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();
        session
            .messages
            .push(SessionMessage::user(sid.clone(), "stop this"));
        session.messages.push(SessionMessage::assistant(sid));

        SessionPrompt::mark_aborted(&mut session);

        let assistant = session.messages.last().expect("assistant message exists");
        assert_eq!(
            assistant.metadata.get("error"),
            Some(&serde_json::json!("aborted"))
        );
        assert_eq!(
            assistant.metadata.get("finish_reason"),
            Some(&serde_json::json!("aborted"))
        );
        assert_eq!(assistant.get_text(), "Aborted by user.");
    }

    #[test]
    fn mark_aborted_adds_text_when_only_reasoning_present() {
        // BUG-019: an interrupt during the thinking phase leaves an assistant
        // message carrying only reasoning. Reasoning is not serialized as
        // assistant content, so abort must add visible text to keep the next
        // provider request valid.
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();
        session
            .messages
            .push(SessionMessage::user(sid.clone(), "stop this"));
        let mut assistant = SessionMessage::assistant(sid);
        assistant.add_reasoning("weighing the request");
        session.messages.push(assistant);

        SessionPrompt::mark_aborted(&mut session);

        let assistant = session.messages.last().expect("assistant message exists");
        assert_eq!(
            assistant.metadata.get("error"),
            Some(&serde_json::json!("aborted"))
        );
        assert_eq!(
            assistant.metadata.get("finish_reason"),
            Some(&serde_json::json!("aborted"))
        );
        assert_eq!(assistant.get_text(), "Aborted by user.");
        assert_eq!(assistant.get_reasoning(), "weighing the request");
    }

    #[test]
    fn append_missing_tool_results_repairs_unresolved_calls() {
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();

        session
            .messages
            .push(SessionMessage::user(sid.clone(), "inspect the repo"));

        let mut assistant = SessionMessage::assistant(sid.clone());
        assistant.add_tool_call("call_ls", "ls", serde_json::json!({"path": "."}));
        assistant.add_tool_call(
            "call_grep",
            "grep",
            serde_json::json!({"pattern": "BUG-016"}),
        );
        assistant.add_tool_result("call_ls", "files", false);
        session.messages.push(assistant);

        let repaired = SessionPrompt::append_missing_tool_results(
            &mut session,
            "Tool execution ended before producing a result".to_string(),
        );

        assert_eq!(repaired, 1);
        let result_count = session
            .messages
            .iter()
            .flat_map(|message| &message.parts)
            .filter(|part| {
                matches!(
                    &part.part_type,
                    PartType::ToolResult { tool_call_id, is_error, content, .. }
                        if tool_call_id == "call_grep"
                            && *is_error
                            && content == "Tool execution ended before producing a result"
                )
            })
            .count();
        assert_eq!(result_count, 1);
        assert!(SessionPrompt::unresolved_tool_call_ids(&session).is_empty());
    }

    #[test]
    fn abort_pending_tool_calls_noop_when_all_resolved() {
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();

        session
            .messages
            .push(SessionMessage::user(sid.clone(), "do something"));

        let mut assistant = SessionMessage::assistant(sid.clone());
        assistant.add_tool_call("call_1", "bash", serde_json::json!({"command": "echo a"}));
        assistant.add_tool_result("call_1", "output a", false);
        session.messages.push(assistant);

        let part_count_before = session.messages.last().map(|m| m.parts.len()).unwrap_or(0);

        SessionPrompt::abort_pending_tool_calls(&mut session);

        let part_count_after = session.messages.last().map(|m| m.parts.len()).unwrap_or(0);

        assert_eq!(
            part_count_before, part_count_after,
            "No new parts should be added"
        );
    }

    #[test]
    fn abort_pending_tool_calls_handles_multiple_pending() {
        let mut session = Session::new("proj", ".");
        let sid = session.id.clone();

        session
            .messages
            .push(SessionMessage::user(sid.clone(), "do something"));

        let mut assistant = SessionMessage::assistant(sid.clone());
        assistant.add_tool_call("call_1", "bash", serde_json::json!({}));
        assistant.add_tool_call("call_2", "read_file", serde_json::json!({}));
        assistant.add_tool_call("call_3", "write_file", serde_json::json!({}));
        // No results at all — all three are pending
        session.messages.push(assistant);

        SessionPrompt::abort_pending_tool_calls(&mut session);

        let last_assistant = session
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant))
            .unwrap();

        let abort_results: Vec<_> = last_assistant
            .parts
            .iter()
            .filter(|p| {
                matches!(
                    &p.part_type,
                    PartType::ToolResult { is_error, content, .. }
                        if *is_error && content == "Tool execution aborted"
                )
            })
            .collect();

        assert_eq!(
            abort_results.len(),
            3,
            "All three pending calls should be aborted"
        );
    }

    struct CapturingStopProvider {
        model: ModelInfo,
        captured: Arc<StdMutex<Vec<ChatRequest>>>,
    }

    impl CapturingStopProvider {
        fn new(model_id: &str, context_window: u64, max_output_tokens: u64) -> Self {
            Self {
                model: ModelInfo {
                    id: model_id.to_string(),
                    name: "Capturing Model".to_string(),
                    provider: "mock".to_string(),
                    context_window,
                    max_output_tokens,
                    supports_vision: false,
                    supports_tools: false,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                captured: Arc::new(StdMutex::new(Vec::new())),
            }
        }
    }

    #[async_trait]
    impl Provider for CapturingStopProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
            self.captured
                .lock()
                .expect("capture lock should not poison")
                .push(request);
            let events = vec![
                StreamEvent::Start,
                StreamEvent::TextDelta("ok".to_string()),
                StreamEvent::FinishStep {
                    finish_reason: Some("stop".to_string()),
                    usage: StreamUsage {
                        prompt_tokens: 5,
                        completion_tokens: 1,
                        ..Default::default()
                    },
                    provider_metadata: None,
                },
                StreamEvent::Done,
            ];
            Ok(Box::pin(stream::iter(
                events
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    /// Provider that always rejects the request as a context overflow.
    struct OverflowProvider {
        model: ModelInfo,
        requests: Arc<StdMutex<Vec<ChatRequest>>>,
    }

    impl OverflowProvider {
        fn new(model_id: &str, context_window: u64, max_output_tokens: u64) -> Self {
            Self {
                model: ModelInfo {
                    id: model_id.to_string(),
                    name: "Overflow Model".to_string(),
                    provider: "mock".to_string(),
                    context_window,
                    max_output_tokens,
                    supports_vision: false,
                    supports_tools: false,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                requests: Arc::new(StdMutex::new(Vec::new())),
            }
        }
    }

    #[async_trait]
    impl Provider for OverflowProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
            self.requests
                .lock()
                .expect("request lock should not poison")
                .push(request);
            Err(ProviderError::ContextOverflow(
                "maximum context length exceeded".to_string(),
            ))
        }
    }

    /// Provider that returns the next canned reply for each `chat_stream` call,
    /// in order, so consecutive prompts in one session get distinct answers.
    struct SequencedStreamProvider {
        model: ModelInfo,
        replies: Arc<StdMutex<VecDeque<String>>>,
    }

    impl SequencedStreamProvider {
        fn with_replies(model_id: &str, replies: Vec<String>) -> Self {
            Self {
                model: ModelInfo {
                    id: model_id.to_string(),
                    name: "Sequenced Model".to_string(),
                    provider: "mock".to_string(),
                    context_window: 8192,
                    max_output_tokens: 1024,
                    supports_vision: false,
                    supports_tools: false,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                replies: Arc::new(StdMutex::new(replies.into())),
            }
        }

        fn reply_stream(&self) -> Vec<StreamEvent> {
            let mut guard = self.replies.lock().expect("reply lock should not poison");
            let text = guard.pop_front().unwrap_or_else(|| "FALLBACK".to_string());
            vec![
                StreamEvent::Start,
                StreamEvent::TextDelta(text),
                StreamEvent::FinishStep {
                    finish_reason: Some("stop".to_string()),
                    usage: StreamUsage {
                        prompt_tokens: 3,
                        completion_tokens: 2,
                        ..Default::default()
                    },
                    provider_metadata: None,
                },
                StreamEvent::Done,
            ]
        }
    }

    #[async_trait]
    impl Provider for SequencedStreamProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
            // Automatic title generation is an auxiliary call; it must not
            // consume a scripted reply from this sequenced provider.
            if request.system.as_deref() == Some(opencode_core::SESSION_TITLE_PROMPT) {
                return Ok(Box::pin(stream::empty()));
            }
            Ok(Box::pin(stream::iter(
                self.reply_stream()
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    /// Always emits a tool call, so the prompt loop keeps taking steps until a
    /// configured budget stops it. The tool name is intentionally unknown; the
    /// resulting error tool result still lets the loop continue.
    struct ToolCallLoopProvider {
        model: ModelInfo,
        calls: Arc<StdMutex<u32>>,
    }

    impl ToolCallLoopProvider {
        fn new(model_id: &str) -> Self {
            Self {
                model: ModelInfo {
                    id: model_id.to_string(),
                    name: "Tool Loop Model".to_string(),
                    provider: "mock".to_string(),
                    context_window: 8192,
                    max_output_tokens: 1024,
                    supports_vision: false,
                    supports_tools: true,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                calls: Arc::new(StdMutex::new(0)),
            }
        }
    }

    #[async_trait]
    impl Provider for ToolCallLoopProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, _request: ChatRequest) -> Result<StreamResult, ProviderError> {
            let (call_id, iteration) = {
                let mut calls = self.calls.lock().expect("calls lock should not poison");
                *calls += 1;
                (format!("call_{}", *calls), *calls)
            };
            let events = vec![
                StreamEvent::Start,
                StreamEvent::ToolCallEnd {
                    id: call_id,
                    name: "definitely_not_a_tool".to_string(),
                    // Distinct inputs keep this provider exercising the
                    // max-steps budget instead of the repetition guard.
                    input: serde_json::json!({ "iteration": iteration }),
                },
                StreamEvent::FinishStep {
                    finish_reason: Some("tool-calls".to_string()),
                    usage: StreamUsage::default(),
                    provider_metadata: None,
                },
                StreamEvent::Done,
            ];
            Ok(Box::pin(stream::iter(
                events
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    /// Always emits the same `skill {}` call, reproducing the recorded runaway
    /// pattern the repetition guard must terminate (BUG-096).
    struct RepetitionLoopProvider {
        model: ModelInfo,
        calls: Arc<StdMutex<u32>>,
    }

    impl RepetitionLoopProvider {
        fn new(model_id: &str) -> Self {
            Self {
                model: ModelInfo {
                    id: model_id.to_string(),
                    name: "Repetition Loop Model".to_string(),
                    provider: "mock".to_string(),
                    context_window: 8192,
                    max_output_tokens: 1024,
                    supports_vision: false,
                    supports_tools: true,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                calls: Arc::new(StdMutex::new(0)),
            }
        }
    }

    #[async_trait]
    impl Provider for RepetitionLoopProvider {
        fn id(&self) -> &str {
            "mock"
        }

        fn name(&self) -> &str {
            "Mock"
        }

        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }

        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            if self.model.id == id {
                Some(&self.model)
            } else {
                None
            }
        }

        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            Err(ProviderError::InvalidRequest(
                "chat() not used in this test".to_string(),
            ))
        }

        async fn chat_stream(&self, _request: ChatRequest) -> Result<StreamResult, ProviderError> {
            let call_id = {
                let mut calls = self.calls.lock().expect("calls lock should not poison");
                *calls += 1;
                format!("call_{}", *calls)
            };
            let events = vec![
                StreamEvent::Start,
                StreamEvent::ToolCallEnd {
                    id: call_id,
                    name: "skill".to_string(),
                    input: serde_json::json!({}),
                },
                StreamEvent::FinishStep {
                    finish_reason: Some("tool-calls".to_string()),
                    usage: StreamUsage::default(),
                    provider_metadata: None,
                },
                StreamEvent::Done,
            ];
            Ok(Box::pin(stream::iter(
                events
                    .into_iter()
                    .map(Result::<StreamEvent, ProviderError>::Ok),
            )))
        }
    }

    fn test_prompt_input(session_id: &str, text: &str) -> PromptInput {
        PromptInput {
            session_id: session_id.to_string(),
            message_id: None,
            model: Some(ModelRef {
                provider_id: "mock".to_string(),
                model_id: "test-model".to_string(),
            }),
            agent: None,
            no_reply: false,
            system: None,
            variant: None,
            parts: vec![PartInput::Text {
                text: text.to_string(),
            }],
            tools: None,
        }
    }

    /// Regression for BUG-003's second root cause: the session loop previously
    /// compared unordered message IDs to decide a follow-up prompt was already
    /// answered, which stalled every prompt after the first. Three consecutive
    /// prompts on one session must each complete with the correct reply.
    #[tokio::test]
    async fn session_handles_three_consecutive_prompts() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let provider = Arc::new(SequencedStreamProvider::with_replies(
            "test-model",
            vec![
                "answer-one".to_string(),
                "answer-two".to_string(),
                "answer-three".to_string(),
            ],
        ));

        let prompts = ["prompt one", "prompt two", "prompt three"];
        for (i, text) in prompts.iter().enumerate() {
            prompt
                .prompt_with_update_hook(
                    test_prompt_input(&session.id, text),
                    &mut session,
                    provider.clone(),
                    None,
                    None,
                    Vec::new(),
                    AgentParams::default(),
                    None,
                )
                .await
                .unwrap_or_else(|e| panic!("prompt {} should succeed: {}", i + 1, e));

            let assistant_texts: Vec<String> = session
                .messages
                .iter()
                .filter(|m| matches!(m.role, MessageRole::Assistant))
                .map(SessionMessage::get_text)
                .collect();
            assert_eq!(
                assistant_texts.len(),
                i + 1,
                "after prompt {} there should be {} assistant reply(ies)",
                i + 1,
                i + 1
            );
            assert_eq!(
                assistant_texts[i],
                format!("answer-{}", ["one", "two", "three"][i]),
                "reply {} should match the sequenced answer",
                i + 1
            );
        }
    }

    /// Regression for BUG-071: a configured step budget must end the turn with a
    /// visible terminal message instead of silently stopping after a tool
    /// result and requiring a manual "continue".
    #[tokio::test]
    async fn configured_max_steps_ends_turn_with_visible_terminal() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let provider = Arc::new(ToolCallLoopProvider::new("test-model"));

        prompt
            .prompt_with_update_hook(
                test_prompt_input(&session.id, "loop forever"),
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams {
                    max_steps: Some(3),
                    ..Default::default()
                },
                None,
            )
            .await
            .expect("prompt should complete");

        let tool_calls = session
            .messages
            .iter()
            .flat_map(|message| message.parts.iter())
            .filter(|part| matches!(part.part_type, PartType::ToolCall { .. }))
            .count();
        assert_eq!(tool_calls, 3, "the loop should stop exactly at the budget");

        let last_assistant = session
            .messages
            .iter()
            .rev()
            .find(|message| matches!(message.role, MessageRole::Assistant))
            .expect("assistant message");
        assert_eq!(
            last_assistant.metadata.get("finish_reason"),
            Some(&serde_json::json!("max-steps")),
            "the terminal finish reason should be recorded"
        );
        assert!(
            last_assistant.get_text().contains("step budget reached"),
            "the terminal message should be visible, got {:?}",
            last_assistant.get_text()
        );
    }

    /// BUG-096: three identical `(tool, {})` calls end the turn visibly instead
    /// of running unbounded.
    #[tokio::test]
    async fn repetition_guard_trips_on_three_identical_calls() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let provider = Arc::new(RepetitionLoopProvider::new("test-model"));
        let before = repetition_guard_trips();

        prompt
            .prompt_with_update_hook(
                test_prompt_input(&session.id, "loop forever"),
                &mut session,
                provider,
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
            )
            .await
            .expect("prompt should complete");

        let tool_calls = session
            .messages
            .iter()
            .flat_map(|message| message.parts.iter())
            .filter(|part| matches!(part.part_type, PartType::ToolCall { .. }))
            .count();
        assert_eq!(
            tool_calls, REPETITION_GUARD_THRESHOLD,
            "the guard should stop exactly at the threshold"
        );

        let terminal = session
            .messages
            .iter()
            .find(|message| {
                message.metadata.get("finish_reason")
                    == Some(&serde_json::json!("repetition-guard"))
            })
            .expect("a repetition-guard terminal message should be recorded");
        assert!(
            terminal.get_text().contains("repetition guard"),
            "the terminal message should be visible, got {:?}",
            terminal.get_text()
        );
        assert!(
            repetition_guard_trips() > before,
            "the guard firing counter should increment"
        );
    }

    #[test]
    fn repetition_guard_trips_only_on_identical_calls() {
        let mut guard = RepetitionGuard::default();
        let writes = [
            serde_json::json!({"path": "a.txt", "content": "a"}),
            serde_json::json!({"path": "b.txt", "content": "b"}),
            serde_json::json!({"path": "c.txt", "content": "c"}),
        ];
        for input in &writes {
            assert!(
                !guard.observe("write", input),
                "distinct inputs must not trip the guard"
            );
        }

        let mut guard = RepetitionGuard::default();
        assert!(!guard.observe("skill", &serde_json::json!({})));
        assert!(!guard.observe("skill", &serde_json::json!({})));
        assert!(
            guard.observe("skill", &serde_json::json!({})),
            "three identical calls must trip the guard"
        );
    }

    #[tokio::test]
    async fn long_prompt_loop_inserts_no_compaction_part() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        let session_id = session.id.clone();
        for i in 0..6 {
            session
                .messages
                .push(SessionMessage::user(session_id.clone(), format!("old-{i}")));
            let mut assistant = SessionMessage::assistant(session_id.clone());
            assistant.add_text(format!("old-reply-{i}"));
            assistant.add_tool_call(
                "call_old",
                "bash",
                serde_json::json!({"command": "echo old"}),
            );
            assistant.add_tool_result("call_old", "x".repeat(250_000), false);
            assistant.metadata.insert(
                "usage".to_string(),
                serde_json::json!({"prompt_tokens": 950_000_u64, "completion_tokens": 1}),
            );
            session.messages.push(assistant);
        }
        session
            .messages
            .push(SessionMessage::user(session_id.clone(), "pending-prompt"));
        let history_before = session.messages.len();

        let provider = Arc::new(CapturingStopProvider::new("test-model", 1_000_000, 1_000));
        prompt
            .prompt_with_update_hook(
                test_prompt_input(&session.id, "pending-prompt"),
                &mut session,
                provider.clone(),
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
            )
            .await
            .expect("prompt should complete without automatic compaction");

        assert!(
            !session
                .messages
                .iter()
                .flat_map(|m| m.parts.iter())
                .any(|p| matches!(p.part_type, PartType::Compaction { .. })),
            "long prompt loop must never insert a Compaction part automatically"
        );
        assert!(
            session.time.compacting.is_none(),
            "time_compacting must stay unset unless /compact is invoked"
        );
        let captured = provider.captured.lock().unwrap().clone();
        let last = captured.last().expect("provider received a request");
        assert!(
            last.messages.len() >= history_before,
            "provider request must keep the full history without an automatic compaction marker"
        );
        let rendered = format!("{:?}", last.messages);
        assert!(rendered.contains("old-0"));
        assert!(rendered.contains("pending-prompt"));
    }

    #[tokio::test]
    async fn provider_overflow_does_not_auto_compact() {
        let prompt = SessionPrompt::default();
        let mut session = Session::new("proj", ".");
        session.finalize_auto_title("Existing session");
        let session_id = session.id.clone();
        for i in 0..3 {
            session.messages.push(SessionMessage::user(
                session_id.clone(),
                format!("old prompt {i}"),
            ));
            session
                .messages
                .push(SessionMessage::assistant(session_id.clone()));
        }

        let provider = Arc::new(OverflowProvider::new("test-model", 1_000_000, 1_000));
        let error = prompt
            .prompt_with_update_hook(
                test_prompt_input(&session.id, "overflowing prompt"),
                &mut session,
                provider.clone(),
                None,
                None,
                Vec::new(),
                AgentParams::default(),
                None,
            )
            .await
            .expect_err("overflow must be a terminal error");
        let message = error.to_string();
        assert!(
            message.contains("/compact"),
            "error must tell the user to run /compact; got {message}"
        );
        assert!(
            message.contains("start a new session"),
            "error must offer starting a new session; got {message}"
        );
        assert_eq!(
            provider.requests.lock().unwrap().len(),
            1,
            "overflow must not retry automatically"
        );
        assert!(
            !session
                .messages
                .iter()
                .flat_map(|m| m.parts.iter())
                .any(|p| matches!(p.part_type, PartType::Compaction { .. })),
            "overflow must not insert a compaction marker"
        );
        assert!(
            session.time.compacting.is_none(),
            "overflow must not mark the session compacting"
        );
        assert!(
            session
                .messages
                .iter()
                .any(|m| collect_text(m).contains("old prompt 0")),
            "existing history must remain intact after overflow"
        );
    }

    #[test]
    fn dynamic_context_does_not_rewrite_the_stable_system_prefix() {
        let stable = "stable base prompt body";
        let messages_a =
            SessionPrompt::build_chat_messages(&[], Some(stable), Some("Today's date: Monday"))
                .expect("messages build");
        let messages_b =
            SessionPrompt::build_chat_messages(&[], Some(stable), Some("Today's date: Tuesday"))
                .expect("messages build");

        let leading_a = match &messages_a[0].content {
            Content::Text(text) => text.clone(),
            _ => panic!("stable system prompt must be text"),
        };
        let leading_b = match &messages_b[0].content {
            Content::Text(text) => text.clone(),
            _ => panic!("stable system prompt must be text"),
        };

        assert_eq!(leading_a, stable);
        assert_eq!(leading_a, leading_b, "leading prefix must not change");
        assert!(
            matches!(messages_a[1].content, Content::Text(ref text) if text.contains("Monday")),
            "dynamic context is a separate system message"
        );
        assert!(
            matches!(messages_b[1].content, Content::Text(ref text) if text.contains("Tuesday")),
            "dynamic context is a separate system message"
        );
    }
}
