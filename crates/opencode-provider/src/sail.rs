//! Sail Research provider.
//!
//! Most Sail models use the OpenAI-compatible synchronous Chat Completions
//! path. Sail's flex-only models (currently `Qwen/Qwen3.6-35B-A3B`) cannot be
//! used there: Sail permits `service_tier: "flex"` only on background
//! Responses (`POST /v1/responses` with `background: true`) or Batch work.
//! This provider keeps Chat Completions for normal models and serves flex-only
//! models by submitting a background Responses job, polling it to completion,
//! and replaying the result as ORT's normal stream events.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;

use crate::message::{
    ChatRequest, ChatResponse, Choice, Content, Message, Role, ToolDefinition, Usage,
};
use crate::openai::OpenAIProvider;
use crate::provider::{ModelInfo, Provider, ProviderError};
use crate::responses::{
    finish_reason_label, usage_to_stream_usage, GenerateOptions, OpenAIResponsesConfig,
    OpenAIResponsesLanguageModel, ResponsesGenerateResult, ResponsesProviderOptions, ServiceTier,
};
use crate::stream::{StreamEvent, StreamResult};
use crate::tools::InputTool;

/// Sail models whose only service tier is `flex`. They cannot run through the
/// synchronous Chat Completions path.
pub const SAIL_FLEX_ONLY_MODELS: &[&str] = &["Qwen/Qwen3.6-35B-A3B"];

const DEFAULT_BACKGROUND_TIMEOUT_MS: u64 = 240_000;

pub struct SailProvider {
    inner: OpenAIProvider,
    api_key: String,
    base_url: String,
    client: reqwest::Client,
}

impl SailProvider {
    pub fn new(api_key: impl Into<String>, base_url: impl Into<String>) -> Self {
        let api_key = api_key.into();
        let base_url = base_url.into();
        let inner = OpenAIProvider::openai_compatible(base_url.clone(), api_key.clone());
        Self {
            inner,
            api_key,
            base_url,
            client: reqwest::Client::new(),
        }
    }

    pub fn is_flex_only_model(model: &str) -> bool {
        SAIL_FLEX_ONLY_MODELS
            .iter()
            .any(|id| id.eq_ignore_ascii_case(model.trim()))
    }

