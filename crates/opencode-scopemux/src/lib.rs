//! Native `scopemux-core` retrieval provider.
//!
//! When the `native` feature is enabled this implements
//! [`opencode_retrieval::RetrievalProvider`] over the `scopemux-core` C API
//! (project IR, canonical InfoBlock registry, indexed search). Otherwise
//! [`default_provider`] returns the generic repository-local provider, so
//! default builds are unaffected.

use opencode_retrieval::RetrievalProvider;
use opencode_types::{
    RetrievalRequest, WorkspaceIntelligenceMapConfig, WorkspaceIntelligenceProfile,
    WorkspaceIntelligenceProvider, DEFAULT_WORKSPACE_INTELLIGENCE_TOKEN_BUDGET,
};

// Link the `tree-sitter` crate's bundled C runtime (its `cc` build emits
// `rustc-link-lib=static=tree-sitter`). The Rust API is unused here; the import
// only exists so the native C core resolves its `ts_*` symbols against the
// single runtime the rest of the product already links.
#[cfg(feature = "native")]
use tree_sitter as _;

mod queries;
pub use queries::ensure_queries_dir;

#[cfg(feature = "native")]
mod engine;
#[cfg(feature = "native")]
mod ffi;
#[cfg(feature = "native")]
mod logging;
#[cfg(feature = "native")]
mod provider;
#[cfg(feature = "native")]
mod supervisor;

#[cfg(feature = "native")]
pub use engine::{
    BlockView, DeltaEntryView, EngineCounters, EngineError, MapItemView, PlanNodeInput,
    ReconcileView, SearchHitView, SearchRequest, WorkspaceEngine,
};
#[cfg(feature = "native")]
pub use provider::ScopemuxProvider;
#[cfg(feature = "native")]
pub use supervisor::{
    build_timeout_from_env, classify_freshness, MapEntry, MapHandle, RegistryWorkspaceSearch,
    SupervisorError, WorkspaceMapRegistry, BUILD_TIMEOUT_ENV, DEFAULT_BUILD_TIMEOUT,
    DEFAULT_DEBOUNCE, DEFAULT_TTL, SLO_REBUILD_MS, SLO_WATCHER_LAG_MS,
};

/// Select the retrieval provider for the runtime.
///
/// Native builds prefer the scopemux provider; if it is unavailable or errors,
/// the session falls back to the generic provider. Non-native builds always
/// return the generic provider.
///
/// This ignores the active model. Runtime prompt assembly uses
/// [`provider_for`] so scopemux only activates on its scoped local model.
pub fn default_provider() -> Box<dyn RetrievalProvider> {
    #[cfg(feature = "native")]
    {
        Box::new(ScopemuxProvider::new())
    }
    #[cfg(not(feature = "native"))]
    {
        Box::new(opencode_retrieval::GenericRepositoryProvider::new())
    }
}

/// Name of the built-in local Qwen experiment profile.
pub const QWEN_EXPERIMENT_PROFILE_NAME: &str = "qwen-ollama-experiment";

/// Schema version of the persistent workspace map (`SCOPE-009`/`SCOPE-008`).
pub const MAP_SCHEMA_VERSION: u32 = 1;

/// Provider version label for retrieval provenance (`SCOPE-008`).
///
/// The native provider reports the pinned `scopemux-core` revision; non-native
/// builds fall back to the crate version.
pub fn provider_version_for(provider: &str) -> Option<String> {
    (provider == "scopemux").then(|| {
        option_env!("SCOPEMUX_PINNED_REV")
            .unwrap_or(env!("CARGO_PKG_VERSION"))
            .to_string()
    })
}

/// Map schema version label for retrieval provenance (`SCOPE-008`).
pub fn map_schema_version_for(provider: &str) -> Option<String> {
    (provider == "scopemux").then(|| MAP_SCHEMA_VERSION.to_string())
}

