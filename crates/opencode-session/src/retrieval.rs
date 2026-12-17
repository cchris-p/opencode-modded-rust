//! Runtime-side retrieval-provider boundary.
//!
//! The runtime derives a retrieval request from authoritative task state and
//! explicit seed files, then asks a provider for ranked candidates. The generic
//! repository-local provider is the default and fallback; providers only return
//! evidence and never mutate task state.
//!
//! The request's map role and representation slice are derived from the task
//! stage (see [`opencode_types::stage_retrieval`]), so each stage asks the map
//! for the representation it needs. The runtime keeps authority over inclusion
//! thresholds and token budgets.

use std::sync::Arc;

use opencode_retrieval::{ExactFactProvider, GenericRepositoryProvider, RetrievalProvider};
use opencode_scopemux::WorkspaceIntelligencePolicy;
use opencode_types::{
    stage_retrieval, MapFreshness, RetrievalConfidence, RetrievalFallbackReason,
    RetrievalRepresentation, RetrievalRequest, RetrievalResponse, SourceLanguage, TaskStage,
};

use crate::prompt::ModelRef;
use crate::session::Session;

/// Default token budget the runtime gives the map for one retrieval request.
///
/// The runtime owns the budget; providers return evidence and never decide what
/// enters the prompt.
pub const RETRIEVAL_TOKEN_BUDGET: usize = 400;

/// Build the retrieval request for a session from authoritative task state.
///
/// The role and representation are derived from the task stage; a session with
/// no task uses the `Selected` stage mapping.
pub fn build_request(session: &Session, seed_files: Vec<String>) -> RetrievalRequest {
    build_request_with_budget(session, seed_files, RETRIEVAL_TOKEN_BUDGET)
}

/// Build the retrieval request with an explicit map token budget.
///
/// The budget comes from the active capability profile (or the default) but is
/// still enforced by the runtime; providers never decide the budget.
pub fn build_request_with_budget(
    session: &Session,
    seed_files: Vec<String>,
    token_budget: usize,
) -> RetrievalRequest {
    build_request_with_prompt(session, seed_files, token_budget, None)
}

/// Build a retrieval request with an explicit budget and optional prompt text.
///
/// Text-only prompts have no seed files, so the request objective comes from
/// the prompt text (or an empty task objective). An existing non-empty task
/// objective remains authoritative.
pub fn build_request_with_prompt(
    session: &Session,
    seed_files: Vec<String>,
    token_budget: usize,
    prompt_text: Option<&str>,
) -> RetrievalRequest {
    let prompt = prompt_text.map(str::trim).filter(|text| !text.is_empty());
    match &session.task {
        Some(task) => {
            let mut request = RetrievalRequest::from_task(task);
            request.seed_files = seed_files;
            request.token_budget = Some(token_budget);
            if request.objective.trim().is_empty() {
                if let Some(prompt) = prompt {
                    request.objective = prompt.to_string();
                }
            }
            request
        }
        None => {
            let stage = stage_retrieval(&TaskStage::Selected);
            RetrievalRequest {
                objective: prompt.unwrap_or_default().to_string(),
                stage: TaskStage::Selected,
                workspace_root: session.directory.clone(),
                seed_files,
                seed_symbols: Vec::new(),
                changed_files: Vec::new(),
                role: stage.role,
                representation: stage.representation,
                token_budget: Some(token_budget),
                task_id: None,
                reopen_reason: None,
                plan_nodes: Vec::new(),
            }
        }
    }
}

fn confidence_rank(confidence: RetrievalConfidence) -> u8 {
    match confidence {
        RetrievalConfidence::Exact => 4,
        RetrievalConfidence::High => 3,
        RetrievalConfidence::Medium => 2,
        RetrievalConfidence::Low => 1,
    }
}

/// Lowest confidence a representation admits.
///
/// Review keeps only exact and high-confidence evidence so heuristic links
/// cannot enter review context; implementation and the locate/repair slices may
/// keep heuristic links as enrichment (`invariants/retrieval.md`).
pub fn min_confidence(representation: RetrievalRepresentation) -> RetrievalConfidence {
    match representation {
        RetrievalRepresentation::Review => RetrievalConfidence::High,
        _ => RetrievalConfidence::Low,
    }
}