    fn background_timeout() -> Duration {
        let ms = std::env::var("OPENCODE_SAIL_BACKGROUND_TIMEOUT_MS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_BACKGROUND_TIMEOUT_MS);
        Duration::from_millis(ms)
    }

    fn responses_model(
        &self,
        model_id: &str,
        request: &ChatRequest,
    ) -> OpenAIResponsesLanguageModel {
        let base_url = self.base_url.trim_end_matches('/').to_string();
        let mut headers = HashMap::from([(
            "Authorization".to_string(),
            format!("Bearer {}", self.api_key),
        )]);
        if let Some(extra) = request
            .provider_options
            .as_ref()
            .and_then(|options| options.get("headers"))
            .and_then(|value| value.as_object())
        {
            for (name, value) in extra {
                if let Some(value) = value.as_str() {
                    headers.insert(name.clone(), value.to_string());
                }
            }
        }
        let client = self.client.clone();

        OpenAIResponsesLanguageModel::new(
            model_id.to_string(),
            OpenAIResponsesConfig {
                provider: "sail".to_string(),
                url: Arc::new(move |path, _model| format!("{base_url}{path}")),
                headers: Arc::new(move || headers.clone()),
                client: Some(client),
                file_id_prefixes: None,
                generate_id: None,
                metadata_extractor: None,
            },
        )
    }

    fn generate_options(&self, request: &ChatRequest) -> GenerateOptions {
        let mut prompt = request.messages.clone();
        if let Some(system) = &request.system {
            let has_system = prompt
                .iter()
                .any(|message| matches!(message.role, Role::System));
            if !has_system {
                prompt.insert(0, Message::system(system.clone()));
            }
        }
        sanitize_prompt_for_responses(&mut prompt);

        let tools = request
            .tools
            .as_ref()
            .filter(|tools| !tools.is_empty())
            .map(|tools| tools.iter().map(tool_to_input_tool).collect::<Vec<_>>());

        // Sail's Qwen model accepts `none` and `medium`; any other UI variant
        // falls back to the server default rather than sending an invalid value.
        let reasoning_effort = match request
            .variant
            .as_deref()
            .map(|variant| variant.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("none") => Some("none".to_string()),
            Some("medium") => Some("medium".to_string()),
            _ => None,
        };

        let provider_options = ResponsesProviderOptions {
            service_tier: Some(ServiceTier::Flex),
            store: Some(true),
            reasoning_effort,
            ..Default::default()
        };

        GenerateOptions {
            prompt,
            tools,
            tool_choice: None,
            max_output_tokens: request.max_tokens,
            temperature: request.temperature,
            top_p: request.top_p,
            top_k: None,
            seed: None,
            presence_penalty: None,
            frequency_penalty: None,
            stop_sequences: None,
            provider_options: Some(provider_options),
            response_format: None,
        }
    }
}

fn sanitize_prompt_for_responses(prompt: &mut [Message]) {
    for message in prompt.iter_mut() {
        let Content::Parts(parts) = &mut message.content else {
            continue;
        };
        let mut sanitized = Vec::with_capacity(parts.len());
        for mut part in parts.drain(..) {
            if part.content_type == "file" {
                let mime = part
                    .media_type
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let url = part
                    .image_url
                    .as_ref()
                    .map(|image| image.url.as_str())
                    .unwrap_or_default();
                if mime.starts_with("image/") || url.starts_with("data:image/") {
                    // Sail Responses accepts images as input_image; the shared
                    // converter reads the "image_url" content type.
                    part.content_type = "image_url".to_string();
                    sanitized.push(part);
                } else if mime == "application/pdf" || url.starts_with("data:application/pdf") {
                    sanitized.push(part);
                }
                // Other file parts (e.g. text/plain @file attachments) are
                // already inlined as text by the session; Sail rejects them as
                // input_file, and Chat Completions ignores them too.
            } else {
                sanitized.push(part);
            }
        }
        *parts = sanitized;
    }
}

fn tool_to_input_tool(tool: &ToolDefinition) -> InputTool {
    InputTool::Function {
        name: tool.name.clone(),
        description: tool.description.clone(),
        input_schema: tool.parameters.clone(),
    }
}

#[async_trait]
impl Provider for SailProvider {
    fn id(&self) -> &str {
        "sail"
    }

    fn name(&self) -> &str {
        "Sail Research"
    }

    fn models(&self) -> Vec<ModelInfo> {
        self.inner.models()
    }

