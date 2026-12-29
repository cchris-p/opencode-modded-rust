use futures::stream::{self, BoxStream};
use futures::StreamExt;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::{AgentInfo, Conversation, ToolCall};
use opencode_permission::{evaluate as evaluate_permission, PermissionAction, PermissionRuleset};
use opencode_plugin::{HookContext, HookEvent};
use opencode_provider::{ChatRequest, Provider, ProviderRegistry, StreamEvent, ToolDefinition};
use opencode_tool::{PermissionRequest, ToolContext, ToolError, ToolRegistry};

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("Provider error: {0}")]
    ProviderError(String),

    #[error("Tool error: {0}")]
    ToolError(String),

    #[error("Max steps exceeded")]
    MaxStepsExceeded,

    #[error("No provider available")]
    NoProvider,

    #[error("Provider '{provider_id}' is not available for model '{model_id}'. {hint}")]
    ProviderUnavailable {
        provider_id: String,
        model_id: String,
        hint: String,
    },

    #[error("Invalid response")]
    InvalidResponse,
}

pub struct AgentExecutor {
    agent: AgentInfo,
    conversation: Conversation,
    providers: Arc<ProviderRegistry>,
    tools: Arc<ToolRegistry>,
    disabled_tools: HashSet<String>,
    subsessions: Arc<Mutex<HashMap<String, SubsessionState>>>,
    max_steps: u32,
    ask_callback: opencode_tool::AskCallback,
    session_id: String,
    /// Optional failover provider (FEAT-110). When set, `get_provider` returns
    /// this instead of resolving the registry entry, so a direct CLI run uses
    /// the same ordered fallback chain as the server prompt path.
    provider_override: Option<Arc<dyn Provider>>,
}

#[derive(Debug, Clone)]
struct SubsessionState {
    agent: AgentInfo,
    conversation: Conversation,
    disabled_tools: HashSet<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersistedSubsessionState {
    pub agent: AgentInfo,
    pub conversation: Conversation,
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}

impl AgentExecutor {
    pub fn new(
        agent: AgentInfo,
        providers: Arc<ProviderRegistry>,
        tools: Arc<ToolRegistry>,
    ) -> Self {
        let max_steps = agent.max_steps.unwrap_or(100);
        let conversation = Conversation::new();
        let ask_callback = noninteractive_permission_callback(agent.permission.clone());

        Self {
            agent,
            conversation,
            providers,
            tools,
            disabled_tools: HashSet::new(),
            subsessions: Arc::new(Mutex::new(HashMap::new())),
            max_steps,
            ask_callback,
            session_id: uuid::Uuid::new_v4().to_string(),
            provider_override: None,
        }
    }

    /// Use the owning session id for provider request headers. OpenCode Go
    /// requires a stable conversation id and rejects requests without it.
    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    /// Stable conversation id used for provider session headers.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Install a failover provider for this executor (FEAT-110).
    pub fn with_provider_override(mut self, provider: Arc<dyn Provider>) -> Self {
        self.provider_override = Some(provider);
        self
    }

    pub fn with_system_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.conversation = Conversation::with_system_prompt(prompt);
        self
    }

    pub fn with_disabled_tools<I>(mut self, tools: I) -> Self
    where
        I: IntoIterator<Item = String>,
    {
        self.disabled_tools = tools.into_iter().collect();
        self
    }