/// Apply the runtime-side inclusion threshold to a provider response.
///
/// Providers return evidence; the runtime decides what is included. Plan
/// reconciliation signals pass through untouched.
pub fn apply_inclusion_threshold(mut response: RetrievalResponse) -> RetrievalResponse {
    let minimum = confidence_rank(min_confidence(response.representation));
    response
        .candidates
        .retain(|candidate| confidence_rank(candidate.confidence) >= minimum);
    response
}

fn confidence_label(confidence: RetrievalConfidence) -> &'static str {
    match confidence {
        RetrievalConfidence::Exact => "exact",
        RetrievalConfidence::High => "high",
        RetrievalConfidence::Medium => "medium",
        RetrievalConfidence::Low => "low",
    }
}

fn representation_label(representation: RetrievalRepresentation) -> &'static str {
    match representation {
        RetrievalRepresentation::Search => "search",
        RetrievalRepresentation::Delta => "delta",
        RetrievalRepresentation::Anchors => "anchors",
        RetrievalRepresentation::Observability => "observability",
        RetrievalRepresentation::Duplicates => "duplicates",
        RetrievalRepresentation::Impact => "impact",
        RetrievalRepresentation::Review => "review",
        RetrievalRepresentation::Reconcile => "reconcile",
    }
}

/// Render the selected map slice as a bounded synthetic prompt reminder.
///
/// Only map-backed (`scopemux`) responses are injected; the generic provider
/// path is unchanged. The runtime owns the budget and truncates the slice, so
/// the map never gains authority over inclusion.
pub fn retrieval_context_reminder(
    response: &RetrievalResponse,
    token_budget: usize,
) -> Option<String> {
    use crate::compaction::CompactionEngine;
    use crate::system::SystemPrompt;

    if response.provider != "scopemux" || response.candidates.is_empty() || token_budget == 0 {
        return None;
    }

    let header = format!(
        "ScopeMux {} context (evidence only; the runtime decides what to include):",
        representation_label(response.representation)
    );
    let mut lines = vec![header];

    for candidate in &response.candidates {
        let mut line = format!(
            "- [{}] {}",
            confidence_label(candidate.confidence),
            candidate.path
        );
        let candidate_path = candidate
            .path
            .strip_prefix("file://")
            .unwrap_or(&candidate.path);
        if let Some(symbol) = &candidate.symbol {
            let symbol_path = symbol.strip_prefix("file://").unwrap_or(symbol);
            if !symbol.is_empty() && symbol_path != candidate_path {
                line.push_str(&format!(" :: {symbol}"));
            }
        }
        let provenance = candidate
            .provenance
            .strip_prefix("file://")
            .unwrap_or(&candidate.provenance);
        let provenance_content = provenance
            .strip_prefix("scopemux:")
            .map(str::trim)
            .unwrap_or(provenance);
        if !provenance.trim().is_empty() && provenance_content != candidate_path {
            line.push_str(&format!(" - {provenance}"));
        }
        if let Some(snippet) = &candidate.snippet {
            let snippet: String = snippet
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(400)
                .collect();
            if !snippet.is_empty() {
                line.push_str(&format!(": {snippet}"));
            }
        }

        let mut preview = lines.clone();
        preview.push(line.clone());
        let reminder = SystemPrompt::system_reminder(&preview.join("\n"));
        if CompactionEngine::estimate_tokens(&reminder) > token_budget as u64 {
            break;
        }
        lines.push(line);
    }

    if lines.len() == 1 {
        return None;
    }
    Some(SystemPrompt::system_reminder(&lines.join("\n")))
}

/// Classify why the map-backed provider could not answer.
///
/// Unsupported language is a first-class fallback (generic search still works);
/// any other provider error is recorded as provider-unavailable.
fn fallback_reason(request: &RetrievalRequest) -> RetrievalFallbackReason {
    if opencode_scopemux::workspace_supported(request) {
        RetrievalFallbackReason::ProviderUnavailable
    } else {
        RetrievalFallbackReason::UnsupportedLanguage
    }
}