/// Capability profiles that govern workspace-intelligence activation.
///
/// The runtime resolves exactly one profile for the active model. No match, an
/// invalid profile, or a profile that names the generic provider keeps the
/// generic repository-local provider. Profiles are a hard bound: they only
/// choose a provider and budget, and never widen runtime policy.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceIntelligencePolicy {
    profiles: Vec<WorkspaceIntelligenceProfile>,
    rejected: Vec<(String, String)>,
    map: WorkspaceIntelligenceMapConfig,
}

impl WorkspaceIntelligencePolicy {
    /// Build a policy from profiles, dropping invalid ones.
    pub fn new(profiles: Vec<WorkspaceIntelligenceProfile>) -> Self {
        let mut kept = Vec::new();
        let mut rejected = Vec::new();
        for profile in profiles {
            match profile.validate() {
                Ok(()) => kept.push(profile),
                Err(error) => rejected.push((profile.name.clone(), error.to_string())),
            }
        }
        Self {
            profiles: kept,
            rejected,
            map: WorkspaceIntelligenceMapConfig::default(),
        }
    }

    /// Attach runtime map scan/cache/refresh settings.
    pub fn with_map_config(mut self, map: Option<WorkspaceIntelligenceMapConfig>) -> Self {
        self.map = map.unwrap_or_default().normalized();
        self
    }

    /// Runtime map settings (normalized).
    pub fn map_config(&self) -> &WorkspaceIntelligenceMapConfig {
        &self.map
    }

    /// Whether any validated profile can select the ScopeMux provider.
    pub fn has_scopemux_profile(&self) -> bool {
        self.profiles.iter().any(|profile| {
            profile.enabled && profile.provider == WorkspaceIntelligenceProvider::Scopemux
        })
    }

    /// No profiles: every model uses the generic provider.
    pub fn generic_only() -> Self {
        Self::default()
    }

    /// The built-in experiment profile, preserving the historical Qwen path.
    pub fn qwen_experiment() -> Self {
        Self::new(vec![qwen_experiment_profile()])
    }

    /// Validated profiles, in match order.
    pub fn profiles(&self) -> &[WorkspaceIntelligenceProfile] {
        &self.profiles
    }

    /// Profiles dropped during validation with their reason.
    pub fn rejected(&self) -> &[(String, String)] {
        &self.rejected
    }

    /// First profile that matches the active model.
    pub fn resolve(
        &self,
        provider_id: Option<&str>,
        model_id: Option<&str>,
    ) -> Option<&WorkspaceIntelligenceProfile> {
        self.profiles
            .iter()
            .find(|profile| profile.matches_model(provider_id, model_id))
    }

    /// Whether the active model selects the map-backed provider.
    pub fn selects_scopemux(&self, provider_id: Option<&str>, model_id: Option<&str>) -> bool {
        self.resolve(provider_id, model_id)
            .is_some_and(|profile| profile.provider == WorkspaceIntelligenceProvider::Scopemux)
    }

    /// Token budget for the active model, when a profile matches.
    pub fn token_budget_for(
        &self,
        provider_id: Option<&str>,
        model_id: Option<&str>,
    ) -> Option<usize> {
        self.resolve(provider_id, model_id)
            .map(|profile| profile.token_budget)
    }
}

/// The Qwen-via-Ollama experiment as a named capability profile.
pub fn qwen_experiment_profile() -> WorkspaceIntelligenceProfile {
    WorkspaceIntelligenceProfile {
        name: QWEN_EXPERIMENT_PROFILE_NAME.to_string(),
        provider: WorkspaceIntelligenceProvider::Scopemux,
        enabled: true,
        models: vec!["ollama/qwen*".to_string()],
        rungs: opencode_types::WorkspaceIntelligenceRung::ALL.to_vec(),
        languages: Vec::new(),
        token_budget: DEFAULT_WORKSPACE_INTELLIGENCE_TOKEN_BUDGET,
        fallback: WorkspaceIntelligenceProvider::Generic,
        experiment: true,
    }
}

/// Whether the active model is the built-in local Qwen experiment profile.
///
/// Kept for the existing QA contract; it now implements the named profile
/// rather than acting as the activation policy.
pub fn model_scope_enabled(provider_id: Option<&str>, model_id: Option<&str>) -> bool {
    WorkspaceIntelligencePolicy::qwen_experiment().selects_scopemux(provider_id, model_id)
}