    pub fn with_persisted_subsessions(
        mut self,
        states: HashMap<String, PersistedSubsessionState>,
    ) -> Self {
        let subsessions = states
            .into_iter()
            .map(|(id, state)| {
                (
                    id,
                    SubsessionState {
                        agent: state.agent,
                        conversation: state.conversation,
                        disabled_tools: state.disabled_tools.into_iter().collect(),
                    },
                )
            })
            .collect();
        self.subsessions = Arc::new(Mutex::new(subsessions));
        self
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    pub fn conversation_mut(&mut self) -> &mut Conversation {
        &mut self.conversation
    }

    pub async fn export_subsessions(&self) -> HashMap<String, PersistedSubsessionState> {
        self.subsessions
            .lock()
            .await
            .iter()
            .map(|(id, state)| {
                (
                    id.clone(),
                    PersistedSubsessionState {
                        agent: state.agent.clone(),
                        conversation: state.conversation.clone(),
                        disabled_tools: state.disabled_tools.iter().cloned().collect(),
                    },
                )
            })
            .collect()
    }

    pub async fn execute(&mut self, user_message: impl Into<String>) -> Result<String, AgentError> {
        self.conversation.add_user_message(user_message);

        // Plugin hook: session.start
        opencode_plugin::trigger(
            HookContext::new(HookEvent::SessionStart)
                .with_data("agent", serde_json::json!(&self.agent.name))
                .with_data("max_steps", serde_json::json!(self.max_steps)),
        )
        .await;

        let mut steps = 0;
        let mut final_response = String::new();

        while steps < self.max_steps {
            steps += 1;

            let provider = self.get_provider()?;
            let model_id = self.get_model_id(&provider);

            // Plugin hook: chat.system.transform — let plugins modify system prompt per step
            opencode_plugin::trigger(
                HookContext::new(HookEvent::ChatSystemTransform)
                    .with_data("agent", serde_json::json!(&self.agent.name))
                    .with_data("model_id", serde_json::json!(&model_id))
                    .with_data("step", serde_json::json!(steps)),
            )
            .await;

            let request = self.build_request(&provider, model_id).await;

            let stream = provider
                .chat_stream(request)
                .await
                .map_err(|e| AgentError::ProviderError(e.to_string()))?;

            let (response, tool_calls) = self.process_stream(stream).await?;

            if tool_calls.is_empty() {
                final_response = response;
                break;
            }

            self.conversation
                .add_assistant_message_with_tools(&response, tool_calls.clone());

            for tool_call in tool_calls {
                let result = self.execute_tool(&tool_call).await;

                let (content, is_error) = match result {
                    Ok(output) => (output, false),
                    Err(e) => (e.to_string(), true),
                };

                self.conversation.add_tool_result(
                    &tool_call.id,
                    &tool_call.name,
                    content,
                    is_error,
                );
            }
        }

        // Plugin hook: session.end
        opencode_plugin::trigger(
            HookContext::new(HookEvent::SessionEnd)
                .with_data("agent", serde_json::json!(&self.agent.name))
                .with_data("steps", serde_json::json!(steps)),
        )
        .await;

        if steps >= self.max_steps {
            return Err(AgentError::MaxStepsExceeded);
        }

        Ok(final_response)
    }

    async fn execute_subsession(
        &mut self,
        user_message: impl Into<String>,
    ) -> Result<String, AgentError> {
        self.conversation.add_user_message(user_message);

        let mut steps = 0;
        let mut final_response = String::new();

        while steps < self.max_steps {
            steps += 1;

            let provider = self.get_provider()?;
            let model_id = self.get_model_id(&provider);
            let request = self.build_request(&provider, model_id).await;

            let stream = provider
                .chat_stream(request)
                .await
                .map_err(|e| AgentError::ProviderError(e.to_string()))?;

            let (response, tool_calls) = self.process_stream(stream).await?;

            if tool_calls.is_empty() {
                final_response = response;
                break;
            }

            self.conversation
                .add_assistant_message_with_tools(&response, tool_calls.clone());

            for tool_call in tool_calls {
                let result = self.execute_tool_without_subsessions(&tool_call).await;

                let (content, is_error) = match result {
                    Ok(output) => (output, false),
                    Err(e) => (e.to_string(), true),
                };

                self.conversation.add_tool_result(
                    &tool_call.id,
                    &tool_call.name,
                    content,
                    is_error,
                );
            }
        }

        if steps >= self.max_steps {
            return Err(AgentError::MaxStepsExceeded);
        }

        Ok(final_response)
    }

    pub async fn execute_streaming(
        &mut self,
        user_message: String,
    ) -> Result<BoxStream<'static, Result<StreamEvent, AgentError>>, AgentError> {
        self.conversation.add_user_message(user_message);

        let response = self.execute_agentic_loop().await?;
        let events = if response.is_empty() {
            vec![Ok(StreamEvent::Done)]
        } else {
            vec![Ok(StreamEvent::TextDelta(response)), Ok(StreamEvent::Done)]
        };

        Ok(stream::iter(events).boxed())
    }