/// True when a map-backed response must fall back because the map is stale or
/// unmeasured.
///
/// Freshness is measured by the supervisor; the runtime owns this policy.
fn map_response_needs_generic_fallback(response: &RetrievalResponse) -> bool {
    response.provider == "scopemux"
        && matches!(
            response.freshness,
            Some(MapFreshness::Stale) | Some(MapFreshness::Unknown)
        )
}

/// True when a matched profile cannot parse any referenced file.
///
/// A per-file fallback, not a workspace-wide failure: the generic provider
/// still answers and the unsupported language is recorded as provenance.
fn profile_rejects_request(
    profile: &opencode_types::WorkspaceIntelligenceProfile,
    request: &RetrievalRequest,
) -> bool {
    if profile.languages.is_empty() {
        return false;
    }
    let referenced: Vec<&String> = request
        .seed_files
        .iter()
        .chain(request.changed_files.iter())
        .collect();
    if referenced.is_empty() {
        // A text-only request has no referenced language yet; the returned
        // candidates are bounded to the profile languages after retrieval.
        return false;
    }
    !referenced
        .into_iter()
        .filter_map(|path| SourceLanguage::from_path(path))
        .any(|language| profile.allows_language(language))
}

fn apply_profile_language_bound(
    mut response: RetrievalResponse,
    profile: &opencode_types::WorkspaceIntelligenceProfile,
) -> RetrievalResponse {
    if profile.languages.is_empty() {
        return response;
    }
    let before = response.candidates.len();
    response.candidates.retain(|candidate| {
        let path = candidate
            .path
            .strip_prefix("file://")
            .unwrap_or(&candidate.path);
        SourceLanguage::from_path(path).is_some_and(|language| profile.allows_language(language))
    });
    if before > 0 && response.candidates.is_empty() {
        response.fallback_reason = Some(RetrievalFallbackReason::UnsupportedLanguage);
        response
            .provider_notes
            .push("workspace-intelligence profile excludes the matched languages".to_string());
    }
    response
}

/// Ask the provider selected by the capability-profile policy for candidates.
///
/// No matching profile keeps the generic repository-local provider. The
/// profile's token budget and language bound are enforced here; the provider
/// only answers with evidence. Returns `None` on provider failure so assembly
/// continues with generic behavior; the provider is optional by design.
pub async fn retrieve(
    session: &Session,
    seed_files: Vec<String>,
    model: Option<&ModelRef>,
    policy: &WorkspaceIntelligencePolicy,
    exact_facts: Option<Arc<dyn ExactFactProvider>>,
) -> Option<RetrievalResponse> {
    retrieve_for_prompt(session, seed_files, model, policy, exact_facts, None).await
}

/// [`retrieve`] with optional prompt text used to derive the request objective
/// for text-only prompts.
pub async fn retrieve_for_prompt(
    session: &Session,
    seed_files: Vec<String>,
    model: Option<&ModelRef>,
    policy: &WorkspaceIntelligencePolicy,
    exact_facts: Option<Arc<dyn ExactFactProvider>>,
    prompt_text: Option<&str>,
) -> Option<RetrievalResponse> {
    let provider_id = model.map(|m| m.provider_id.as_str());
    let model_id = model.map(|m| m.model_id.as_str());
    let active_profile = policy.resolve(provider_id, model_id);
    let token_budget = active_profile
        .map(|profile| profile.token_budget)
        .unwrap_or(RETRIEVAL_TOKEN_BUDGET);
    let text_only = seed_files.is_empty()
        && session
            .task
            .as_ref()
            .is_none_or(|task| task.artifacts.is_empty());
    let request = build_request_with_prompt(session, seed_files, token_budget, prompt_text);

    // A profile that only allows other languages falls back before parsing.
    if active_profile.is_some_and(|profile| profile_rejects_request(profile, &request)) {
        let mut generic = GenericRepositoryProvider::new()
            .retrieve(&request)
            .await
            .ok()?;
        generic.fallback_reason = Some(RetrievalFallbackReason::UnsupportedLanguage);
        generic
            .provider_notes
            .push("workspace-intelligence profile excludes the referenced languages".to_string());
        return Some(apply_inclusion_threshold(generic));
    }

    // Exact facts are optional enrichment; the provider works without them.
    let provider = opencode_scopemux::provider_for_with_policy(
        Some(policy),
        provider_id,
        model_id,
        exact_facts,
    );
    let response = retrieve_from_provider(provider.as_ref(), &request).await;

    response.map(|mut response| {
        // Lagging is usable but must be visible: the runtime warns, it does not
        // fall back. Freshness thresholds live in the supervisor (`SCOPE-009`).
        if response.provider == "scopemux" && response.freshness == Some(MapFreshness::Lagging) {
            response
                .provider_notes
                .push("scopemux map lagging; results may be behind".to_string());
        }
        if text_only {
            if let Some(profile) = active_profile {
                response = apply_profile_language_bound(response, profile);
            }
        }
        apply_inclusion_threshold(response)
    })
}