/// Select the retrieval provider for the active model using the default
/// Qwen experiment profile. New callers should pass an explicit policy with
/// [`provider_for_with_policy`].
pub fn provider_for(
    provider_id: Option<&str>,
    model_id: Option<&str>,
) -> Box<dyn RetrievalProvider> {
    provider_for_with_facts(provider_id, model_id, None)
}

/// [`provider_for`] with an optional exact-fact source.
pub fn provider_for_with_facts(
    provider_id: Option<&str>,
    model_id: Option<&str>,
    exact_facts: Option<std::sync::Arc<dyn opencode_retrieval::ExactFactProvider>>,
) -> Box<dyn RetrievalProvider> {
    let policy = WorkspaceIntelligencePolicy::qwen_experiment();
    provider_for_with_policy(Some(&policy), provider_id, model_id, exact_facts)
}

/// Select the retrieval provider from an explicit capability-profile policy.
///
/// `None` or a policy with no matching profile keeps the generic
/// repository-local provider. Non-native builds always return the generic
/// provider. LSP exact facts remain optional enrichment.
pub fn provider_for_with_policy(
    policy: Option<&WorkspaceIntelligencePolicy>,
    provider_id: Option<&str>,
    model_id: Option<&str>,
    exact_facts: Option<std::sync::Arc<dyn opencode_retrieval::ExactFactProvider>>,
) -> Box<dyn RetrievalProvider> {
    // Only consulted by native builds; keep the parameters used either way.
    let _ = (provider_id, model_id, &exact_facts, policy);

    #[cfg(feature = "native")]
    {
        if policy.is_some_and(|policy| policy.selects_scopemux(provider_id, model_id)) {
            return Box::new(ScopemuxProvider::with_exact_facts(exact_facts));
        }
    }

    Box::new(opencode_retrieval::GenericRepositoryProvider::new())
}

/// Map a file path to the `scopemux-core` `Language` enum value, or `None` when
/// the extension is not a language `scopemux-core` parses.
pub fn language_for_path(path: &str) -> Option<i32> {
    opencode_types::SourceLanguage::from_path(path)
        .map(opencode_types::SourceLanguage::scopemux_language_id)
}

/// Stopwords excluded from legacy text-only prompt search heuristics.
#[cfg(any(feature = "native", test))]
#[allow(dead_code)]
const TEXT_SEARCH_STOPWORDS: &[&str] = &[
    "a",
    "alone",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "attaching",
    "be",
    "by",
    "calling",
    "can",
    "context",
    "could",
    "define",
    "defined",
    "defines",
    "did",
    "do",
    "does",
    "field",
    "fields",
    "file",
    "files",
    "for",
    "from",
    "function",
    "functions",
    "has",
    "have",
    "how",
    "in",
    "is",
    "it",
    "its",
    "me",
    "menu",
    "numbered",
    "of",
    "on",
    "only",
    "option",
    "options",
    "or",
    "please",
    "present",
    "program",
    "project",
    "should",
    "struct",
    "symbol",
    "symbols",
    "tell",
    "that",
    "the",
    "these",
    "this",
    "those",
    "to",
    "tool",
    "tools",
    "using",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "will",
    "with",
    "without",
    "work",
    "workspace",
    "would",
];

/// Derive a small, ordered set of map-search terms from a text-only prompt
/// (BUG-120). `scopemux-core`'s search query matches a term/symbol, not a full
/// natural-language sentence, so identifiers, file names, and paths are ranked
/// first and common prose words are skipped.
#[cfg(any(feature = "native", test))]
#[allow(dead_code)]
pub(crate) fn text_only_search_terms(objective: &str) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut scored: Vec<(u8, usize, String)> = Vec::new();
    for (index, raw) in objective.split_whitespace().enumerate() {
        let tokens = raw
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/' | '.')));
        for token in tokens {
            let token = token.trim_matches(|ch| matches!(ch, '-' | '/' | '.'));
            if token.len() < 2 {
                continue;
            }
            let lower = token.to_ascii_lowercase();
            if TEXT_SEARCH_STOPWORDS.contains(&lower.as_str()) || seen.contains(&lower) {
                continue;
            }
            seen.push(lower);
            let mut score = 0u8;
            if token.contains('_') {
                score += 4;
            }
            if token.contains('-') {
                score += 3;
            }
            if token.contains('/') || (token.contains('.') && token.len() > 2) {
                score += 2;
            }
            if token.chars().skip(1).any(|ch| ch.is_ascii_uppercase()) {
                score += 2;
            }
            if token
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_uppercase())
            {
                score += 1;
            }
            if token.len() >= 8 {
                score += 1;
            }
            scored.push((score, index, token.to_string()));
        }
    }
    scored.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    scored
        .into_iter()
        .take(6)
        .map(|(_, _, token)| token)
        .collect()
}