    async fn execute_agentic_loop(&mut self) -> Result<String, AgentError> {
        let mut steps = 0;
        let mut final_response = String::new();

        while steps < self.max_steps {
            steps += 1;

            let provider = self.get_provider()?;
            let model_id = self.get_model_id(&provider);
            let request = self.build_request(&provider, model_id).await;

            let stream = provider
                .chat_stream(request)
                .await
                .map_err(|e| AgentError::ProviderError(e.to_string()))?;

            let (response, tool_calls) = self.process_stream(stream).await?;

            if tool_calls.is_empty() {
                final_response = response;
                break;
            }

            self.conversation
                .add_assistant_message_with_tools(&response, tool_calls.clone());

            for tool_call in tool_calls {
                let result = self.execute_tool(&tool_call).await;

                let (content, is_error) = match result {
                    Ok(output) => (output, false),
                    Err(e) => (e.to_string(), true),
                };

                self.conversation.add_tool_result(
                    &tool_call.id,
                    &tool_call.name,
                    content,
                    is_error,
                );
            }
        }

        if steps >= self.max_steps {
            return Err(AgentError::MaxStepsExceeded);
        }

        Ok(final_response)
    }

    async fn build_request(&self, provider: &Arc<dyn Provider>, model_id: String) -> ChatRequest {
        let mut request =
            ChatRequest::new(model_id.clone(), self.conversation.to_provider_messages());

        if let Some(max_tokens) = self.agent.max_tokens {
            request = request.with_max_tokens(max_tokens);
        }
        if let Some(temperature) = self.agent.temperature {
            request = request.with_temperature(temperature);
        }
        if let Some(top_p) = self.agent.top_p {
            request = request.with_top_p(top_p);
        }

        let supports_tools = provider
            .get_model(&model_id)
            .map(|model| model.supports_tools)
            .unwrap_or(true);
        if supports_tools {
            let tools = self.available_tool_definitions().await;
            if !tools.is_empty() {
                request = request.with_tools(tools);
            }
        }

        let provider_id = self
            .agent
            .model
            .as_ref()
            .map(|model| model.provider_id.as_str())
            .unwrap_or_default();
        let mut provider_options = HashMap::new();
        opencode_provider::inject_session_headers(
            &mut provider_options,
            provider_id,
            &self.session_id,
        );
        if !provider_options.is_empty() {
            request.provider_options = Some(provider_options);
        }

        request
    }

    async fn available_tool_definitions(&self) -> Vec<ToolDefinition> {
        let activation = self.shim_activation();
        let mut definitions: Vec<ToolDefinition> = self
            .tools
            .list_schemas()
            .await
            .into_iter()
            .filter(|schema| {
                schema.name != "invalid"
                    && !self.disabled_tools.contains(&schema.name)
                    && !matches!(
                        self.agent.tool_permission_decision(&schema.name),
                        crate::PermissionDecision::Deny
                    )
            })
            .map(|schema| ToolDefinition {
                name: schema.name,
                description: Some(schema.description),
                parameters: schema.parameters,
            })
            .collect();
        if activation.skill_schema_flatten {
            for definition in &mut definitions {
                opencode_tool::shims::flatten_tool_schema(&mut definition.parameters);
            }
            opencode_tool::shims::record_firing(opencode_tool::shims::Shim::SkillSchemaFlatten);
        }
        definitions
    }

