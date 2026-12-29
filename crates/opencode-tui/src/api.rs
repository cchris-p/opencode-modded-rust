use opencode_config::Config as AppConfig;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Interactive OAuth flows wait on a human browser/device login, so they must
/// not be bound by the default 30s request timeout used for regular API calls.
const AUTH_FLOW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(360);

/// Timeout for auxiliary status/list requests (providers, agents, skills,
/// sessions, LSP, MCP). These are surfaced in dialogs and refreshed in the
/// background; a slow one must never make the TUI look frozen (BUG-092).
const AUX_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub slug: String,
    pub project_id: String,
    pub directory: String,
    #[serde(default)]
    pub workspace_identity: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub version: String,
    pub time: SessionTimeInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTimeInfo {
    pub created: i64,
    pub updated: i64,
    pub compacting: Option<i64>,
    pub archived: Option<i64>,
}

/// Explicit fork boundary, mirroring vanilla's `{type:"through"}` and
/// `{type:"before", messageID}` requests. `FullSession` carries every message
/// through the end; `Before` keeps messages strictly before the given message
/// (excluding it), matching the backend `Option<message_id>` semantics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForkBoundary {
    FullSession,
    Before(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionStatusInfo {
    pub status: String,
    pub idle: bool,
    pub busy: bool,
    /// Server-derived working indicator (FEAT-104): non-idle run with no
    /// pending permission/question in the session scope.
    #[serde(default)]
    pub loading: bool,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub next: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSummary {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagePart {
    pub id: String,
    #[serde(rename = "type")]
    pub part_type: String,
    pub text: Option<String>,
    pub file: Option<FileInfo>,
    #[serde(alias = "toolCall")]
    pub tool_call: Option<ToolCall>,
    #[serde(alias = "toolResult")]
    pub tool_result: Option<ToolResult>,
    #[serde(default)]
    pub synthetic: Option<bool>,
    #[serde(default)]
    pub ignored: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    pub url: String,
    pub filename: String,
    pub mime: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    #[serde(alias = "toolCallId")]
    pub tool_call_id: String,
    pub content: String,
    #[serde(alias = "isError")]
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageInfo {
    pub id: String,
    #[serde(alias = "sessionId")]
    pub session_id: String,
    pub role: String,
    pub created_at: i64,
    #[serde(default, alias = "completedAt")]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub finish: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    /// Accepted into the session queue but not yet consumed by a run.
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub cost: f64,
    #[serde(default)]
    pub tokens: MessageTokensInfo,
    #[serde(default)]
    pub parts: Vec<MessagePart>,
}

/// Bounded transcript page response (FEAT-101).
#[derive(Debug, Clone, Deserialize)]
pub struct MessagePageResponse {
    pub messages: Vec<MessageInfo>,
    pub before: Option<String>,
    pub after: Option<String>,
    #[serde(default)]
    pub has_older: bool,
    #[serde(default)]
    pub has_newer: bool,
    #[serde(default)]
    pub total_count: Option<u64>,
}

/// Lightweight user-prompt timeline entry (FEAT-101).
#[derive(Debug, Clone, Deserialize)]
pub struct TimelinePromptInfo {
    pub id: String,
    pub created_at: i64,
    pub preview: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessageTokensInfo {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub reasoning: u64,
    #[serde(default, alias = "cacheRead")]
    pub cache_read: u64,
    #[serde(default, alias = "cacheWrite")]
    pub cache_write: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptRequest {
    pub message: String,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub variant: Option<String>,
    pub command: Option<String>,
    pub arguments: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecuteShellRequest {
    pub command: String,
    pub workdir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateSessionRequest {
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateSessionRequest {
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderListResponse {
    pub providers: Vec<ProviderInfo>,
    #[serde(rename = "default")]
    pub default_model: HashMap<String, String>,
    #[serde(default)]
    pub setup: ProviderSetupInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderSetupInfo {
    #[serde(default)]
    pub authoritative_path: String,
    #[serde(default)]
    pub effective_provider: Option<String>,
    #[serde(default)]
    pub effective_model: Option<String>,
    #[serde(default)]
    pub selection_source: String,
    #[serde(default)]
    pub ollama_base_url: String,
    #[serde(default)]
    pub ollama_base_url_source: String,
    #[serde(default)]
    pub auth: HashMap<String, ProviderAuthStatusInfo>,
    /// Providers hidden by `disabled_providers` config (FEAT-109), surfaced in
    /// Settings so an exclusion is explained instead of silently missing.
    #[serde(default)]
    pub disabled_providers: Vec<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub fallback_models: Vec<String>,
    #[serde(default)]
    pub hierarchy_config_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelHierarchyResult {
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub fallback_models: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub effective_chain: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub models: Vec<ProviderModelInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderModelInfo {
    pub id: String,
    pub name: String,
    pub provider: String,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(
        default,
        alias = "context_window",
        alias = "contextWindow",
        alias = "contextLength"
    )]
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpStatusInfo {
    pub name: String,
    pub status: String,
    pub tools: usize,
    pub resources: usize,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpAuthStartInfo {
    pub authorization_url: String,
    pub client_id: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderAuthMethodInfo {
    #[serde(default)]
    pub index: usize,
    #[serde(rename = "type", default)]
    pub method_type: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

impl ProviderAuthMethodInfo {
    pub fn is_api(&self) -> bool {
        self.method_type.eq_ignore_ascii_case("api")
    }

    pub fn is_oauth(&self) -> bool {
        self.method_type.eq_ignore_ascii_case("oauth")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderAuthStatusInfo {
    pub configured: bool,
    #[serde(default)]
    pub auth_type: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderOAuthStartInfo {
    pub url: String,
    #[serde(rename = "method")]
    pub method_type: String,
    pub instructions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionRequestInfo {
    pub id: String,
    #[serde(alias = "sessionID")]
    pub session_id: String,
    pub permission: String,
    #[serde(default)]
    pub patterns: Vec<String>,
    pub tool: String,
    pub input: serde_json::Value,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionReplyRequest {
    pub reply: String,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PermissionReplyResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuestionOptionInfo {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

fn default_question_custom() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuestionPromptInfo {
    pub question: String,
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub options: Vec<QuestionOptionInfo>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default = "default_question_custom")]
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuestionInfo {
    pub id: String,
    #[serde(alias = "sessionID")]
    pub session_id: String,
    pub questions: Vec<QuestionPromptInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplyQuestionRequest {
    pub answers: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProviderOAuthAuthorizeRequest {
    method: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProviderOAuthCallbackRequest {
    method: usize,
    code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ApiAuthWriteRequest {
    #[serde(rename = "type")]
    auth_type: String,
    key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LspServerStatusInfo {
    pub id: String,
    pub root: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LspStatusResponse {
    servers: Vec<LspServerStatusInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FormatterStatusResponse {
    formatters: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareResponse {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactResponse {
    pub success: bool,
    #[serde(default)]
    pub compacted: bool,
    #[serde(default)]
    pub summary: Option<String>,
}

pub struct ApiClient {
    client: Client,
    /// Short-timeout client for auxiliary status/list endpoints. Session
    /// payloads, prompts, and other user actions stay on `client`.
    aux_client: Client,
    base_url: String,
    workspace_identity: String,
    pub current_session: Arc<RwLock<Option<SessionInfo>>>,
}

impl ApiClient {
    pub fn new(base_url: String, workspace_identity: String) -> Self {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .expect("Failed to create HTTP client");
        let aux_client = Client::builder()
            .connect_timeout(AUX_TIMEOUT)
            .timeout(AUX_TIMEOUT)
            .build()
            .expect("Failed to create auxiliary HTTP client");

        Self {
            client,
            aux_client,
            base_url,
            workspace_identity,
            current_session: Arc::new(RwLock::new(None)),
        }
    }

    pub fn create_session(&self, parent_id: Option<String>) -> anyhow::Result<SessionInfo> {
        let url = format!("{}/session", self.base_url);
        let request = CreateSessionRequest { parent_id };

        let response = self.client.post(&url).json(&request).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to create session: {} - {}", status, text);
        }

        let session: SessionInfo = response.json()?;
        Ok(session)
    }

    pub fn get_session(&self, session_id: &str) -> anyhow::Result<SessionInfo> {
        let url = format!("{}/session/{}", self.base_url, session_id);

        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get session: {} - {}", status, text);
        }

        let session: SessionInfo = response.json()?;
        Ok(session)
    }

    pub fn get_session_children(&self, session_id: &str) -> anyhow::Result<Vec<SessionInfo>> {
        let url = format!("{}/session/{}/children", self.base_url, session_id);

        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to get session children for `{}`: {} - {}",
                session_id,
                status,
                text
            );
        }

        let sessions: Vec<SessionInfo> = response.json()?;
        Ok(sessions)
    }

    pub fn list_sessions(&self) -> anyhow::Result<Vec<SessionInfo>> {
        self.list_sessions_filtered(None, None, None)
    }

    pub fn list_workspace_sessions_filtered(
        &self,
        search: Option<&str>,
        limit: Option<usize>,
    ) -> anyhow::Result<Vec<SessionInfo>> {
        self.list_sessions_filtered(search, limit, Some(&self.workspace_identity))
    }

    fn list_sessions_filtered(
        &self,
        search: Option<&str>,
        limit: Option<usize>,
        workspace_identity: Option<&str>,
    ) -> anyhow::Result<Vec<SessionInfo>> {
        let url = format!("{}/session", self.base_url);
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(search) = search.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("search", search.to_string()));
        }
        if let Some(limit) = limit.filter(|l| *l > 0) {
            params.push(("limit", limit.to_string()));
        }
        if let Some(workspace_identity) = workspace_identity
            .map(str::trim)
            .filter(|workspace| !workspace.is_empty())
        {
            params.push(("workspace_identity", workspace_identity.to_string()));
        }

        let request = if params.is_empty() {
            self.aux_client.get(&url)
        } else {
            self.aux_client.get(&url).query(&params)
        };
        let response = request.send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to list sessions: {} - {}", status, text);
        }

        let sessions: Vec<SessionInfo> = response.json()?;
        Ok(sessions)
    }

    pub fn get_session_status(&self) -> anyhow::Result<HashMap<String, SessionStatusInfo>> {
        let url = format!("{}/session/status", self.base_url);
        let response = self.aux_client.get(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get session status: {} - {}", status, text);
        }
        Ok(response.json::<HashMap<String, SessionStatusInfo>>()?)
    }

    pub fn update_session_title(
        &self,
        session_id: &str,
        title: &str,
    ) -> anyhow::Result<SessionInfo> {
        let url = format!("{}/session/{}", self.base_url, session_id);
        let request = UpdateSessionRequest {
            title: Some(title.to_string()),
        };
        let response = self.client.patch(&url).json(&request).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to update session `{}` title: {} - {}",
                session_id,
                status,
                text
            );
        }
        let session: SessionInfo = response.json()?;
        Ok(session)
    }

    pub fn delete_session(&self, session_id: &str) -> anyhow::Result<bool> {
        let url = format!("{}/session/{}", self.base_url, session_id);
        let response = self.client.delete(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to delete session `{}`: {} - {}",
                session_id,
                status,
                text
            );
        }
        let value = response.json::<serde_json::Value>()?;
        Ok(value
            .get("deleted")
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }

    pub fn send_prompt(
        &self,
        session_id: &str,
        content: String,
        agent: Option<String>,
        model: Option<String>,
        variant: Option<String>,
    ) -> anyhow::Result<serde_json::Value> {
        let url = format!("{}/session/{}/prompt", self.base_url, session_id);
        let request = PromptRequest {
            message: content,
            agent,
            model,
            variant,
            command: None,
            arguments: None,
        };

        let response = self.client.post(&url).json(&request).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to send prompt to {}: {} - {}", url, status, text);
        }

        let result: serde_json::Value = response.json()?;
        Ok(result)
    }

    pub fn execute_shell(
        &self,
        session_id: &str,
        command: String,
        workdir: Option<String>,
    ) -> anyhow::Result<serde_json::Value> {
        let url = format!("{}/session/{}/shell", self.base_url, session_id);
        let request = ExecuteShellRequest { command, workdir };
        let response = self.client.post(&url).json(&request).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to execute shell command: {} - {}", status, text);
        }

        Ok(response.json::<serde_json::Value>()?)
    }

    pub fn abort_session(&self, session_id: &str) -> anyhow::Result<serde_json::Value> {
        let url = format!("{}/session/{}/abort", self.base_url, session_id);
        let response = self.client.post(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to abort session: {} - {}", status, text);
        }

        Ok(response.json::<serde_json::Value>()?)
    }

    /// Cancel one waiting queued prompt without interrupting the active run.
    pub fn cancel_queued_prompt(
        &self,
        session_id: &str,
        message_id: &str,
    ) -> anyhow::Result<serde_json::Value> {
        let url = format!("{}/session/{}/prompt/cancel", self.base_url, session_id);
        let response = self
            .client
            .post(&url)
            .json(&serde_json::json!({ "message_id": message_id }))
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to cancel queued prompt {} in {}: {} - {}",
                message_id,
                session_id,
                status,
                text
            );
        }

        Ok(response.json::<serde_json::Value>()?)
    }

    /// FEAT-048: promote a running foreground `task` subagent of this session to
    /// the background (`ctrl+b`).
    pub fn background_session(&self, session_id: &str) -> anyhow::Result<serde_json::Value> {
        let url = format!("{}/session/{}/background", self.base_url, session_id);
        let response = self.client.post(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to background session task: {} - {}", status, text);
        }

        Ok(response.json::<serde_json::Value>()?)
    }

    pub fn get_config_providers(&self) -> anyhow::Result<ProviderListResponse> {
        let url = format!("{}/config/providers", self.base_url);

        let response = self.aux_client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get providers: {} - {}", status, text);
        }

        let providers: ProviderListResponse = response.json()?;
        Ok(providers)
    }

    pub fn patch_config(&self, patch: &AppConfig) -> anyhow::Result<AppConfig> {
        let url = format!("{}/config", self.base_url);
        let response = self.client.patch(&url).json(patch).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to update config: {} - {}", status, text);
        }

        Ok(response.json::<AppConfig>()?)
    }

    /// Persist the selected model and up to two fallback models (FEAT-111).
    pub fn set_model_hierarchy(
        &self,
        model: &str,
        fallback_models: &[String],
    ) -> anyhow::Result<ModelHierarchyResult> {
        let url = format!("{}/config/model-hierarchy", self.base_url);
        let response = self
            .client
            .patch(&url)
            .json(&serde_json::json!({
                "model": model,
                "fallback_models": fallback_models,
            }))
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to save model hierarchy: {} - {}", status, text);
        }

        Ok(response.json::<ModelHierarchyResult>()?)
    }

    /// Writes the explicit workspace default model to tracked `opencode.jsonc`.
    pub fn set_workspace_default_model(&self, model_ref: &str) -> anyhow::Result<String> {
        let url = format!("{}/config/model", self.base_url);
        let response = self
            .client
            .patch(&url)
            .json(&serde_json::json!({ "model": model_ref }))
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to set workspace default model: {} - {}",
                status,
                text
            );
        }

        Ok(response
            .json::<serde_json::Value>()?
            .get("path")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string())
    }

    /// Clears the tracked workspace default model pin from `opencode.jsonc`.
    pub fn reset_model_selection(&self) -> anyhow::Result<bool> {
        let url = format!("{}/config/model", self.base_url);
        let response = self.client.delete(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to reset model selection: {} - {}", status, text);
        }

        Ok(response
            .json::<serde_json::Value>()?
            .get("reset")
            .and_then(|value| value.as_bool())
            .unwrap_or(false))
    }

    pub fn get_provider_auth_methods(
        &self,
    ) -> anyhow::Result<HashMap<String, Vec<ProviderAuthMethodInfo>>> {
        let url = format!("{}/provider/auth", self.base_url);
        let response = self.aux_client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get provider auth methods: {} - {}", status, text);
        }

        Ok(response.json::<HashMap<String, Vec<ProviderAuthMethodInfo>>>()?)
    }

    pub fn get_provider_auth_status(
        &self,
        provider_id: &str,
    ) -> anyhow::Result<ProviderAuthStatusInfo> {
        let url = format!("{}/auth/{}", self.base_url, provider_id);
        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to get auth status for `{}`: {} - {}",
                provider_id,
                status,
                text
            );
        }

        Ok(response.json::<ProviderAuthStatusInfo>()?)
    }

    pub fn start_provider_oauth(
        &self,
        provider_id: &str,
        method: usize,
    ) -> anyhow::Result<ProviderOAuthStartInfo> {
        let url = format!("{}/provider/{}/oauth/authorize", self.base_url, provider_id);
        let response = self
            .client
            .post(&url)
            .timeout(AUTH_FLOW_TIMEOUT)
            .json(&ProviderOAuthAuthorizeRequest { method })
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to start provider auth for `{}`: {} - {}",
                provider_id,
                status,
                text
            );
        }

        Ok(response.json::<ProviderOAuthStartInfo>()?)
    }

    pub fn complete_provider_oauth(
        &self,
        provider_id: &str,
        method: usize,
        code: Option<String>,
    ) -> anyhow::Result<bool> {
        let url = format!("{}/provider/{}/oauth/callback", self.base_url, provider_id);
        let response = self
            .client
            .post(&url)
            .timeout(AUTH_FLOW_TIMEOUT)
            .json(&ProviderOAuthCallbackRequest { method, code })
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to complete provider auth for `{}`: {} - {}",
                provider_id,
                status,
                text
            );
        }

        Ok(response.json::<bool>()?)
    }

    pub fn set_provider_api_key(&self, provider_id: &str, key: String) -> anyhow::Result<bool> {
        let url = format!("{}/auth/{}", self.base_url, provider_id);
        let response = self
            .client
            .put(&url)
            .json(&ApiAuthWriteRequest {
                auth_type: "api".to_string(),
                key,
            })
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to set auth for `{}`: {} - {}",
                provider_id,
                status,
                text
            );
        }

        Ok(response
            .json::<serde_json::Value>()?
            .get("success")
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }

    pub fn delete_provider_auth(&self, provider_id: &str) -> anyhow::Result<bool> {
        let url = format!("{}/auth/{}", self.base_url, provider_id);
        let response = self.client.delete(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to delete auth for `{}`: {} - {}",
                provider_id,
                status,
                text
            );
        }

        Ok(response
            .json::<serde_json::Value>()?
            .get("deleted")
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }

    pub fn list_agents(&self) -> anyhow::Result<Vec<AgentInfo>> {
        let url = format!("{}/agent", self.base_url);

        let response = self.aux_client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to list agents: {} - {}", status, text);
        }

        let agents: Vec<AgentInfo> = response.json()?;
        Ok(agents)
    }

    pub fn list_skills(&self) -> anyhow::Result<Vec<SkillSummary>> {
        let url = format!("{}/skill", self.base_url);
        let response = self.aux_client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to list skills: {} - {}", status, text);
        }

        Ok(response.json::<Vec<SkillSummary>>()?)
    }

    pub fn list_permissions(&self) -> anyhow::Result<Vec<PermissionRequestInfo>> {
        let url = format!("{}/permission", self.base_url);
        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to list permissions: {} - {}", status, text);
        }

        Ok(response.json::<Vec<PermissionRequestInfo>>()?)
    }

    pub fn list_session_permissions(
        &self,
        session_id: &str,
    ) -> anyhow::Result<Vec<PermissionRequestInfo>> {
        let url = format!("{}/session/{}/permission", self.base_url, session_id);
        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to list session permissions: {} - {}", status, text);
        }

        Ok(response.json::<Vec<PermissionRequestInfo>>()?)
    }

    pub fn reply_permission(
        &self,
        request_id: &str,
        reply: &str,
        message: Option<String>,
    ) -> anyhow::Result<PermissionReplyResult> {
        let url = format!("{}/permission/{}/reply", self.base_url, request_id);
        let response = self
            .client
            .post(&url)
            .json(&PermissionReplyRequest {
                reply: reply.to_string(),
                message,
            })
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to reply to permission request `{}`: {} - {}",
                request_id,
                status,
                text
            );
        }

        Ok(response.json::<PermissionReplyResult>()?)
    }

    pub fn list_questions(&self, session_id: &str) -> anyhow::Result<Vec<QuestionInfo>> {
        let url = format!("{}/session/{}/question", self.base_url, session_id);
        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to list questions: {} - {}", status, text);
        }

        Ok(response.json::<Vec<QuestionInfo>>()?)
    }

    pub fn reply_question(
        &self,
        session_id: &str,
        request_id: &str,
        answers: Vec<Vec<String>>,
    ) -> anyhow::Result<bool> {
        let url = format!(
            "{}/session/{}/question/{}/reply",
            self.base_url, session_id, request_id
        );
        let response = self
            .client
            .post(&url)
            .json(&ReplyQuestionRequest { answers })
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to reply to question request `{}`: {} - {}",
                request_id,
                status,
                text
            );
        }

        Ok(response.json::<bool>()?)
    }

    pub fn reject_question(&self, session_id: &str, request_id: &str) -> anyhow::Result<bool> {
        let url = format!(
            "{}/session/{}/question/{}/reject",
            self.base_url, session_id, request_id
        );
        let response = self.client.post(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to reject question request `{}`: {} - {}",
                request_id,
                status,
                text
            );
        }

        Ok(response.json::<bool>()?)
    }

    pub fn get_mcp_status(&self) -> anyhow::Result<Vec<McpStatusInfo>> {
        let url = format!("{}/mcp", self.base_url);

        let response = self.aux_client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to fetch MCP status: {} - {}", status, text);
        }

        let mut servers: Vec<McpStatusInfo> = response
            .json::<HashMap<String, McpStatusInfo>>()?
            .into_values()
            .collect();
        servers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(servers)
    }

    pub fn start_mcp_auth(&self, name: &str) -> anyhow::Result<McpAuthStartInfo> {
        let url = format!("{}/mcp/{}/auth", self.base_url, name);
        let response = self.client.post(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to start MCP auth `{}`: {} - {}", name, status, text);
        }
        Ok(response.json::<McpAuthStartInfo>()?)
    }

    pub fn authenticate_mcp(&self, name: &str) -> anyhow::Result<McpStatusInfo> {
        let url = format!("{}/mcp/{}/auth/authenticate", self.base_url, name);
        let response = self.client.post(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to authenticate MCP `{}`: {} - {}",
                name,
                status,
                text
            );
        }
        Ok(response.json::<McpStatusInfo>()?)
    }

    pub fn remove_mcp_auth(&self, name: &str) -> anyhow::Result<bool> {
        let url = format!("{}/mcp/{}/auth", self.base_url, name);
        let response = self.client.delete(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to remove MCP auth `{}`: {} - {}",
                name,
                status,
                text
            );
        }
        let value = response.json::<serde_json::Value>()?;
        Ok(value
            .get("success")
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }

    pub fn connect_mcp(&self, name: &str) -> anyhow::Result<bool> {
        let url = format!("{}/mcp/{}/connect", self.base_url, name);
        let response = self.client.post(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to connect MCP `{}`: {} - {}", name, status, text);
        }
        Ok(response.json::<bool>().unwrap_or(true))
    }

    pub fn disconnect_mcp(&self, name: &str) -> anyhow::Result<bool> {
        let url = format!("{}/mcp/{}/disconnect", self.base_url, name);
        let response = self.client.post(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to disconnect MCP `{}`: {} - {}", name, status, text);
        }
        Ok(response.json::<bool>().unwrap_or(true))
    }

    pub fn get_messages(&self, session_id: &str) -> anyhow::Result<Vec<MessageInfo>> {
        Ok(self.get_messages_with_size(session_id)?.0)
    }

    /// Fetch messages and report the serialized response byte size for the
    /// FEAT-102 sync-bytes dimension.
    pub fn get_messages_with_size(
        &self,
        session_id: &str,
    ) -> anyhow::Result<(Vec<MessageInfo>, usize)> {
        let url = format!("{}/session/{}/message", self.base_url, session_id);

        let response = self.client.get(&url).send()?;

        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get messages: {} - {}", status, text);
        }

        let body = response.bytes()?;
        let bytes = body.len();
        let messages: Vec<MessageInfo> = serde_json::from_slice(&body)?;
        Ok((messages, bytes))
    }

    /// Fetch one bounded transcript page (FEAT-101).
    pub fn get_message_page_with_size(
        &self,
        session_id: &str,
        limit: usize,
        before: Option<&str>,
        after: Option<&str>,
        around: Option<&str>,
    ) -> anyhow::Result<(MessagePageResponse, usize)> {
        let url = format!("{}/session/{}/messages", self.base_url, session_id);
        let mut params: Vec<(&str, String)> = vec![("limit", limit.to_string())];
        if let Some(before) = before {
            params.push(("before", before.to_string()));
        }
        if let Some(after) = after {
            params.push(("after", after.to_string()));
        }
        if let Some(around) = around {
            params.push(("around", around.to_string()));
        }
        let response = self.client.get(&url).query(&params).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get message page: {} - {}", status, text);
        }
        let body = response.bytes()?;
        let bytes = body.len();
        let page: MessagePageResponse = serde_json::from_slice(&body)?;
        Ok((page, bytes))
    }

    /// Fetch the lightweight user-prompt timeline for timeline jumps.
    pub fn get_message_timeline_with_size(
        &self,
        session_id: &str,
    ) -> anyhow::Result<(Vec<TimelinePromptInfo>, usize)> {
        let url = format!("{}/session/{}/timeline", self.base_url, session_id);
        let response = self.client.get(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get session timeline: {} - {}", status, text);
        }
        let body = response.bytes()?;
        let bytes = body.len();
        let entries: Vec<TimelinePromptInfo> = serde_json::from_slice(&body)?;
        Ok((entries, bytes))
    }

    pub fn get_lsp_servers(&self) -> anyhow::Result<Vec<LspServerStatusInfo>> {
        let url = format!("{}/lsp", self.base_url);
        let response = self.aux_client.get(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get LSP status: {} - {}", status, text);
        }
        let status = response.json::<LspStatusResponse>()?;
        Ok(status.servers)
    }

    pub fn get_formatters(&self) -> anyhow::Result<Vec<String>> {
        let url = format!("{}/formatter", self.base_url);
        let response = self.aux_client.get(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!("Failed to get formatter status: {} - {}", status, text);
        }
        let status = response.json::<FormatterStatusResponse>()?;
        Ok(status.formatters)
    }

    pub fn share_session(&self, session_id: &str) -> anyhow::Result<ShareResponse> {
        let url = format!("{}/session/{}/share", self.base_url, session_id);
        let response = self.client.post(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to share session `{}`: {} - {}",
                session_id,
                status,
                text
            );
        }
        Ok(response.json::<ShareResponse>()?)
    }

    pub fn unshare_session(&self, session_id: &str) -> anyhow::Result<bool> {
        let url = format!("{}/session/{}/share", self.base_url, session_id);
        let response = self.client.delete(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to unshare session `{}`: {} - {}",
                session_id,
                status,
                text
            );
        }
        let value = response.json::<serde_json::Value>()?;
        Ok(value
            .get("success")
            .and_then(|v| v.as_bool())
            .unwrap_or(true))
    }

    pub fn compact_session(&self, session_id: &str) -> anyhow::Result<CompactResponse> {
        let url = format!("{}/session/{}/compaction", self.base_url, session_id);
        let response = self.client.post(&url).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to compact session `{}`: {} - {}",
                session_id,
                status,
                text
            );
        }
        Ok(response.json::<CompactResponse>()?)
    }

    /// Explicit fork boundary, mirroring vanilla's `{type:"through"}` and
    /// `{type:"before", messageID}` requests. `FullSession` carries every
    /// message through the end; `Before` keeps messages strictly before the
    /// given message (excluding it), matching the backend `Option<message_id>`
    /// semantics.
    pub fn fork_session(
        &self,
        session_id: &str,
        boundary: ForkBoundary,
    ) -> anyhow::Result<SessionInfo> {
        let url = format!("{}/session/{}/fork", self.base_url, session_id);
        let body = match boundary {
            ForkBoundary::FullSession => serde_json::json!({ "type": "through" }),
            ForkBoundary::Before(message_id) => {
                serde_json::json!({ "type": "before", "message_id": message_id })
            }
        };
        let response = self.client.post(&url).json(&body).send()?;
        if !response.status().is_success() {
            let status = response.status();
            let text = response.text().unwrap_or_default();
            anyhow::bail!(
                "Failed to fork session `{}`: {} - {}",
                session_id,
                status,
                text
            );
        }
        Ok(response.json::<SessionInfo>()?)
    }

    pub fn set_current_session(&self, session: SessionInfo) {
        let mut current = futures::executor::block_on(self.current_session.write());
        *current = Some(session);
    }

    pub fn get_current_session(&self) -> Option<SessionInfo> {
        let current = futures::executor::block_on(self.current_session.read());
        current.clone()
    }
}