/// True when the request can be answered by a supported workspace.
///
/// File-seeded requests require at least one referenced file in a language
/// `scopemux-core` can parse. A text-only request has no referenced files; in
/// that case the workspace is considered supported when it contains at least
/// one parseable source file. This lets capability-profile scope run retrieval
/// for prompts without `@file` attachments while still reporting prose-only
/// workspaces as unsupported.
pub fn workspace_supported(request: &RetrievalRequest) -> bool {
    if !request.seed_files.is_empty() || !request.changed_files.is_empty() {
        return request
            .seed_files
            .iter()
            .chain(request.changed_files.iter())
            .any(|p| language_for_path(p).is_some());
    }
    workspace_has_supported_code(&request.workspace_root)
}

fn workspace_has_supported_code(root: &str) -> bool {
    fn walk(dir: &std::path::Path) -> bool {
        use opencode_types::workspace::{is_code_path, is_excluded_dir};

        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if name.starts_with('.') || is_excluded_dir(&name) {
                    continue;
                }
                if walk(&entry.path()) {
                    return true;
                }
            } else if file_type.is_file() && is_code_path(&entry.path().to_string_lossy()) {
                return true;
            }
        }
        false
    }

    let root = std::path::Path::new(root);
    root.is_dir() && walk(root)
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use opencode_types::{MapRole, RetrievalRepresentation, RetrievalRequest, TaskStage};

    fn request(root: &str, seeds: Vec<&str>) -> RetrievalRequest {
        RetrievalRequest {
            objective: "find the entry point".to_string(),
            stage: TaskStage::Implementing,
            workspace_root: root.to_string(),
            seed_files: seeds.into_iter().map(str::to_string).collect(),
            seed_symbols: Vec::new(),
            changed_files: Vec::new(),
            role: MapRole::Project,
            representation: RetrievalRepresentation::Search,
            token_budget: None,
            task_id: None,
            reopen_reason: None,
            plan_nodes: Vec::new(),
        }
    }

    #[test]
    fn language_mapping_covers_supported_languages() {
        assert_eq!(language_for_path("a.c"), Some(1));
        assert_eq!(language_for_path("a.cpp"), Some(2));
        assert_eq!(language_for_path("a.py"), Some(3));
        assert_eq!(language_for_path("a.js"), Some(4));
        assert_eq!(language_for_path("a.ts"), Some(5));
        assert_eq!(language_for_path("a.rs"), Some(6));
        assert_eq!(language_for_path("a.txt"), None);
    }

    #[test]
    fn workspace_supported_requires_a_supported_seed_when_referenced() {
        assert!(!workspace_supported(&request("/ws", vec!["notes.txt"])));
        assert!(workspace_supported(&request("/ws", vec!["lib.rs"])));
        assert!(workspace_supported(&request(
            "/ws",
            vec!["lib.rs", "main.c"]
        )));
    }

    #[test]
    fn workspace_supported_allows_text_only_requests() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.md"), "# notes\n").unwrap();
        let root = dir.path().to_string_lossy().to_string();
        assert!(!workspace_supported(&request(&root, vec![])));
        std::fs::write(dir.path().join("lib.rs"), "pub fn one() {}\n").unwrap();
        assert!(workspace_supported(&request(&root, vec![])));
        assert!(!workspace_supported(&request("", vec![])));
    }

    #[test]
    fn text_only_search_terms_prefer_identifiers_file_names_and_paths() {
        let prompt = "Without attaching any files and without calling any tools: from workspace \
            context alone, in the c-alpha-bank project, what is DATA_FILE defined as, what are \
            the fields of struct Account, and what numbered menu options does the program present?";
        let terms = text_only_search_terms(prompt);
        assert!(terms.iter().any(|term| term == "DATA_FILE"), "{terms:?}");
        assert!(terms.iter().any(|term| term == "c-alpha-bank"), "{terms:?}");
        assert!(terms.iter().any(|term| term == "Account"), "{terms:?}");
        assert!(terms.len() <= 6);

        let terms = text_only_search_terms(
            "From workspace context alone, what functions and symbols are defined in sample.rs?",
        );
        assert_eq!(terms.first().map(String::as_str), Some("sample.rs"));
    }

    #[cfg(feature = "native")]
    #[test]
    fn workspace_search_capability_follows_the_activation_scope() {
        assert!(workspace_search_for(Some("ollama"), Some("qwen3:30b")).is_some());
        assert!(workspace_search_for(Some("openai"), Some("gpt-5")).is_none());
        assert!(workspace_search_for(Some("ollama"), Some("llama3:8b")).is_none());
        assert!(workspace_search_for(None, None).is_none());
    }

    #[test]
    fn activation_is_the_qwen_only_rule() {
        assert!(model_scope_enabled(Some("ollama"), Some("qwen3:30b")));
        assert!(!model_scope_enabled(Some("ollama"), Some("llama3:8b")));
        assert!(!model_scope_enabled(None, None));
    }

    fn profile(name: &str, models: Vec<&str>) -> WorkspaceIntelligenceProfile {
        WorkspaceIntelligenceProfile {
            name: name.to_string(),
            provider: WorkspaceIntelligenceProvider::Scopemux,
            enabled: true,
            models: models.into_iter().map(str::to_string).collect(),
            rungs: Vec::new(),
            languages: Vec::new(),
            token_budget: DEFAULT_WORKSPACE_INTELLIGENCE_TOKEN_BUDGET,
            fallback: WorkspaceIntelligenceProvider::Generic,
            experiment: true,
        }
    }

    #[test]
    fn generic_only_policy_never_activates() {
        let policy = WorkspaceIntelligencePolicy::generic_only();
        assert!(!policy.selects_scopemux(Some("deepseek"), Some("deepseek-flash")));
        assert!(!policy.selects_scopemux(Some("ollama"), Some("qwen3:30b")));
        assert!(policy
            .token_budget_for(Some("deepseek"), Some("deepseek-flash"))
            .is_none());
    }

    #[test]
    fn a_deepseek_profile_can_enable_scopemux_without_a_code_branch() {
        let policy = WorkspaceIntelligencePolicy::new(vec![profile(
            "deepseek-experiment",
            vec!["deepseek/deepseek-flash"],
        )]);
        assert!(policy.selects_scopemux(Some("deepseek"), Some("deepseek-flash")));
        assert_eq!(
            policy.token_budget_for(Some("deepseek"), Some("deepseek-flash")),
            Some(DEFAULT_WORKSPACE_INTELLIGENCE_TOKEN_BUDGET)
        );
        assert!(!policy.selects_scopemux(Some("openai"), Some("gpt-5")));
    }

    #[test]
    fn a_generic_profile_explicitly_keeps_the_default_provider() {
        let mut disabled = profile("disabled", vec!["*"]);
        disabled.provider = WorkspaceIntelligenceProvider::Generic;
        let policy = WorkspaceIntelligencePolicy::new(vec![disabled]);
        assert!(!policy.selects_scopemux(Some("deepseek"), Some("deepseek-flash")));
    }

    #[test]
    fn invalid_profiles_are_rejected_and_fall_back_to_generic() {
        let mut invalid = profile("broken", vec!["*"]);
        invalid.token_budget = 0;
        let policy = WorkspaceIntelligencePolicy::new(vec![invalid]);
        assert!(policy.profiles().is_empty());
        assert_eq!(policy.rejected().len(), 1);
        assert!(!policy.selects_scopemux(Some("deepseek"), Some("deepseek-flash")));
    }
}