    /// Temporary `qwen*` shim activation for this executor's resolved model.
    fn shim_activation(&self) -> opencode_tool::shims::ShimActivation {
        match self
            .current_model_string()
            .as_deref()
            .and_then(|resolved| resolved.split_once(':'))
        {
            Some((provider_id, model_id)) => {
                opencode_tool::shims::activation_for(provider_id, model_id)
            }
            None => opencode_tool::shims::activation_for("", ""),
        }
    }

    fn get_provider(&self) -> Result<Arc<dyn Provider>, AgentError> {
        if let Some(provider) = &self.provider_override {
            return Ok(provider.clone());
        }
        if let Some(ref model_ref) = self.agent.model {
            self.providers.get(&model_ref.provider_id).ok_or_else(|| {
                AgentError::ProviderUnavailable {
                    provider_id: model_ref.provider_id.clone(),
                    model_id: model_ref.model_id.clone(),
                    hint: unavailable_provider_hint(&model_ref.provider_id),
                }
            })
        } else {
            let providers = self.providers.list();
            if providers.is_empty() {
                return Err(AgentError::NoProvider);
            }
            Ok(providers.into_iter().next().unwrap())
        }
    }

    fn get_model_id(&self, provider: &Arc<dyn Provider>) -> String {
        if let Some(ref model_ref) = self.agent.model {
            model_ref.model_id.clone()
        } else {
            let models = provider.models();
            models.first().map(|m| m.id.clone()).unwrap_or_default()
        }
    }

    async fn process_stream(
        &mut self,
        mut stream: opencode_provider::StreamResult,
    ) -> Result<(String, Vec<ToolCall>), AgentError> {
        let mut content = String::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        let mut tool_args: HashMap<String, String> = HashMap::new();

        while let Some(event) = stream.next().await {
            match event {
                Ok(StreamEvent::TextDelta(text)) => {
                    content.push_str(&text);
                }
                Ok(StreamEvent::ToolCallStart { id, name }) => {
                    tool_calls.push(ToolCall {
                        id,
                        name,
                        arguments: serde_json::Value::Null,
                    });
                }
                Ok(StreamEvent::ToolCallDelta { id, input }) => {
                    tool_args.entry(id).or_default().push_str(&input);
                }
                Ok(StreamEvent::Done) => break,
                Ok(StreamEvent::Error(e)) => {
                    return Err(AgentError::ProviderError(e));
                }
                Err(e) => {
                    return Err(AgentError::ProviderError(e.to_string()));
                }
                _ => {}
            }
        }

        for tool_call in &mut tool_calls {
            if let Some(input) = tool_args.get(&tool_call.id) {
                tool_call.arguments = serde_json::from_str(input)
                    .unwrap_or_else(|_| serde_json::Value::String(input.clone()));
            }
        }

        Ok((content, tool_calls))
    }

    async fn execute_tool(&self, tool_call: &ToolCall) -> Result<String, ToolError> {
        if self.disabled_tools.contains(&tool_call.name) {
            return Err(ToolError::PermissionDenied(format!(
                "Tool '{}' is disabled for this subagent session",
                tool_call.name
            )));
        }
        self.ensure_tool_allowed(&tool_call.name)?;

        let directory = std::env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        let current_model = self.current_model_string();
        let base_ctx = ToolContext::new("default".to_string(), "default".to_string(), directory)
            .with_agent(self.agent.name.clone())
            .with_get_last_model({
                let current_model = current_model.clone();
                move |_session_id| {
                    let current_model = current_model.clone();
                    async move { Ok(current_model) }
                }
            })
            .with_ask({
                let ask_callback = self.ask_callback.clone();
                move |request| ask_callback(request)
            });
        let mut base_ctx = base_ctx;
        base_ctx.extra.insert(
            opencode_tool::shims::TOOL_CALL_REPAIR_CONTEXT_KEY.to_string(),
            serde_json::json!(self.shim_activation().tool_call_repair),
        );
        let ctx = self.with_subsession_callbacks(base_ctx);

        self.tools
            .execute(&tool_call.name, tool_call.arguments.clone(), ctx)
            .await
            .map(|r| r.output)
    }

