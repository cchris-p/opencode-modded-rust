//! Ordered provider/model failover for a single request (FEAT-110).
//!
//! A `FallbackProvider` wraps the selected provider plus up to two fallback
//! `(provider, model)` candidates. It tries each candidate in order and only
//! switches on request-start, provider-level failures (credits/auth/rate
//! limit/outage/missing model). It never replays a stream that already produced
//! content: the fallback decision happens in `chat_stream`/`chat` before the
//! stream is handed back to the caller.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::{ChatRequest, ChatResponse, ModelInfo, Provider, ProviderError, StreamResult};

/// Maximum number of fallback slots after the selected model.
pub const MAX_FALLBACKS: usize = 2;

/// One provider/model candidate in the failover chain.
#[derive(Clone)]
pub struct FallbackCandidate {
    pub provider: Arc<dyn Provider>,
    pub model_id: String,
}

/// A recorded switch from a failing candidate to the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackSwitch {
    pub from_provider: String,
    pub from_model: String,
    pub to_provider: String,
    pub to_model: String,
    pub reason: String,
}

/// True when a provider error should move the request to the next candidate.
///
/// Context overflow is owned by compaction and invalid requests are caller bugs,
/// so neither falls back. Everything that indicates the provider/model is
/// unusable for this request does.
pub fn should_fallback(error: &ProviderError) -> bool {
    match error {
        ProviderError::AuthError(_)
        | ProviderError::RateLimit
        | ProviderError::NetworkError(_)
        | ProviderError::Timeout
        | ProviderError::ModelNotFound(_)
        | ProviderError::ProviderNotFound(_) => true,
        ProviderError::ApiErrorWithStatus { status_code, .. } => {
            matches!(status_code, 401 | 402 | 403 | 408 | 429) || (500..=599).contains(status_code)
        }
        // Several providers surface a raw HTTP error as `ApiError(String)`
        // without the status field (Mistral's invalid-key 401 is one), so
        // classify by the message rather than failing to fail over.
        ProviderError::ApiError(message) | ProviderError::StreamError(message) => {
            message_indicates_fallback(message)
        }
        ProviderError::InvalidRequest(_)
        | ProviderError::ConfigError(_)
        | ProviderError::ContextOverflow(_) => false,
    }
}

fn message_indicates_fallback(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    const STATUS_MARKERS: &[&str] = &[
        "401", "402", "403", "408", "429", "500", "502", "503", "504", "529",
    ];
    if STATUS_MARKERS.iter().any(|code| lower.contains(code)) {
        return true;
    }
    const TEXT_MARKERS: &[&str] = &[
        "payment required",
        "insufficient",
        "quota",
        "credit",
        "unauthorized",
        "authentication",
        "invalid api key",
        "rate limit",
        "too many requests",
        "overloaded",
        "temporarily unavailable",
        "service unavailable",
    ];
    TEXT_MARKERS.iter().any(|needle| lower.contains(needle))
}

/// A `Provider` adapter that fails over across an ordered candidate chain.
pub struct FallbackProvider {
    primary: Arc<dyn Provider>,
    /// Slot 0 is the selected model; later slots are the configured fallbacks.
    chain: Vec<FallbackCandidate>,
    models: Vec<ModelInfo>,
    last_switch: Arc<Mutex<Option<FallbackSwitch>>>,
    /// Conversation id injected as `x-opencode-session` for `opencode*`
    /// candidates, so a fallback into OpenCode Go is routed correctly.
    session_id: String,
}

impl FallbackProvider {
    /// Build a chain from the selected provider/model and extra fallbacks.
    /// Entries beyond [`MAX_FALLBACKS`] are dropped, and duplicates of the
    /// primary are ignored.
    pub fn new(
        primary: Arc<dyn Provider>,
        primary_model_id: String,
        fallbacks: Vec<FallbackCandidate>,
        session_id: impl Into<String>,
    ) -> Self {
        let mut chain = vec![FallbackCandidate {
            provider: primary.clone(),
            model_id: primary_model_id.clone(),
        }];
        for candidate in fallbacks {
            if chain.len() > MAX_FALLBACKS {
                break;
            }
            if candidate.provider.id() == primary.id() && candidate.model_id == primary_model_id {
                continue;
            }
            if chain.iter().any(|existing| {
                existing.provider.id() == candidate.provider.id()
                    && existing.model_id == candidate.model_id
            }) {
                continue;
            }
            chain.push(candidate);
        }

        let mut models = primary.models();
        for candidate in &chain[1..] {
            if let Some(model) = candidate.provider.get_model(&candidate.model_id) {
                if !models.iter().any(|existing| existing.id == model.id) {
                    models.push(model.clone());
                }
            }
        }

        Self {
            primary,
            chain,
            models,
            last_switch: Arc::new(Mutex::new(None)),
            session_id: session_id.into(),
        }
    }

