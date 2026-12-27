use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::{
    ChatRequest, ChatResponse, Choice, Message, ModelInfo, Provider, ProviderError, StreamResult,
    Usage,
};

const ANTHROPIC_API_URL: &str = "https://api.anthropic.com/v1/messages";

#[derive(Debug, Clone)]
pub struct AnthropicConfig {
    pub api_key: String,
    pub base_url: Option<String>,
}

#[derive(Debug)]
pub struct AnthropicProvider {
    client: Client,
    config: AnthropicConfig,
    models: Vec<ModelInfo>,
}

impl AnthropicProvider {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_config(AnthropicConfig {
            api_key: api_key.into(),
            base_url: None,
        })
    }

    pub fn with_config(config: AnthropicConfig) -> Self {
        let models = vec![
            ModelInfo {
                id: "claude-opus-4-6".to_string(),
                name: "Claude Opus 4.6".to_string(),
                provider: "anthropic".to_string(),
                context_window: 200_000,
                max_output_tokens: 128_000,
                supports_vision: true,
                supports_tools: true,
                cost_per_million_input: 5.0,
                cost_per_million_output: 25.0,
            },
            ModelInfo {
                id: "claude-sonnet-4-20250514".to_string(),
                name: "Claude Sonnet 4".to_string(),
                provider: "anthropic".to_string(),
                context_window: 200000,
                max_output_tokens: 16000,
                supports_vision: true,
                supports_tools: true,
                cost_per_million_input: 3.0,
                cost_per_million_output: 15.0,
            },
            ModelInfo {
                id: "claude-3-5-sonnet-20241022".to_string(),
                name: "Claude 3.5 Sonnet".to_string(),
                provider: "anthropic".to_string(),
                context_window: 200000,
                max_output_tokens: 8192,
                supports_vision: true,
                supports_tools: true,
                cost_per_million_input: 3.0,
                cost_per_million_output: 15.0,
            },
            ModelInfo {
                id: "claude-3-5-haiku-20241022".to_string(),
                name: "Claude 3.5 Haiku".to_string(),
                provider: "anthropic".to_string(),
                context_window: 200000,
                max_output_tokens: 8192,
                supports_vision: true,
                supports_tools: true,
                cost_per_million_input: 1.0,
                cost_per_million_output: 5.0,
            },
            ModelInfo {
                id: "claude-3-opus-20240229".to_string(),
                name: "Claude 3 Opus".to_string(),
                provider: "anthropic".to_string(),
                context_window: 200000,
                max_output_tokens: 4096,
                supports_vision: true,
                supports_tools: true,
                cost_per_million_input: 15.0,
                cost_per_million_output: 75.0,
            },
        ];

        Self {
            client: Client::new(),
            config,
            models,
        }
    }

    fn convert_request(&self, request: ChatRequest) -> AnthropicRequest {
        let max_tokens = request.max_tokens.unwrap_or(4096);
        let mut messages = Vec::new();
        let mut system_parts: Vec<String> = Vec::new();
        let tools: Vec<AnthropicTool> = request
            .tools
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|tool| AnthropicTool {
                name: tool.name,
                description: tool.description,
                input_schema: tool.parameters,
            })
            .collect();
        let has_tools = !tools.is_empty();

        for msg in request.messages {
            match msg.role {
                crate::Role::System => {
                    if let crate::Content::Text(text) = msg.content {
                        if !text.trim().is_empty() {
                            system_parts.push(text);
                        }
                    }
                }
                role => {
                    let mut blocks: Vec<AnthropicContent> = Vec::new();
                    let mut has_tool_result = false;
                    match msg.content {
                        crate::Content::Text(text) => {
                            if !text.trim().is_empty() {
                                blocks.push(AnthropicContent::Text { text });
                            }
                        }
                        crate::Content::Parts(parts) => {
                            for p in parts {
                                match p.content_type.as_str() {
                                    // Reasoning is carried through Anthropic's
                                    // `thinking` blocks, never echoed as plain
                                    // text content (BUG-006 reasoning hygiene).
                                    "reasoning" => {}
                                    "tool_use" => {
                                        if let Some(tool_use) = p.tool_use {
                                            blocks.push(AnthropicContent::ToolUse {
                                                id: tool_use.id,
                                                name: tool_use.name,
                                                input: tool_use.input,
                                            });
                                        }
                                    }
                                    "tool_result" => {
                                        if let Some(tool_result) = p.tool_result {
                                            has_tool_result = true;
                                            blocks.push(AnthropicContent::ToolResult {
                                                tool_use_id: tool_result.tool_use_id,
                                                content: tool_result.content,
                                                is_error: tool_result.is_error,
                                            });
                                        }
                                    }
                                    _ => {
                                        if let Some(text) = p.text {
                                            if !text.trim().is_empty() {
                                                blocks.push(AnthropicContent::Text { text });
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if blocks.is_empty() {
                        continue;
                    }
                    // Anthropic requires `tool_result` blocks in a user message.
                    let role = if has_tool_result {
                        "user".to_string()
                    } else {
                        match role {
                            crate::Role::User => "user".to_string(),
                            crate::Role::Assistant => "assistant".to_string(),
                            _ => "user".to_string(),
                        }
                    };
                    messages.push(AnthropicMessage {
                        role,
                        content: blocks,
                    });
                }
            }
        }

        AnthropicRequest {
            model: request.model,
            max_tokens,
            messages,
            // Multiple system messages (stable prompt + dynamic context) are
            // concatenated; Anthropic takes one `system` value and the last
            // writer must not silently drop the stable prompt.
            system: if system_parts.is_empty() {
                None
            } else {
                Some(system_parts.join("\n\n"))
            },
            stream: request.stream,
            // Extended thinking cannot be combined with tool rounds here: the
            // provider does not round-trip Anthropic `thinking` signatures, so
            // disable thinking whenever tools are attached.
            thinking: if has_tools {
                None
            } else {
                anthropic_thinking_config(request.variant.as_deref(), max_tokens)
            },
            tools: if tools.is_empty() { None } else { Some(tools) },
        }
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn id(&self) -> &str {
        "anthropic"
    }

    fn name(&self) -> &str {
        "Anthropic"
    }

    fn models(&self) -> Vec<ModelInfo> {
        self.models.clone()
    }

    fn get_model(&self, id: &str) -> Option<&ModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, ProviderError> {
        let anthropic_request = self.convert_request(request);

        let url = self.config.base_url.as_deref().unwrap_or(ANTHROPIC_API_URL);

        let response = self
            .client
            .post(url)
            .header("x-api-key", &self.config.api_key)
            .header("anthropic-version", "2023-06-01")
            .header("anthropic-beta", "claude-code-20250219,interleaved-thinking-2025-05-14,fine-grained-tool-streaming-2025-05-14")
            .header("content-type", "application/json")
            .json(&anthropic_request)
            .send()
            .await
            .map_err(|e| ProviderError::NetworkError(e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(ProviderError::ApiError(format!("{}: {}", status, body)));
        }

        let anthropic_response: AnthropicResponse = response
            .json()
            .await
            .map_err(|e| ProviderError::ApiError(e.to_string()))?;

        Ok(convert_response(anthropic_response))
    }

    async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
        let mut anthropic_request = self.convert_request(request);
        anthropic_request.stream = Some(true);

        let url = self.config.base_url.as_deref().unwrap_or(ANTHROPIC_API_URL);

        let response = self
            .client
            .post(url)
            .header("x-api-key", &self.config.api_key)
            .header("anthropic-version", "2023-06-01")
            .header("anthropic-beta", "claude-code-20250219,interleaved-thinking-2025-05-14,fine-grained-tool-streaming-2025-05-14")
            .header("content-type", "application/json")
            .header("accept", "text/event-stream")
            .json(&anthropic_request)
            .send()
            .await
            .map_err(|e| ProviderError::NetworkError(e.to_string()))?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(ProviderError::ApiError(format!("{}: {}", status, body)));
        }

        // Use the stateful Anthropic SSE parser. The legacy stateless parser
        // dropped `thinking_delta` content and treated every `content_block_stop`
        // as end-of-stream, so a response whose first block was `thinking` ended
        // the turn with zero parts (BUG-118: model "just stops", no reasoning,
        // no text). The stateful parser keeps the block index table, surfaces
        // reasoning, and only ends on `message_stop`.
        let stream = crate::stream::anthropic_compat_sse_stream(response.bytes_stream());

        Ok(stream)
    }
}

#[derive(Debug, Serialize)]
struct AnthropicRequest {
    model: String,
    max_tokens: u64,
    messages: Vec<AnthropicMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<AnthropicThinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<AnthropicTool>>,
}

#[derive(Debug, Serialize)]
struct AnthropicTool {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    input_schema: serde_json::Value,
}

#[derive(Debug, Serialize)]
struct AnthropicMessage {
    role: String,
    content: Vec<AnthropicContent>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
enum AnthropicContent {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "tool_use")]
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    #[serde(rename = "tool_result")]
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
enum AnthropicThinking {
    #[serde(rename = "enabled")]
    Enabled {
        #[serde(rename = "budget_tokens")]
        budget_tokens: u64,
    },
}

fn anthropic_thinking_config(variant: Option<&str>, max_tokens: u64) -> Option<AnthropicThinking> {
    let variant = variant?.trim().to_ascii_lowercase();
    let target = match variant.as_str() {
        "low" => 4_000,
        "medium" => 8_000,
        "high" => 16_000,
        "max" | "xhigh" => 31_999,
        _ => return None,
    };

    let ceiling = max_tokens.saturating_sub(1);
    let budget_tokens = target.min(ceiling);
    if budget_tokens == 0 {
        return None;
    }
    Some(AnthropicThinking::Enabled { budget_tokens })
}

#[derive(Debug, Deserialize)]
struct AnthropicResponse {
    id: String,
    model: String,
    content: Vec<AnthropicResponseContent>,
    usage: AnthropicResponseUsage,
}

#[derive(Debug, Deserialize)]
struct AnthropicResponseContent {
    #[serde(rename = "type")]
    _content_type: String,
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicResponseUsage {
    input_tokens: u64,
    output_tokens: u64,
}

fn convert_response(response: AnthropicResponse) -> ChatResponse {
    let content = response
        .content
        .iter()
        .filter_map(|c| c.text.clone())
        .collect::<Vec<_>>()
        .join("");

    ChatResponse {
        id: response.id,
        model: response.model,
        choices: vec![Choice {
            index: 0,
            message: Message::assistant(&content),
            finish_reason: Some("stop".to_string()),
        }],
        usage: Some(Usage {
            prompt_tokens: response.usage.input_tokens,
            completion_tokens: response.usage.output_tokens,
            total_tokens: response.usage.input_tokens + response.usage.output_tokens,
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChatRequest, Content, Message, Role};

    #[test]
    fn convert_request_drops_empty_text_messages() {
        let provider = AnthropicProvider::new("test");
        let req = ChatRequest {
            model: "claude-sonnet-4-20250514".to_string(),
            messages: vec![
                Message {
                    role: Role::User,
                    content: Content::Text("hi".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
                Message {
                    role: Role::Assistant,
                    content: Content::Text("".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
                Message {
                    role: Role::Assistant,
                    content: Content::Text("   ".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
                Message {
                    role: Role::User,
                    content: Content::Text("continue".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
            ],
            temperature: None,
            max_tokens: None,
            top_p: None,
            system: None,
            tools: None,
            stream: None,
            provider_options: None,
            variant: None,
        };
        let out = provider.convert_request(req);
        assert_eq!(out.messages.len(), 2);
        assert!(
            matches!(&out.messages[0].content[0], AnthropicContent::Text { text } if text == "hi")
        );
        assert!(
            matches!(&out.messages[1].content[0], AnthropicContent::Text { text } if text == "continue")
        );
    }

    #[test]
    fn convert_request_carries_tools_and_tool_roundtrip() {
        let provider = AnthropicProvider::new("test");
        let tool_def = crate::ToolDefinition {
            name: "bash".to_string(),
            description: Some("Run a shell command".to_string()),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {"command": {"type": "string"}},
                "required": ["command"]
            }),
        };
        let tool_use_part = crate::ContentPart {
            content_type: "tool_use".to_string(),
            text: None,
            image_url: None,
            tool_use: Some(crate::ToolUse {
                id: "toolu_1".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "ls"}),
            }),
            tool_result: None,
            cache_control: None,
            filename: None,
            media_type: None,
            provider_options: None,
        };
        let tool_result_part = crate::ContentPart {
            content_type: "tool_result".to_string(),
            text: None,
            image_url: None,
            tool_use: None,
            tool_result: Some(crate::ToolResult {
                tool_use_id: "toolu_1".to_string(),
                content: "file.txt\n".to_string(),
                is_error: Some(false),
            }),
            cache_control: None,
            filename: None,
            media_type: None,
            provider_options: None,
        };
        let req = ChatRequest {
            model: "claude-haiku-4-5".to_string(),
            messages: vec![
                Message {
                    role: Role::User,
                    content: Content::Text("list files".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
                Message {
                    role: Role::Assistant,
                    content: Content::Parts(vec![tool_use_part]),
                    cache_control: None,
                    provider_options: None,
                },
                // ORT stores tool results on an assistant-role message; the
                // converter must move them into a user message for Anthropic.
                Message {
                    role: Role::Assistant,
                    content: Content::Parts(vec![tool_result_part]),
                    cache_control: None,
                    provider_options: None,
                },
            ],
            temperature: None,
            max_tokens: None,
            top_p: None,
            system: None,
            tools: Some(vec![tool_def]),
            stream: Some(true),
            provider_options: None,
            variant: Some("high".to_string()),
        };
        let out = provider.convert_request(req);
        let value = serde_json::to_value(&out).expect("request serializes");

        assert_eq!(value["tools"][0]["name"], "bash");
        assert_eq!(value["tools"][0]["input_schema"]["required"][0], "command");
        assert!(
            value.get("thinking").is_none(),
            "thinking must be disabled when tools are attached"
        );
        assert_eq!(value["messages"][1]["role"], "assistant");
        assert_eq!(value["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(value["messages"][1]["content"][0]["id"], "toolu_1");
        assert_eq!(value["messages"][1]["content"][0]["name"], "bash");
        assert_eq!(value["messages"][2]["role"], "user");
        assert_eq!(value["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(value["messages"][2]["content"][0]["tool_use_id"], "toolu_1");
        assert_eq!(value["messages"][2]["content"][0]["content"], "file.txt\n");
    }

    #[test]
    fn convert_request_concatenates_system_messages() {
        let provider = AnthropicProvider::new("test");
        let req = ChatRequest {
            model: "claude-haiku-4-5".to_string(),
            messages: vec![
                Message {
                    role: Role::System,
                    content: Content::Text("stable prompt".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
                Message {
                    role: Role::System,
                    content: Content::Text("dynamic context".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
                Message {
                    role: Role::User,
                    content: Content::Text("hi".to_string()),
                    cache_control: None,
                    provider_options: None,
                },
            ],
            temperature: None,
            max_tokens: None,
            top_p: None,
            system: None,
            tools: None,
            stream: Some(true),
            provider_options: None,
            variant: None,
        };
        let out = provider.convert_request(req);
        assert_eq!(
            out.system.as_deref(),
            Some("stable prompt\n\ndynamic context")
        );
    }
}