    async fn execute_tool_without_subsessions(
        &self,
        tool_call: &ToolCall,
    ) -> Result<String, ToolError> {
        if self.disabled_tools.contains(&tool_call.name) {
            return Err(ToolError::PermissionDenied(format!(
                "Tool '{}' is disabled for this subagent session",
                tool_call.name
            )));
        }
        self.ensure_tool_allowed(&tool_call.name)?;

        let directory = std::env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();

        let current_model = self.current_model_string();
        let base_ctx = ToolContext::new("default".to_string(), "default".to_string(), directory)
            .with_agent(self.agent.name.clone())
            .with_get_last_model({
                let current_model = current_model.clone();
                move |_session_id| {
                    let current_model = current_model.clone();
                    async move { Ok(current_model) }
                }
            })
            .with_ask({
                let ask_callback = self.ask_callback.clone();
                move |request| ask_callback(request)
            });
        let mut base_ctx = base_ctx;
        base_ctx.extra.insert(
            opencode_tool::shims::TOOL_CALL_REPAIR_CONTEXT_KEY.to_string(),
            serde_json::json!(self.shim_activation().tool_call_repair),
        );
        let ctx = self.with_subsession_callbacks(base_ctx);

        self.tools
            .execute(&tool_call.name, tool_call.arguments.clone(), ctx)
            .await
            .map(|r| r.output)
    }

    fn with_subsession_callbacks(&self, ctx: ToolContext) -> ToolContext {
        let subsessions = self.subsessions.clone();
        let providers = self.providers.clone();
        let tools = self.tools.clone();
        let provider_override = self.provider_override.clone();

        ctx.with_resolve_subagent(|name| async move {
            let cwd = std::env::current_dir().unwrap_or_default();
            let registry = crate::AgentRegistry::from_project_dir(&cwd);
            let subagent = registry.resolve_subagent(&name).ok_or_else(|| {
                ToolError::ExecutionError(format!(
                    "Unknown agent type: {} is not a valid agent type",
                    name
                ))
            })?;
            Ok(opencode_tool::ResolvedSubagent {
                name: subagent.name.clone(),
                model: subagent
                    .model
                    .as_ref()
                    .map(|model| format!("{}:{}", model.provider_id, model.model_id)),
                permits_task: subagent.permits_permission("task"),
                permits_todowrite: subagent.permits_permission("todowrite"),
            })
        })
        .with_create_subsession({
            let subsessions = subsessions.clone();
            move |agent_name, _title, model, disabled_tools| {
                let subsessions = subsessions.clone();
                async move {
                    let cwd = std::env::current_dir().unwrap_or_default();
                    let registry = crate::AgentRegistry::from_project_dir(&cwd);
                    let mut agent = registry.get(&agent_name).cloned().ok_or_else(|| {
                        ToolError::InvalidArguments(format!(
                            "Unknown agent type: {} is not a valid agent type",
                            agent_name
                        ))
                    })?;

                    if let Some((provider_id, model_id)) = parse_model_string(model.as_deref()) {
                        agent = agent.with_model(model_id, provider_id);
                    }

                    let conversation = if let Some(system_prompt) = &agent.system_prompt {
                        Conversation::with_system_prompt(system_prompt.clone())
                    } else {
                        Conversation::new()
                    };

                    let session_id =
                        format!("task_{}_{}", agent_name, uuid::Uuid::new_v4().simple());
                    let mut store = subsessions.lock().await;
                    store.insert(
                        session_id.clone(),
                        SubsessionState {
                            agent,
                            conversation,
                            disabled_tools: disabled_tools.into_iter().collect(),
                        },
                    );
                    Ok(session_id)
                }
            }
        })
        .with_prompt_subsession({
            let subsessions = subsessions.clone();
            let providers = providers.clone();
            let tools = tools.clone();
            let provider_override = provider_override.clone();
            move |session_id, prompt| {
                let subsessions = subsessions.clone();
                let providers = providers.clone();
                let tools = tools.clone();
                let provider_override = provider_override.clone();
                async move {
                    let state = {
                        let store = subsessions.lock().await;
                        store.get(&session_id).cloned()
                    }
                    .ok_or_else(|| {
                        ToolError::ExecutionError(format!(
                            "Unknown subagent session: {}. Start without task_id first.",
                            session_id
                        ))
                    })?;

                    let mut executor =
                        AgentExecutor::new(state.agent, providers.clone(), tools.clone())
                            .with_disabled_tools(state.disabled_tools.iter().cloned());
                    if let Some(provider) = provider_override.clone() {
                        executor = executor.with_provider_override(provider);
                    }
                    executor.conversation = state.conversation;

                    let output = executor.execute_subsession(prompt).await.map_err(|e| {
                        ToolError::ExecutionError(format!("Subagent execution failed: {}", e))
                    })?;

                    let mut store = subsessions.lock().await;
                    if let Some(state) = store.get_mut(&session_id) {
                        state.conversation = executor.conversation.clone();
                    }

                    Ok(opencode_tool::SubsessionPromptOutcome::Completed(output))
                }
            }
        })
    }