    fn prepare_request(
        &self,
        request: &ChatRequest,
        model_id: &str,
        provider_id: &str,
    ) -> ChatRequest {
        let mut candidate_request = request.clone();
        candidate_request.model = model_id.to_string();
        let mut options = candidate_request
            .provider_options
            .take()
            .unwrap_or_default();
        crate::headers::inject_session_headers(&mut options, provider_id, &self.session_id);
        if !options.is_empty() {
            candidate_request.provider_options = Some(options);
        }
        candidate_request
    }

    /// Number of candidates in the effective chain (1 = no fallbacks).
    pub fn chain_len(&self) -> usize {
        self.chain.len()
    }

    /// Shared handle to the most recent successful switch, for surfacing.
    pub fn switch_handle(&self) -> Arc<Mutex<Option<FallbackSwitch>>> {
        self.last_switch.clone()
    }

    pub fn last_switch(&self) -> Option<FallbackSwitch> {
        self.last_switch.lock().unwrap().clone()
    }

    fn record_switch(&self, index: usize, error: &ProviderError) {
        if index == 0 || index >= self.chain.len() {
            return;
        }
        let previous = &self.chain[index - 1];
        let current = &self.chain[index];
        let mut guard = self.last_switch.lock().unwrap();
        *guard = Some(FallbackSwitch {
            from_provider: previous.provider.id().to_string(),
            from_model: previous.model_id.clone(),
            to_provider: current.provider.id().to_string(),
            to_model: current.model_id.clone(),
            reason: error.to_string(),
        });
    }

    fn exhausted_error() -> ProviderError {
        ProviderError::ProviderNotFound("fallback chain is empty".to_string())
    }
}

#[async_trait]
impl Provider for FallbackProvider {
    fn id(&self) -> &str {
        self.primary.id()
    }

    fn name(&self) -> &str {
        self.primary.name()
    }

    fn models(&self) -> Vec<ModelInfo> {
        self.models.clone()
    }