/// Process-wide persistent map registry.
///
/// It owns the workers and lifecycle; it does not decide fallback or task state.
/// The provider and the tool capability resolve maps by workspace root from it.
#[cfg(feature = "native")]
pub fn shared_registry() -> std::sync::Arc<WorkspaceMapRegistry> {
    static REGISTRY: std::sync::OnceLock<std::sync::Arc<WorkspaceMapRegistry>> =
        std::sync::OnceLock::new();
    REGISTRY
        .get_or_init(|| std::sync::Arc::new(WorkspaceMapRegistry::default()))
        .clone()
}

/// Build the map-backed search capability when the active model is in scope.
///
/// Activation is the same profile policy used by the provider. The tool only
/// receives the neutral capability; it never parses model strings.
#[cfg(feature = "native")]
pub fn workspace_search_for(
    provider_id: Option<&str>,
    model_id: Option<&str>,
) -> Option<std::sync::Arc<dyn opencode_types::WorkspaceSearch>> {
    let policy = WorkspaceIntelligencePolicy::qwen_experiment();
    workspace_search_for_with_policy(Some(&policy), provider_id, model_id)
}

/// Build the map-backed search capability from an explicit profile policy.
#[cfg(feature = "native")]
pub fn workspace_search_for_with_policy(
    policy: Option<&WorkspaceIntelligencePolicy>,
    provider_id: Option<&str>,
    model_id: Option<&str>,
) -> Option<std::sync::Arc<dyn opencode_types::WorkspaceSearch>> {
    if policy.is_some_and(|policy| policy.selects_scopemux(provider_id, model_id)) {
        Some(std::sync::Arc::new(RegistryWorkspaceSearch::new(
            shared_registry(),
        )))
    } else {
        None
    }
}