    fn current_model_string(&self) -> Option<String> {
        if let Some(model) = self.agent.model.as_ref() {
            return Some(format!("{}:{}", model.provider_id, model.model_id));
        }

        let provider = self.get_provider().ok()?;
        let model_id = self.get_model_id(&provider);
        if model_id.is_empty() {
            return None;
        }
        Some(format!("{}:{}", provider.id(), model_id))
    }

    fn ensure_tool_allowed(&self, tool_name: &str) -> Result<(), ToolError> {
        match self.agent.tool_permission_decision(tool_name) {
            crate::PermissionDecision::Allow => Ok(()),
            crate::PermissionDecision::Ask => Err(ToolError::PermissionDenied(format!(
                "Tool '{}' requires explicit approval for agent '{}'",
                tool_name, self.agent.name
            ))),
            crate::PermissionDecision::Deny => Err(ToolError::PermissionDenied(format!(
                "Tool '{}' is denied by agent '{}' permission rules",
                tool_name, self.agent.name
            ))),
        }
    }
}

/// Fail-closed permission callback for non-interactive execution.
///
/// The TUI/server path wires an ask callback that can route `Ask` decisions to
/// the user. Non-interactive CLI runs have no user to ask, so they must still
/// evaluate path- and command-scoped rules instead of silently allowing every
/// tool request. `Allow` proceeds, `Deny` is rejected, and `Ask` fails closed.
fn noninteractive_permission_callback(ruleset: PermissionRuleset) -> opencode_tool::AskCallback {
    Arc::new(move |request: PermissionRequest| {
        let ruleset = ruleset.clone();
        Box::pin(async move {
            let patterns = if request.patterns.is_empty() {
                vec![request.permission.clone()]
            } else {
                request.patterns.clone()
            };

            let mut action = PermissionAction::Allow;
            for pattern in &patterns {
                let rule = evaluate_permission(
                    &request.permission,
                    pattern,
                    std::slice::from_ref(&ruleset),
                );
                action = strictest_permission_action(action, rule.action);
            }

            match action {
                PermissionAction::Allow => Ok(()),
                PermissionAction::Ask => Err(ToolError::PermissionDenied(format!(
                    "Tool '{}' requires approval, but this non-interactive run cannot ask; use the TUI or a server session",
                    request.permission
                ))),
                PermissionAction::Deny => Err(ToolError::PermissionDenied(format!(
                    "Tool '{}' is denied by agent permission rules",
                    request.permission
                ))),
            }
        })
    })
}