/// Run one provider attempt, degrading to the generic repository provider on a
/// map-backed failure or stale/unknown map response.
///
/// The provider is optional by contract: a timeout, unavailable map, or provider
/// error records the fallback reason and keeps prompt assembly alive.
async fn retrieve_from_provider(
    provider: &dyn RetrievalProvider,
    request: &RetrievalRequest,
) -> Option<RetrievalResponse> {
    match provider.retrieve(request).await {
        Ok(response) => {
            // SCOPE-019: a stale map must never be presented as fresh. The
            // provider measures freshness; the runtime owns this fallback.
            if map_response_needs_generic_fallback(&response) {
                tracing::debug!(
                    provider = provider.name(),
                    "scopemux map is stale or unknown; falling back to generic retrieval"
                );
                match GenericRepositoryProvider::new().retrieve(request).await {
                    Ok(mut generic) => {
                        generic.fallback_reason =
                            Some(RetrievalFallbackReason::ProviderUnavailable);
                        generic
                            .provider_notes
                            .push("scopemux map stale; generic fallback".to_string());
                        Some(generic)
                    }
                    Err(error) => {
                        tracing::warn!("generic retrieval provider failed: {error}");
                        None
                    }
                }
            } else {
                Some(response)
            }
        }
        Err(error) => {
            if provider.name() == "generic" {
                tracing::warn!("generic retrieval provider failed: {error}");
                return None;
            }
            tracing::debug!(
                provider = provider.name(),
                "retrieval provider unavailable ({error}); falling back to generic"
            );
            match GenericRepositoryProvider::new().retrieve(request).await {
                Ok(mut response) => {
                    response.fallback_reason = Some(fallback_reason(request));
                    response.provider_notes.push(format!(
                        "{} unavailable; generic fallback: {error}",
                        provider.name()
                    ));
                    Some(response)
                }
                Err(error) => {
                    tracing::warn!("generic retrieval provider failed: {error}");
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opencode_types::{
        PlanNodeKind, RetrievalCandidate, RetrievalCandidateKind, RetrievalOrigin, SessionTask,
        TaskStage,
    };

    fn session_with_task(root: &str) -> Session {
        let mut session = Session::new("project", root);
        session.set_task(SessionTask::new(
            "objective",
            vec!["criteria".to_string()],
            root,
            Vec::new(),
        ));
        session
    }

    fn candidate(confidence: RetrievalConfidence, path: &str) -> RetrievalCandidate {
        RetrievalCandidate {
            kind: RetrievalCandidateKind::Symbol,
            path: path.to_string(),
            symbol: None,
            block_id: None,
            snippet: None,
            provenance: "test".to_string(),
            confidence,
            score: 0.0,
            estimated_tokens: None,
            origin: Some(RetrievalOrigin::Parsed),
            lifecycle: None,
        }
    }

    #[test]
    fn build_request_derives_role_and_representation_from_stage() {
        let mut session = session_with_task("/tmp/ws");
        let task = session.task.as_mut().unwrap();
        task.stage = TaskStage::Reviewing;

        let request = build_request(&session, vec!["a.rs".to_string()]);

        assert_eq!(request.objective, "objective");
        assert_eq!(request.stage, TaskStage::Reviewing);
        assert_eq!(request.workspace_root, "/tmp/ws");
        assert_eq!(request.role, opencode_types::MapRole::Project);
        assert_eq!(request.representation, RetrievalRepresentation::Review);
        assert_eq!(request.seed_files, vec!["a.rs".to_string()]);
        assert!(
            request.task_id.is_some(),
            "task id should flow into the request"
        );
        assert_eq!(
            request.plan_nodes.len(),
            2,
            "objective and completion criterion should project to plan nodes"
        );
    }

    #[test]
    fn review_threshold_drops_heuristic_candidates() {
        let response = RetrievalResponse {
            candidates: vec![
                candidate(RetrievalConfidence::Exact, "exact.rs"),
                candidate(RetrievalConfidence::High, "high.rs"),
                candidate(RetrievalConfidence::Medium, "medium.rs"),
                candidate(RetrievalConfidence::Low, "low.rs"),
            ],
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Review,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };

        let filtered = apply_inclusion_threshold(response);

        let paths: Vec<&str> = filtered
            .candidates
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        assert_eq!(paths, vec!["exact.rs", "high.rs"]);
    }

    #[test]
    fn implementation_threshold_keeps_heuristic_enrichment() {
        let response = RetrievalResponse {
            candidates: vec![candidate(RetrievalConfidence::Low, "low.rs")],
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Delta,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };

        let filtered = apply_inclusion_threshold(response);

        assert_eq!(filtered.candidates.len(), 1);
    }

    #[tokio::test]
    async fn retrieve_returns_candidates_for_existing_seed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "fn main() {}").unwrap();
        let session = session_with_task(&dir.path().to_string_lossy());

        let response = retrieve(
            &session,
            vec!["a.rs".to_string()],
            None,
            &WorkspaceIntelligencePolicy::generic_only(),
            None,
        )
        .await
        .expect("generic provider should succeed");

        assert_eq!(response.provider, "generic");
        assert_eq!(response.candidates.len(), 1);
        assert!(response.candidates[0].path.ends_with("a.rs"));
    }

    #[test]
    fn profile_budget_overrides_the_default_request_budget() {
        let session = session_with_task("/tmp/ws");
        let request = build_request_with_budget(&session, vec!["a.rs".to_string()], 123);
        assert_eq!(request.token_budget, Some(123));
    }

    #[test]
    fn profile_language_bound_excludes_other_languages() {
        let session = session_with_task("/tmp/ws");
        let mut profile = opencode_scopemux::qwen_experiment_profile();
        profile.languages = vec![SourceLanguage::Rust];

        let rust = build_request(&session, vec!["lib.rs".to_string()]);
        assert!(!profile_rejects_request(&profile, &rust));

        let python = build_request(&session, vec!["script.py".to_string()]);
        assert!(profile_rejects_request(&profile, &python));
    }

    #[test]
    fn repair_stage_carries_reopen_reason_into_plan_anchors() {
        let mut session = session_with_task("/tmp/ws");
        {
            let task = session.task.as_mut().unwrap();
            task.stage = TaskStage::Repairing;
            task.reopen_reason = Some("verification failed for `parse`".to_string());
            task.artifacts = vec!["src/parser.c".to_string()];
        }

        let request = build_request(&session, vec!["src/parser.c".to_string()]);

        assert_eq!(request.stage, TaskStage::Repairing);
        assert_eq!(request.representation, RetrievalRepresentation::Impact);
        assert_eq!(
            request.reopen_reason.as_deref(),
            Some("verification failed for `parse`")
        );

        let reopen = request
            .plan_nodes
            .iter()
            .find(|node| node.slug.starts_with("reopen-"))
            .expect("reopen reason should project a plan node");
        assert_eq!(reopen.kind, PlanNodeKind::RefactorOpportunity);
        assert!(reopen
            .rationale
            .as_deref()
            .is_some_and(|rationale| rationale.contains("verification failed")));
        assert_eq!(reopen.anchors, vec!["file:src/parser.c".to_string()]);

        assert!(
            request
                .plan_nodes
                .iter()
                .any(|node| node.slug == "objective"),
            "prior objective plan node should be retained"
        );
        assert!(
            request
                .plan_nodes
                .iter()
                .any(|node| node.slug == "criterion-1"),
            "prior criterion plan node should be retained"
        );
    }

    #[test]
    fn retrieval_context_reminder_respects_the_token_budget() {
        let candidates: Vec<RetrievalCandidate> = (0..12)
            .map(|index| RetrievalCandidate {
                kind: RetrievalCandidateKind::Symbol,
                path: format!("src/very/long/path/component_{index}.rs"),
                symbol: Some(format!("symbol_{index}")),
                block_id: None,
                snippet: Some("a reasonably long snippet of source text".to_string()),
                provenance: "scopemux: delta: parsed".to_string(),
                confidence: RetrievalConfidence::High,
                score: 0.5,
                estimated_tokens: Some(12),
                origin: Some(RetrievalOrigin::Parsed),
                lifecycle: None,
            })
            .collect();
        let response = RetrievalResponse {
            candidates,
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Delta,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };

        let reminder =
            retrieval_context_reminder(&response, 200).expect("budgeted map context should render");

        assert!(
            crate::compaction::CompactionEngine::estimate_tokens(&reminder) <= 200,
            "reminder must stay within the runtime token budget"
        );
        assert!(
            reminder.matches("\n- [").count() < 12,
            "budget should truncate the candidate list: {reminder}"
        );
    }

    #[test]
    fn retrieval_context_reminder_injects_bounded_source_snippets() {
        let mut header = candidate(
            RetrievalConfidence::High,
            "/home/matrillo/apps/c-cpp-projects/c-alpha-bank/include/account.h",
        );
        header.snippet = Some(
            "#pragma once #define DATA_FILE \"data/accounts.dat\" typedef struct { int accountNumber; char name[MAX_NAME]; double balance; } Account;"
                .to_string(),
        );
        let mut main = candidate(
            RetrievalConfidence::High,
            "/home/matrillo/apps/c-cpp-projects/c-alpha-bank/src/main.c",
        );
        main.snippet = Some(
            "int main() { printf(\"1. Create Account\\n\"); printf(\"2. View Accounts\\n\"); printf(\"3. Deposit\\n\"); printf(\"0. Exit\\n\"); }"
                .to_string(),
        );
        let mut tiny_header = candidate(
            RetrievalConfidence::High,
            "/home/matrillo/apps/c-cpp-projects/c-alpha-bank/include/database.h",
        );
        tiny_header.symbol = Some(tiny_header.path.clone());
        tiny_header.snippet = Some("// include/database.h".to_string());
        let mut tiny_utils = candidate(
            RetrievalConfidence::High,
            "/home/matrillo/apps/c-cpp-projects/c-alpha-bank/include/utils.h",
        );
        tiny_utils.symbol = Some(tiny_utils.path.clone());
        tiny_utils.snippet = Some("// include/utils.h".to_string());
        let mut account_c = candidate(
            RetrievalConfidence::High,
            "/home/matrillo/apps/c-cpp-projects/c-alpha-bank/src/account.c",
        );
        account_c.symbol = Some(account_c.path.clone());
        account_c.snippet = Some(
            "// src/account.c #include \"account.h\" void createAccount() { Account acc; FILE* fp = fopen(DATA_FILE, \"ab\"); if (!fp) { printf(\"Error opening file.\\n\"); return; } printf(\"Enter account number: \"); scanf(\"%d\", &acc.accountNumber); }"
                .to_string(),
        );
        let response = RetrievalResponse {
            candidates: vec![header, tiny_header, tiny_utils, account_c, main],
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Search,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };

        let reminder =
            retrieval_context_reminder(&response, 400).expect("snippets should be injected");
        assert!(reminder.contains("data/accounts.dat"));
        assert!(reminder.contains("Create Account"));
        assert!(reminder.contains("0. Exit"));
        assert!(reminder.contains("accountNumber"));
        assert!(
            !reminder.contains(
                "/home/matrillo/apps/c-cpp-projects/c-alpha-bank/include/database.h - scopemux: /home/matrillo/apps/c-cpp-projects/c-alpha-bank/include/database.h"
            ),
            "path-only provenance should not duplicate the candidate path"
        );
        assert!(
            crate::compaction::CompactionEngine::estimate_tokens(&reminder) <= 400,
            "reminder must stay within the runtime token budget"
        );
    }

    #[test]
    fn generic_provider_is_not_injected_into_the_prompt() {
        let response = RetrievalResponse {
            candidates: vec![candidate(RetrievalConfidence::High, "a.rs")],
            provider: "generic".to_string(),
            representation: RetrievalRepresentation::Search,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };

        assert!(retrieval_context_reminder(&response, 400).is_none());
    }

    #[test]
    fn stale_or_unknown_scopemux_response_requests_generic_fallback() {
        let stale = RetrievalResponse {
            candidates: Vec::new(),
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Search,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: Some(MapFreshness::Stale),
        };
        assert!(map_response_needs_generic_fallback(&stale));

        let mut unknown = stale.clone();
        unknown.freshness = Some(MapFreshness::Unknown);
        assert!(map_response_needs_generic_fallback(&unknown));

        let mut fresh = stale.clone();
        fresh.freshness = Some(MapFreshness::Fresh);
        assert!(!map_response_needs_generic_fallback(&fresh));

        let mut lagging = stale.clone();
        lagging.freshness = Some(MapFreshness::Lagging);
        assert!(!map_response_needs_generic_fallback(&lagging));

        let mut generic = stale.clone();
        generic.provider = "generic".to_string();
        assert!(!map_response_needs_generic_fallback(&generic));
    }

    #[test]
    fn fallback_reason_distinguishes_unsupported_from_unavailable() {
        let unsupported = RetrievalRequest {
            objective: "read the notes".to_string(),
            stage: TaskStage::Selected,
            workspace_root: "/tmp/ws".to_string(),
            seed_files: vec!["notes.md".to_string()],
            seed_symbols: Vec::new(),
            changed_files: Vec::new(),
            role: opencode_types::MapRole::Locate,
            representation: RetrievalRepresentation::Search,
            token_budget: Some(RETRIEVAL_TOKEN_BUDGET),
            task_id: None,
            reopen_reason: None,
            plan_nodes: Vec::new(),
        };
        assert_eq!(
            fallback_reason(&unsupported),
            RetrievalFallbackReason::UnsupportedLanguage
        );

        let supported = RetrievalRequest {
            seed_files: vec!["lib.rs".to_string()],
            ..unsupported
        };
        assert_eq!(
            fallback_reason(&supported),
            RetrievalFallbackReason::ProviderUnavailable
        );
    }

    #[tokio::test]
    async fn retrieve_uses_generic_for_non_local_models() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "fn main() {}").unwrap();
        let session = session_with_task(&dir.path().to_string_lossy());
        let model = ModelRef {
            provider_id: "deepseek".to_string(),
            model_id: "deepseek-flash".to_string(),
        };

        let response = retrieve(
            &session,
            vec!["a.rs".to_string()],
            Some(&model),
            &WorkspaceIntelligencePolicy::qwen_experiment(),
            None,
        )
        .await
        .expect("generic provider should succeed");

        assert_eq!(response.provider, "generic");
    }
    struct TimedOutMapProvider;

    #[async_trait::async_trait]
    impl RetrievalProvider for TimedOutMapProvider {
        fn name(&self) -> &str {
            "scopemux"
        }

        async fn retrieve(
            &self,
            _request: &RetrievalRequest,
        ) -> Result<RetrievalResponse, opencode_retrieval::RetrievalError> {
            Err(opencode_retrieval::RetrievalError::Unavailable(
                "workspace map unavailable: initial build timed out after 5000ms \
                 (freshness=unknown; build continues in background)"
                    .to_string(),
            ))
        }
    }

    #[test]
    fn text_only_request_derives_objective_from_prompt_text() {
        let session = Session::new("proj", "/tmp/ws");
        let request = build_request_with_prompt(
            &session,
            Vec::new(),
            400,
            Some("what is DATA_FILE defined as?"),
        );
        assert_eq!(request.objective, "what is DATA_FILE defined as?");
        assert!(request.seed_files.is_empty());
        assert_eq!(request.token_budget, Some(400));
    }

    #[test]
    fn task_request_keeps_objective_and_falls_back_when_empty() {
        let mut session = session_with_task("/tmp/ws");
        let request = build_request_with_prompt(&session, Vec::new(), 400, Some("prompt text"));
        assert_eq!(request.objective, "objective");

        session.task.as_mut().unwrap().objective = String::new();
        let request = build_request_with_prompt(&session, Vec::new(), 400, Some("prompt text"));
        assert_eq!(request.objective, "prompt text");
    }

    #[test]
    fn profile_language_bound_filters_text_only_candidates() {
        let mut profile = opencode_scopemux::qwen_experiment_profile();
        profile.languages = vec![SourceLanguage::Rust];
        let response = RetrievalResponse {
            candidates: vec![
                candidate(RetrievalConfidence::High, "/ws/lib.rs"),
                candidate(RetrievalConfidence::High, "/ws/account.h"),
            ],
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Search,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };
        let bounded = apply_profile_language_bound(response, &profile);
        assert_eq!(bounded.candidates.len(), 1);
        assert!(bounded.candidates[0].path.ends_with("lib.rs"));

        let mut excluded = RetrievalResponse {
            candidates: vec![candidate(RetrievalConfidence::High, "/ws/account.h")],
            provider: "scopemux".to_string(),
            representation: RetrievalRepresentation::Search,
            plan_signals: Vec::new(),
            provider_notes: Vec::new(),
            fallback_reason: None,
            freshness: None,
        };
        excluded = apply_profile_language_bound(excluded, &profile);
        assert!(excluded.candidates.is_empty());
        assert_eq!(
            excluded.fallback_reason,
            Some(RetrievalFallbackReason::UnsupportedLanguage)
        );
    }

    #[tokio::test]
    async fn text_only_retrieve_uses_generic_fallback_reason() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "fn main() {}").unwrap();
        let root = dir.path().to_string_lossy().to_string();
        let session = Session::new("proj", root);
        let model = ModelRef {
            provider_id: "deepseek".to_string(),
            model_id: "deepseek-flash".to_string(),
        };

        let response = retrieve_for_prompt(
            &session,
            Vec::new(),
            Some(&model),
            &WorkspaceIntelligencePolicy::qwen_experiment(),
            None,
            Some("where is main defined"),
        )
        .await
        .expect("generic provider should complete the turn");

        assert_eq!(response.provider, "generic");
        assert!(response.candidates.is_empty());
        assert_eq!(
            response.fallback_reason,
            Some(RetrievalFallbackReason::NoMatches)
        );
    }

    #[tokio::test]
    async fn timed_out_map_build_falls_back_to_generic_with_reason() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "fn main() {}").unwrap();
        let session = session_with_task(&dir.path().to_string_lossy());
        let request = build_request(&session, vec!["a.rs".to_string()]);

        let response = retrieve_from_provider(&TimedOutMapProvider, &request)
            .await
            .expect("generic fallback should complete the turn");

        assert_eq!(response.provider, "generic");
        assert_eq!(
            response.fallback_reason,
            Some(RetrievalFallbackReason::ProviderUnavailable)
        );
        assert!(
            response
                .provider_notes
                .iter()
                .any(|note| note.contains("timed out") && note.contains("freshness=unknown")),
            "fallback note should preserve the timeout reason: {:?}",
            response.provider_notes
        );
        assert_eq!(response.candidates.len(), 1);
    }
}