    fn get_model(&self, id: &str) -> Option<&ModelInfo> {
        self.models.iter().find(|model| model.id == id)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatResponse, ProviderError> {
        let mut last_error: Option<ProviderError> = None;
        for (index, candidate) in self.chain.iter().enumerate() {
            let candidate_request =
                self.prepare_request(&request, &candidate.model_id, candidate.provider.id());
            match candidate.provider.chat(candidate_request).await {
                Ok(response) => return Ok(response),
                Err(error) => {
                    if index + 1 < self.chain.len() && should_fallback(&error) {
                        self.record_switch(index + 1, &error);
                        last_error = Some(error);
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(Self::exhausted_error))
    }

    async fn chat_stream(&self, request: ChatRequest) -> Result<StreamResult, ProviderError> {
        let mut last_error: Option<ProviderError> = None;
        for (index, candidate) in self.chain.iter().enumerate() {
            let candidate_request =
                self.prepare_request(&request, &candidate.model_id, candidate.provider.id());
            match candidate.provider.chat_stream(candidate_request).await {
                Ok(stream) => return Ok(stream),
                Err(error) => {
                    if index + 1 < self.chain.len() && should_fallback(&error) {
                        self.record_switch(index + 1, &error);
                        last_error = Some(error);
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(Self::exhausted_error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChatRequest, ModelInfo};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct StubProvider {
        id: String,
        model: ModelInfo,
        attempts: Arc<AtomicUsize>,
        fail_with: Option<ProviderError>,
    }

    impl StubProvider {
        fn new(id: &str, model_id: &str, attempts: Arc<AtomicUsize>, fail: bool) -> Self {
            Self {
                id: id.to_string(),
                model: ModelInfo {
                    id: model_id.to_string(),
                    name: model_id.to_string(),
                    provider: id.to_string(),
                    context_window: 1000,
                    max_output_tokens: 100,
                    supports_vision: false,
                    supports_tools: true,
                    cost_per_million_input: 0.0,
                    cost_per_million_output: 0.0,
                },
                attempts,
                fail_with: fail.then(|| ProviderError::AuthError("out of credits".to_string())),
            }
        }
    }

    #[async_trait]
    impl Provider for StubProvider {
        fn id(&self) -> &str {
            &self.id
        }
        fn name(&self) -> &str {
            &self.id
        }
        fn models(&self) -> Vec<ModelInfo> {
            vec![self.model.clone()]
        }
        fn get_model(&self, id: &str) -> Option<&ModelInfo> {
            (self.model.id == id).then_some(&self.model)
        }
        async fn chat(&self, _request: ChatRequest) -> Result<ChatResponse, ProviderError> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            match &self.fail_with {
                Some(error) => Err(clone_error(error)),
                None => Err(ProviderError::ConfigError("unused".to_string())),
            }
        }
        async fn chat_stream(&self, _request: ChatRequest) -> Result<StreamResult, ProviderError> {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            match &self.fail_with {
                Some(error) => Err(clone_error(error)),
                None => Err(ProviderError::ConfigError("unused".to_string())),
            }
        }
    }

    fn clone_error(error: &ProviderError) -> ProviderError {
        match error {
            ProviderError::AuthError(message) => ProviderError::AuthError(message.clone()),
            ProviderError::RateLimit => ProviderError::RateLimit,
            ProviderError::Timeout => ProviderError::Timeout,
            ProviderError::NetworkError(message) => ProviderError::NetworkError(message.clone()),
            other => ProviderError::ApiError(other.to_string()),
        }
    }

    fn request() -> ChatRequest {
        ChatRequest {
            model: "primary/model".to_string(),
            messages: Vec::new(),
            max_tokens: None,
            temperature: None,
            top_p: None,
            system: None,
            tools: None,
            stream: Some(true),
            provider_options: None,
            variant: None,
        }
    }

    #[test]
    fn trigger_classification_covers_credit_and_auth_failures() {
        assert!(should_fallback(&ProviderError::AuthError("x".into())));
        assert!(should_fallback(&ProviderError::RateLimit));
        assert!(should_fallback(&ProviderError::ApiErrorWithStatus {
            message: "payment required".into(),
            status_code: 402,
        }));
        assert!(should_fallback(&ProviderError::ApiErrorWithStatus {
            message: "server error".into(),
            status_code: 503,
        }));
        assert!(should_fallback(&ProviderError::ApiError(
            "API error: 401 Unauthorized: invalid API key".into()
        )));
        assert!(should_fallback(&ProviderError::ApiError(
            "402 Payment Required: insufficient credits".into()
        )));
        assert!(!should_fallback(&ProviderError::ApiError(
            "400 Bad Request: invalid tool schema".into()
        )));
        assert!(!should_fallback(&ProviderError::ContextOverflow(
            "too big".into()
        )));
        assert!(!should_fallback(&ProviderError::InvalidRequest(
            "bad".into()
        )));
    }

    #[tokio::test]
    async fn falls_back_on_provider_failure_and_records_switch() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let primary: Arc<dyn Provider> = Arc::new(StubProvider::new(
            "deepseek",
            "deepseek-flash",
            attempts.clone(),
            true,
        ));
        let fallback: Arc<dyn Provider> =
            Arc::new(StubProvider::new("sail", "deepseek-v4.1", attempts, false));
        let wrapper = FallbackProvider::new(
            primary,
            "deepseek-flash".to_string(),
            vec![FallbackCandidate {
                provider: fallback,
                model_id: "deepseek-v4.1".to_string(),
            }],
            "ses_test",
        );

        assert_eq!(wrapper.chain_len(), 2);
        let switch = wrapper.switch_handle();
        // `chat_stream` reaches the fallback provider, which returns its stub
        // error; the switch is recorded because the primary failed first.
        let _ = wrapper.chat_stream(request()).await;
        let recorded = switch.lock().unwrap().clone().expect("switch recorded");
        assert_eq!(recorded.from_provider, "deepseek");
        assert_eq!(recorded.to_provider, "sail");
    }

    #[tokio::test]
    async fn does_not_switch_on_non_triggering_error() {
        let attempts = Arc::new(AtomicUsize::new(0));
        struct OverflowProvider;
        #[async_trait]
        impl Provider for OverflowProvider {
            fn id(&self) -> &str {
                "primary"
            }
            fn name(&self) -> &str {
                "primary"
            }
            fn models(&self) -> Vec<ModelInfo> {
                Vec::new()
            }
            fn get_model(&self, _id: &str) -> Option<&ModelInfo> {
                None
            }
            async fn chat(&self, _r: ChatRequest) -> Result<ChatResponse, ProviderError> {
                Err(ProviderError::ContextOverflow("overflow".into()))
            }
            async fn chat_stream(&self, _r: ChatRequest) -> Result<StreamResult, ProviderError> {
                Err(ProviderError::ContextOverflow("overflow".into()))
            }
        }

        let primary: Arc<dyn Provider> = Arc::new(OverflowProvider);
        let fallback: Arc<dyn Provider> = Arc::new(StubProvider::new("sail", "m", attempts, false));
        let wrapper = FallbackProvider::new(
            primary,
            "primary".to_string(),
            vec![FallbackCandidate {
                provider: fallback,
                model_id: "m".to_string(),
            }],
            "ses_test",
        );
        let switch = wrapper.switch_handle();
        let result = wrapper.chat_stream(request()).await;
        assert!(matches!(result, Err(ProviderError::ContextOverflow(_))));
        assert!(switch.lock().unwrap().is_none());
    }

    #[test]
    fn caps_chain_at_primary_plus_two_fallbacks() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let primary: Arc<dyn Provider> =
            Arc::new(StubProvider::new("p", "m0", attempts.clone(), false));
        let chain: Vec<FallbackCandidate> = (1..=4)
            .map(|i| FallbackCandidate {
                provider: Arc::new(StubProvider::new(
                    &format!("f{i}"),
                    &format!("m{i}"),
                    attempts.clone(),
                    false,
                )) as Arc<dyn Provider>,
                model_id: format!("m{i}"),
            })
            .collect();
        let wrapper = FallbackProvider::new(primary, "m0".to_string(), chain, "ses_test");
        assert_eq!(wrapper.chain_len(), 1 + MAX_FALLBACKS);
    }
}