fn strictest_permission_action(
    current: PermissionAction,
    next: PermissionAction,
) -> PermissionAction {
    let rank = |action: PermissionAction| match action {
        PermissionAction::Allow => 0,
        PermissionAction::Ask => 1,
        PermissionAction::Deny => 2,
    };
    if rank(next) > rank(current) {
        next
    } else {
        current
    }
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

fn parse_model_string(raw: Option<&str>) -> Option<(String, String)> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }

    let (provider, model) = raw.split_once(':').or_else(|| raw.split_once('/'))?;

    if provider.is_empty() || model.is_empty() {
        return None;
    }

    Some((provider.to_string(), model.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opencode_permission::{PermissionAction, PermissionRule};

    fn build_executor(agent: AgentInfo) -> AgentExecutor {
        AgentExecutor::new(
            agent,
            Arc::new(ProviderRegistry::new()),
            Arc::new(ToolRegistry::new()),
        )
    }

    #[test]
    fn unavailable_sail_provider_hint_names_research_env_key() {
        let hint = unavailable_provider_hint("sail");

        assert!(hint.contains("SAIL_RESEARCH_API_KEY"));
        assert!(hint.contains("SAIL_API_KEY"));
    }

    #[tokio::test]
    async fn persisted_subsessions_roundtrip() {
        let mut conversation = Conversation::with_system_prompt("subagent prompt");
        conversation.add_user_message("inspect project");
        conversation.add_assistant_message("working on it");

        let mut persisted = HashMap::new();
        persisted.insert(
            "task_explore_1".to_string(),
            PersistedSubsessionState {
                agent: AgentInfo::explore().with_model("gpt-4.1-mini", "openai"),
                conversation: conversation.clone(),
                disabled_tools: vec!["write".to_string(), "edit".to_string()],
            },
        );

        let executor = build_executor(AgentInfo::general()).with_persisted_subsessions(persisted);
        let exported = executor.export_subsessions().await;
        let state = exported
            .get("task_explore_1")
            .expect("expected persisted subsession");

        assert_eq!(state.agent.name, "explore");
        assert_eq!(
            state.conversation.messages.len(),
            conversation.messages.len()
        );

        let mut disabled = state.disabled_tools.clone();
        disabled.sort();
        assert_eq!(disabled, vec!["edit".to_string(), "write".to_string()]);
    }

    #[test]
    fn executor_enforces_explore_allowlist() {
        let executor = build_executor(AgentInfo::explore());

        assert!(executor.ensure_tool_allowed("grep").is_ok());

        let denied = executor
            .ensure_tool_allowed("write")
            .expect_err("write should be denied for explore");
        assert!(
            matches!(denied, ToolError::PermissionDenied(_)),
            "expected permission denied, got: {denied}"
        );
    }

    #[test]
    fn executor_blocks_ask_permissions_without_user_approval() {
        let agent = AgentInfo::custom("review").with_permission(vec![PermissionRule {
            permission: "bash".to_string(),
            pattern: "*".to_string(),
            action: PermissionAction::Ask,
        }]);
        let executor = build_executor(agent);

        let denied = executor
            .ensure_tool_allowed("bash")
            .expect_err("ask should block direct execution");
        assert!(
            matches!(denied, ToolError::PermissionDenied(_)),
            "expected permission denied, got: {denied}"
        );
    }

    #[tokio::test]
    async fn executor_exposes_permission_filtered_tools() {
        let executor = AgentExecutor::new(
            AgentInfo::explore(),
            Arc::new(ProviderRegistry::new()),
            Arc::new(opencode_tool::create_default_registry().await),
        );

        let names: HashSet<String> = executor
            .available_tool_definitions()
            .await
            .into_iter()
            .map(|tool| tool.name)
            .collect();

        assert!(names.contains("read"));
        assert!(names.contains("grep"));
        assert!(!names.contains("write"));
        assert!(!names.contains("invalid"));
    }

    fn callback_with(rules: &[PermissionRule]) -> opencode_tool::AskCallback {
        noninteractive_permission_callback(opencode_permission::build_agent_ruleset(
            "review", rules,
        ))
    }

    #[tokio::test]
    async fn noninteractive_callback_denies_path_scoped_edit() {
        let callback = callback_with(&[PermissionRule {
            permission: "edit".to_string(),
            pattern: "/tmp/demo/*".to_string(),
            action: PermissionAction::Deny,
        }]);

        let result =
            callback(PermissionRequest::new("edit").with_pattern("/tmp/demo/file.ts")).await;

        assert!(
            matches!(result, Err(ToolError::PermissionDenied(_))),
            "expected path-scoped deny, got: {result:?}"
        );
    }

    #[tokio::test]
    async fn noninteractive_callback_allows_unmatched_request() {
        let callback = callback_with(&[PermissionRule {
            permission: "edit".to_string(),
            pattern: "/tmp/demo/*".to_string(),
            action: PermissionAction::Deny,
        }]);

        let result =
            callback(PermissionRequest::new("edit").with_pattern("/tmp/other/file.md")).await;

        assert!(result.is_ok(), "expected allow, got: {result:?}");
    }

    #[tokio::test]
    async fn noninteractive_callback_fails_closed_on_ask() {
        let callback = callback_with(&[PermissionRule {
            permission: "bash".to_string(),
            pattern: "*".to_string(),
            action: PermissionAction::Ask,
        }]);

        let result = callback(PermissionRequest::new("bash").with_pattern("git push")).await;

        assert!(
            matches!(result, Err(ToolError::PermissionDenied(_))),
            "ask must fail closed without a user, got: {result:?}"
        );
    }

    #[tokio::test]
    async fn noninteractive_callback_takes_strictest_pattern() {
        let callback = callback_with(&[PermissionRule {
            permission: "bash".to_string(),
            pattern: "git push*".to_string(),
            action: PermissionAction::Deny,
        }]);

        let result = callback(PermissionRequest::new("bash").with_patterns(vec![
            "git status".to_string(),
            "git push origin".to_string(),
        ]))
        .await;

        assert!(
            matches!(result, Err(ToolError::PermissionDenied(_))),
            "one denied pattern must not be auto-allowed, got: {result:?}"
        );
    }

    #[tokio::test]
    async fn executor_wires_fail_closed_callback() {
        let agent =
            AgentInfo::custom("review").with_permission(opencode_permission::build_agent_ruleset(
                "review",
                &[PermissionRule {
                    permission: "edit".to_string(),
                    pattern: "/tmp/demo/*".to_string(),
                    action: PermissionAction::Deny,
                }],
            ));
        let executor = build_executor(agent);

        let result = (executor.ask_callback)(
            PermissionRequest::new("edit").with_pattern("/tmp/demo/file.ts"),
        )
        .await;

        assert!(
            matches!(result, Err(ToolError::PermissionDenied(_))),
            "executor must enforce path-scoped rules without a host callback, got: {result:?}"
        );
    }

    #[test]
    fn missing_selected_provider_reports_model_and_auth_hint() {
        let executor =
            build_executor(AgentInfo::general().with_model("deepseek-v4-flash", "deepseek"));

        let error = match executor.get_provider() {
            Ok(_) => panic!("empty registry should not provide deepseek"),
            Err(error) => error,
        };

        let message = error.to_string();
        assert!(message.contains("Provider 'deepseek' is not available"));
        assert!(message.contains("model 'deepseek-v4-flash'"));
        assert!(message.contains("DEEPSEEK_API_KEY"));
    }
}