/// Non-native build: the persistent map is unavailable, so no capability is
/// injected and the tool keeps grep/generic behavior.
#[cfg(not(feature = "native"))]
pub fn workspace_search_for(
    _provider_id: Option<&str>,
    _model_id: Option<&str>,
) -> Option<std::sync::Arc<dyn opencode_types::WorkspaceSearch>> {
    None
}

/// Non-native build: no profile can inject a map capability.
#[cfg(not(feature = "native"))]
pub fn workspace_search_for_with_policy(
    _policy: Option<&WorkspaceIntelligencePolicy>,
    _provider_id: Option<&str>,
    _model_id: Option<&str>,
) -> Option<std::sync::Arc<dyn opencode_types::WorkspaceSearch>> {
    None
}

/// Apply the configured map settings to the shared registry for one workspace.
#[cfg(feature = "native")]
pub fn configure_workspace_map(workspace_root: &str, policy: &WorkspaceIntelligencePolicy) {
    shared_registry().configure_workspace(workspace_root, policy.map_config());
}

/// Apply map settings and, when `scanOnInit` is enabled and the policy can
/// select ScopeMux, start background map builds for the workspace and any
/// configured relevant repos. Never blocks the caller.
#[cfg(feature = "native")]
pub fn configure_and_prewarm_workspace(workspace_root: &str, policy: &WorkspaceIntelligencePolicy) {
    let registry = shared_registry();
    registry.configure_workspace(workspace_root, policy.map_config());
    if !policy.map_config().scan_on_init || !policy.has_scopemux_profile() {
        return;
    }
    for root in registry.configured_roots(workspace_root) {
        let _ =
            registry.acquire_with_timeout(&root.to_string_lossy(), Some(std::time::Duration::ZERO));
    }
}

/// Non-native build: configuration/prewarm are no-ops.
#[cfg(not(feature = "native"))]
pub fn configure_workspace_map(_workspace_root: &str, _policy: &WorkspaceIntelligencePolicy) {}

/// Non-native build: configuration/prewarm are no-ops.
#[cfg(not(feature = "native"))]
pub fn configure_and_prewarm_workspace(
    _workspace_root: &str,
    _policy: &WorkspaceIntelligencePolicy,
) {
}