    fn get_model(&self, id: &str) -> Option<&ModelInfo> {
        self.inner.get_model(id)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, ProviderError> {
        if !Self::is_flex_only_model(&request.model) {
            return Provider::chat(&self.inner, request).await;
        }

        let model_id = request.model.clone();
        let responses_model = self.responses_model(&model_id, &request);
        let options = self.generate_options(&request);
        let result = responses_model
            .do_background(options, Self::background_timeout())
            .await?;
        Ok(chat_response_from_result(&model_id, result))
    }

    async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
        if !Self::is_flex_only_model(&request.model) {
            return Provider::chat_stream(&self.inner, request).await;
        }

        let model_id = request.model.clone();
        let responses_model = self.responses_model(&model_id, &request);
        let options = self.generate_options(&request);
        let timeout = Self::background_timeout();

        let response = async move {
            match responses_model.do_background(options, timeout).await {
                Ok(result) => stream_events_from_result(&result)
                    .into_iter()
                    .map(Ok)
                    .collect::<Vec<_>>(),
                Err(error) => vec![Err(error)],
            }
        };

        let stream =
            futures::stream::once(response).flat_map(|events| futures::stream::iter(events));
        Ok(Box::pin(stream))
    }
}

fn chat_response_from_result(model_id: &str, result: ResponsesGenerateResult) -> ChatResponse {
    let usage = Usage {
        prompt_tokens: result.usage.input_tokens,
        completion_tokens: result.usage.output_tokens,
        total_tokens: result
            .usage
            .input_tokens
            .saturating_add(result.usage.output_tokens),
        cache_read_input_tokens: result
            .usage
            .input_tokens_details
            .as_ref()
            .and_then(|details| details.cached_tokens),
        cache_creation_input_tokens: None,
    };

    ChatResponse {
        id: result
            .metadata
            .response_id
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        model: result
            .metadata
            .model_id
            .unwrap_or_else(|| model_id.to_string()),
        choices: vec![Choice {
            index: 0,
            message: result.message,
            finish_reason: Some(finish_reason_label(result.finish_reason).to_string()),
        }],
        usage: Some(usage),
    }
}

fn stream_events_from_result(result: &ResponsesGenerateResult) -> Vec<StreamEvent> {
    let mut events = vec![StreamEvent::Start, StreamEvent::StartStep];

    match &result.message.content {
        Content::Text(text) => {
            if !text.is_empty() {
                events.push(StreamEvent::TextStart);
                events.push(StreamEvent::TextDelta(text.clone()));
                events.push(StreamEvent::TextEnd);
            }
        }
        Content::Parts(parts) => {
            for (index, part) in parts.iter().enumerate() {
                match part.content_type.as_str() {
                    "reasoning" => {
                        let id = part
                            .provider_options
                            .as_ref()
                            .and_then(|options| options.get("itemId"))
                            .and_then(|value| value.as_str())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| format!("reasoning_{index}"));
                        events.push(StreamEvent::ReasoningStart { id: id.clone() });
                        if let Some(text) = &part.text {
                            if !text.is_empty() {
                                events.push(StreamEvent::ReasoningDelta {
                                    id: id.clone(),
                                    text: text.clone(),
                                });
                            }
                        }
                        events.push(StreamEvent::ReasoningEnd { id });
                    }
                    "text" => {
                        if let Some(text) = &part.text {
                            if !text.is_empty() {
                                events.push(StreamEvent::TextStart);
                                events.push(StreamEvent::TextDelta(text.clone()));
                                events.push(StreamEvent::TextEnd);
                            }
                        }
                    }
                    "tool_use" => {
                        if let Some(tool_use) = &part.tool_use {
                            let arguments = serde_json::to_string(&tool_use.input)
                                .unwrap_or_else(|_| "{}".to_string());
                            events.push(StreamEvent::ToolCallStart {
                                id: tool_use.id.clone(),
                                name: tool_use.name.clone(),
                            });
                            events.push(StreamEvent::ToolCallDelta {
                                id: tool_use.id.clone(),
                                input: arguments,
                            });
                            events.push(StreamEvent::ToolCallEnd {
                                id: tool_use.id.clone(),
                                name: tool_use.name.clone(),
                                input: tool_use.input.clone(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    events.push(StreamEvent::FinishStep {
        finish_reason: Some(finish_reason_label(result.finish_reason).to_string()),
        usage: usage_to_stream_usage(&result.usage),
        provider_metadata: Some(serde_json::json!({
            "response_id": result.metadata.response_id.as_deref(),
            "service_tier": result.metadata.service_tier.as_deref(),
        })),
    });
    events.push(StreamEvent::Finish);
    events.push(StreamEvent::Done);
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ContentPart, ToolUse};
    use crate::responses::{FinishReason, ResponseMetadata, ResponsesUsage};
    use serde_json::json;

    fn provider() -> SailProvider {
        SailProvider::new("test-key", "https://api.sailresearch.com/v1")
    }

    #[test]
    fn flex_only_model_detection() {
        assert!(SailProvider::is_flex_only_model("Qwen/Qwen3.6-35B-A3B"));
        assert!(!SailProvider::is_flex_only_model("zai-org/GLM-5.3"));
        assert!(!SailProvider::is_flex_only_model(
            "deepseek-ai/DeepSeek-V4.1-Flash-1017"
        ));
    }

    fn test_request(variant: Option<&str>) -> ChatRequest {
        ChatRequest {
            model: "Qwen/Qwen3.6-35B-A3B".to_string(),
            messages: vec![Message::user("hi")],
            max_tokens: Some(321),
            temperature: Some(0.2),
            top_p: Some(0.8),
            system: Some("be terse".to_string()),
            tools: Some(vec![ToolDefinition {
                name: "read".to_string(),
                description: Some("Read a file".to_string()),
                parameters: json!({"type": "object"}),
            }]),
            stream: Some(true),
            provider_options: None,
            variant: variant.map(ToString::to_string),
        }
    }

    #[test]
    fn generate_options_map_flex_tools_and_variant() {
        let request = test_request(Some("none"));
        let options = provider().generate_options(&request);

        assert!(matches!(options.prompt[0].role, Role::System));
        assert_eq!(options.max_output_tokens, Some(321));
        let tools = options.tools.as_ref().expect("tools are forwarded");
        assert!(matches!(
            &tools[0],
            InputTool::Function { name, .. } if name == "read"
        ));
        let provider_options = options.provider_options.as_ref().expect("options");
        assert_eq!(provider_options.service_tier, Some(ServiceTier::Flex));
        assert_eq!(provider_options.store, Some(true));
        assert_eq!(provider_options.reasoning_effort.as_deref(), Some("none"));
    }

    #[test]
    fn file_parts_are_sanitized_for_sail_responses() {
        let mut request = test_request(None);
        request.messages[0].content = Content::Parts(vec![
            ContentPart {
                content_type: "text".to_string(),
                text: Some("look at @file".to_string()),
                ..Default::default()
            },
            ContentPart {
                content_type: "file".to_string(),
                image_url: Some(crate::message::ImageUrl {
                    url: "file:///workspace/src/database.c".to_string(),
                }),
                filename: Some("src/database.c".to_string()),
                media_type: Some("text/plain".to_string()),
                ..Default::default()
            },
            ContentPart {
                content_type: "file".to_string(),
                image_url: Some(crate::message::ImageUrl {
                    url: "data:image/png;base64,AAAA".to_string(),
                }),
                filename: Some("screen.png".to_string()),
                media_type: Some("image/png".to_string()),
                ..Default::default()
            },
            ContentPart {
                content_type: "file".to_string(),
                image_url: Some(crate::message::ImageUrl {
                    url: "data:application/pdf;base64,JVBERi0=".to_string(),
                }),
                filename: Some("doc.pdf".to_string()),
                media_type: Some("application/pdf".to_string()),
                ..Default::default()
            },
        ]);

        let options = provider().generate_options(&request);
        let user_message = options
            .prompt
            .iter()
            .find(|message| matches!(message.role, Role::User))
            .expect("user message");
        let Content::Parts(parts) = &user_message.content else {
            panic!("expected content parts");
        };
        assert_eq!(parts.len(), 3, "text/plain file part is dropped");
        assert_eq!(parts[0].content_type, "text");
        assert_eq!(parts[1].content_type, "image_url");
        assert_eq!(parts[2].content_type, "file");
    }

    #[test]
    fn unsupported_variant_falls_back_to_server_default() {
        let options = provider().generate_options(&test_request(Some("high")));
        let provider_options = options.provider_options.as_ref().expect("options");
        assert_eq!(provider_options.reasoning_effort, None);
    }

    #[tokio::test]
    async fn background_args_use_flex_tier_tools_and_poll_request() {
        let request = test_request(Some("medium"));
        let provider = provider();
        let options = provider.generate_options(&request);
        let model = provider.responses_model("Qwen/Qwen3.6-35B-A3B", &request);
        let mut prepared = model.get_args(&options).await.expect("args");
        crate::responses::apply_background_options(&mut prepared.body, &options)
            .expect("background options");

        assert_eq!(prepared.body["background"], json!(true));
        assert_eq!(prepared.body["service_tier"], json!("flex"));
        assert_eq!(prepared.body["store"], json!(true));
        assert_eq!(prepared.body["reasoning"], json!({"effort": "medium"}));
        assert_eq!(prepared.body["max_output_tokens"], json!(321));
        assert_eq!(prepared.body["tools"][0]["name"], json!("read"));
        assert_eq!(
            prepared.body["tools"][0]["parameters"],
            json!({"type": "object"})
        );
        assert_eq!(prepared.body["input"][0]["role"], json!("system"));
        assert_eq!(prepared.body["input"][1]["role"], json!("user"));
    }

    fn sample_result() -> ResponsesGenerateResult {
        let usage: ResponsesUsage = serde_json::from_value(json!({
            "input_tokens": 10,
            "input_tokens_details": {"cached_tokens": 3},
            "output_tokens": 5,
            "output_tokens_details": {"reasoning_tokens": 2}
        }))
        .expect("usage");
        ResponsesGenerateResult {
            message: Message {
                role: Role::Assistant,
                content: Content::Parts(vec![
                    ContentPart {
                        content_type: "reasoning".to_string(),
                        text: Some("thinking".to_string()),
                        provider_options: Some(HashMap::from([(
                            "itemId".to_string(),
                            json!("reasoning_1"),
                        )])),
                        ..Default::default()
                    },
                    ContentPart {
                        content_type: "text".to_string(),
                        text: Some("hello".to_string()),
                        ..Default::default()
                    },
                    ContentPart {
                        content_type: "tool_use".to_string(),
                        tool_use: Some(ToolUse {
                            id: "call_1".to_string(),
                            name: "read".to_string(),
                            input: json!({"file_path": "a.c"}),
                        }),
                        ..Default::default()
                    },
                ]),
                cache_control: None,
                provider_options: None,
            },
            finish_reason: FinishReason::ToolCalls,
            usage,
            metadata: ResponseMetadata {
                response_id: Some("resp_1".to_string()),
                model_id: Some("Qwen/Qwen3.6-35B-A3B".to_string()),
                timestamp: None,
                service_tier: Some("flex".to_string()),
                logprobs: None,
            },
            warnings: vec![],
        }
    }

    #[test]
    fn response_events_cover_reasoning_text_and_tool_calls() {
        let result = sample_result();
        let events = stream_events_from_result(&result);

        assert!(matches!(events[0], StreamEvent::Start));
        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::ReasoningDelta { id, text }
                if id == "reasoning_1" && text == "thinking"
        )));
        assert!(events
            .iter()
            .any(|event| matches!(event, StreamEvent::TextDelta(text) if text == "hello")));
        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::ToolCallStart { id, name } if id == "call_1" && name == "read"
        )));
        let tool_end = events
            .iter()
            .find_map(|event| match event {
                StreamEvent::ToolCallEnd { id, name, input } => {
                    Some((id.clone(), name.clone(), input.clone()))
                }
                _ => None,
            })
            .expect("tool call end");
        assert_eq!(
            tool_end,
            (
                "call_1".to_string(),
                "read".to_string(),
                json!({"file_path": "a.c"}),
            )
        );
        assert!(events.iter().any(|event| matches!(
            event,
            StreamEvent::FinishStep { finish_reason, usage, .. }
                if finish_reason.as_deref() == Some("tool-calls")
                    && usage.prompt_tokens == 10
                    && usage.completion_tokens == 5
        )));
        assert!(matches!(events.last(), Some(StreamEvent::Done)));
    }

    #[test]
    fn chat_response_preserves_usage_and_finish_reason() {
        let response = chat_response_from_result("Qwen/Qwen3.6-35B-A3B", sample_result());
        assert_eq!(response.id, "resp_1");
        assert_eq!(
            response.choices[0].finish_reason.as_deref(),
            Some("tool-calls")
        );
        let usage = response.usage.expect("usage");
        assert_eq!(usage.prompt_tokens, 10);
        assert_eq!(usage.completion_tokens, 5);
        assert_eq!(usage.cache_read_input_tokens, Some(3));
    }
}
