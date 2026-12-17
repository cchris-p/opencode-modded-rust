//! `RetrievalProvider` adapter over the safe engine (`SCOPE-016`).
//!
//! The provider translates retrieval requests into engine queries and maps the
//! returned blocks into shared [`opencode_types::RetrievalCandidate`] evidence.
//! It owns no FFI pointer and makes no lifecycle, activation, prompt, or fallback
//! decisions.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use opencode_retrieval::{RetrievalError, RetrievalProvider};
use opencode_types::{
    RetrievalCandidate, RetrievalCandidateKind, RetrievalConfidence, RetrievalRequest,
};

use crate::engine::{
    candidate_from_block, confidence_from_score, search_hit_candidate, MapItemView, PlanNodeInput,
    SearchRequest,
};
use crate::supervisor::MapHandle;
use crate::{language_for_path, workspace_supported};

/// The native provider. See the module docs.
#[derive(Clone)]
pub struct ScopemuxProvider {
    exact_facts: Option<Arc<dyn opencode_retrieval::ExactFactProvider>>,
    build_timeout: Duration,
}

impl ScopemuxProvider {
    pub fn new() -> Self {
        Self {
            exact_facts: None,
            build_timeout: crate::supervisor::build_timeout_from_env(),
        }
    }

    /// Attach an optional exact-fact source (for example LSP-backed facts).
    pub fn with_exact_facts(
        exact_facts: Option<Arc<dyn opencode_retrieval::ExactFactProvider>>,
    ) -> Self {
        Self {
            exact_facts,
            build_timeout: crate::supervisor::build_timeout_from_env(),
        }
    }

    /// Override the bounded wait for the initial map build.
    pub fn with_build_timeout(mut self, build_timeout: Duration) -> Self {
        self.build_timeout = build_timeout;
        self
    }
}

impl Default for ScopemuxProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl RetrievalProvider for ScopemuxProvider {
    fn name(&self) -> &str {
        "scopemux"
    }

    async fn retrieve(
        &self,
        request: &RetrievalRequest,
    ) -> Result<opencode_types::RetrievalResponse, RetrievalError> {
        use opencode_types::RetrievalRepresentation;

        if !workspace_supported(request) {
            return Err(RetrievalError::Unavailable(
                "workspace language is not supported by scopemux-core".to_string(),
            ));
        }

        // INFRA-008: `scopemux-core` reads queries from disk. Embedded queries
        // are materialized into a per-build cache directory; a missing set is
        // an explicit unavailability, not a silent empty map.
        if crate::ensure_queries_dir().is_none() {
            return Err(RetrievalError::Unavailable(
                "scopemux_queries_missing: no usable Tree-sitter query directory".to_string(),
            ));
        }

        // Mixed-language workspaces degrade per file: supported files are parsed
        // and unsupported ones are skipped with explicit provenance rather than
        // failing the whole request.
        let unsupported: Vec<String> = request
            .seed_files
            .iter()
            .chain(request.changed_files.iter())
            .map(|p| p.strip_prefix("file://").unwrap_or(p).to_string())
            .filter(|p| language_for_path(p).is_none())
            .collect();

        let seeds: Vec<String> = request
            .seed_files
            .iter()
            .chain(request.changed_files.iter())
            .map(|p| p.strip_prefix("file://").unwrap_or(p).to_string())
            .filter(|p| language_for_path(p).is_some())
            .collect();

        // SCOPE-019: use the persistent per-workspace map instead of creating a
        // context per retrieval. BUG-116: never wait unbounded on a Tokio
        // worker; acquire off-runtime through spawn_blocking with a bounded
        // readiness timeout so an unready map degrades to generic retrieval
        // while the worker keeps building in the background.
        let registry = crate::shared_registry();
        let workspace_root = request.workspace_root.clone();
        let build_timeout = self.build_timeout;
        let map = tokio::task::spawn_blocking(move || {
            registry.acquire_with_timeout(&workspace_root, Some(build_timeout))
        })
        .await
        .map_err(|error| {
            RetrievalError::Unavailable(format!("scopemux map build task failed: {error}"))
        })?
        .map_err(|error| RetrievalError::Unavailable(error.to_string()))?;
        let freshness = map.freshness().state;

        // SCOPE-003: materialize the task's projected plan nodes into the map so
        // the delta/observability/duplicate slices can see target state.
        // SCOPE-004: select the representation the stage asked for.
        materialize_plan_nodes(&map, request);
        let candidates = match request.representation {
            RetrievalRepresentation::Search => search_candidates(&map, request, &seeds)?,
            RetrievalRepresentation::Delta => delta_candidates(&map, request)?,
            RetrievalRepresentation::Anchors => resolve_candidates(&map, request)?,
            RetrievalRepresentation::Observability => observability_candidates(&map, request)?,
            RetrievalRepresentation::Duplicates => duplicates_candidates(&map)?,
            RetrievalRepresentation::Impact => impact_candidates(&map, request)?,
            RetrievalRepresentation::Review => review_candidates(&map, request)?,
            RetrievalRepresentation::Reconcile => Vec::new(),
        };

        // Reconciliation evidence is always reported; the runtime decides
        // whether to act on it. It never advances task stage or completion.
        let plan_signals = reconcile_plan_nodes(&map);
        drop(map);

        // SCOPE-013: optional exact-fact enrichment at the anchors the map already
        // selected. Kept outside the engine block so no core pointer is held
        // across the await. Bounded, best-effort, and never required.
        let (candidates, mut provider_notes) =
            enrich_with_exact_facts(candidates, self.exact_facts.as_ref(), request).await;
        for path in &unsupported {
            provider_notes.push(format!("skipped unsupported language: {path}"));
        }
        let fallback_reason = candidates
            .is_empty()
            .then_some(opencode_types::RetrievalFallbackReason::NoMatches);

        Ok(opencode_types::RetrievalResponse {
            candidates,
            provider: self.name().to_string(),
            representation: request.representation,
            plan_signals,
            provider_notes,
            fallback_reason,
            freshness: Some(freshness),
        })
    }
}

/// Maximum exact-fact queries one retrieval request may issue. LSP is expensive at
/// scale; enrichment only follows anchors the map already selected.
const MAX_EXACT_FACT_ANCHORS: usize = 8;

/// Maximum raw search hits requested from the core per query.
///
/// The core can return the same block several times and emits relationship
/// placeholders with an empty file path; the provider deduplicates and caps the
/// candidate set after searching, so the raw bound is deliberately larger than
/// the final candidate cap.
const SEARCH_MAX_HITS: usize = 200;

/// Maximum derived search terms run for one objective.
const MAX_SEARCH_QUERIES: usize = 6;

/// Maximum ranked candidates returned for one search request.
const MAX_SEARCH_CANDIDATES: usize = 10;

/// Maximum ranked candidates retained from one file.
const MAX_CANDIDATES_PER_FILE: usize = 1;

/// Maximum source excerpt attached to one candidate for prompt injection.
const MAX_SNIPPET_CHARS: usize = 240;

/// Enrich map candidates with optional exact semantic facts at their anchors.
///
/// The map's heuristic candidates are the anchor set; LSP is asked only for a
/// definition at a bounded number of them. Exact results become `confidence = exact`
/// candidates with server provenance. No provider, an unsupported server, a timeout,
/// or a failure leaves the candidates unchanged and records a fallback note.
async fn enrich_with_exact_facts(
    mut candidates: Vec<opencode_types::RetrievalCandidate>,
    exact_facts: Option<&Arc<dyn opencode_retrieval::ExactFactProvider>>,
    request: &RetrievalRequest,
) -> (Vec<opencode_types::RetrievalCandidate>, Vec<String>) {
    use std::collections::HashSet;

    use opencode_retrieval::{ExactFactKind, ExactFactOutcome, ExactFactRequest};
    use opencode_types::{RetrievalCandidateKind, RetrievalConfidence, RetrievalOrigin};

    let Some(provider) = exact_facts else {
        return (candidates, Vec::new());
    };

    if !matches!(
        request.representation,
        opencode_types::RetrievalRepresentation::Search
            | opencode_types::RetrievalRepresentation::Anchors
            | opencode_types::RetrievalRepresentation::Impact
            | opencode_types::RetrievalRepresentation::Review
    ) {
        return (candidates, Vec::new());
    }

    let mut anchors: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for candidate in &candidates {
        let Some(symbol) = &candidate.symbol else {
            continue;
        };
        let path = candidate
            .path
            .strip_prefix("file://")
            .unwrap_or(&candidate.path)
            .to_string();
        if language_for_path(&path).is_none() {
            continue;
        }
        if seen.insert((path.clone(), symbol.clone())) {
            anchors.push((path, symbol.clone()));
        }
        if anchors.len() >= MAX_EXACT_FACT_ANCHORS {
            break;
        }
    }

    let mut notes = Vec::new();
    let mut added = HashSet::new();
    for (path, symbol) in anchors {
        let Some((line, character)) = symbol_anchor_position(&path, &symbol) else {
            continue;
        };
        let outcome = provider
            .exact_facts(ExactFactRequest {
                path: path.clone(),
                line,
                character,
                kind: ExactFactKind::Definition,
            })
            .await;
        match outcome {
            ExactFactOutcome::Exact(fact) => {
                for location in fact.locations {
                    if !added.insert((location.file.clone(), location.start_line)) {
                        continue;
                    }
                    candidates.push(opencode_types::RetrievalCandidate {
                        kind: RetrievalCandidateKind::Symbol,
                        path: location.file,
                        symbol: None,
                        block_id: None,
                        snippet: None,
                        provenance: format!(
                            "scopemux: exact definition for {symbol} at {path}:{line} (server: {})",
                            fact.server_id
                        ),
                        confidence: RetrievalConfidence::Exact,
                        score: 1.0,
                        estimated_tokens: None,
                        origin: Some(RetrievalOrigin::Parsed),
                        lifecycle: None,
                    });
                }
            }
            ExactFactOutcome::Unavailable { reason } => {
                notes.push(format!(
                    "exact semantic facts unavailable ({reason:?}); heuristic edges retained"
                ));
                break;
            }
        }
    }

    (candidates, notes)
}

/// Locate a symbol's first occurrence in a file for use as an LSP anchor. This is a
/// best-effort anchor for an already-selected map candidate, not a resolver.
fn symbol_anchor_position(path: &str, symbol: &str) -> Option<(u32, u32)> {
    let content = std::fs::read_to_string(path).ok()?;
    let name = symbol.rsplit("::").next().unwrap_or(symbol);
    let name = name.rsplit('.').next().unwrap_or(name);
    if name.is_empty() {
        return None;
    }
    for (line_index, line) in content.lines().enumerate() {
        if let Some(byte_index) = line.find(name) {
            let character = line[..byte_index].chars().count() as u32;
            return Some((line_index as u32, character));
        }
    }
    None
}

/// Search over the canonical InfoBlock registry (`Search` representation).
///
/// The core matches one literal term per query, so a multi-word prompt objective
/// is split into a small deterministic set of code-like terms and literal
/// fallbacks. Results from all queries are deduplicated, ranked, capped, and
/// enriched with bounded source snippets for prompt injection.
fn search_candidates(
    map: &MapHandle,
    request: &RetrievalRequest,
    seeds: &[String],
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let anchor_file = seeds.first().cloned();
    let queries = derive_search_queries(&request.objective);
    let queries = if queries.is_empty() {
        vec![String::new()]
    } else {
        queries
    };

    let mut merged: Vec<RetrievalCandidate> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for query in queries {
        let hits = map
            .search(SearchRequest {
                query,
                anchor_file: anchor_file.clone(),
                max_hits: SEARCH_MAX_HITS,
            })
            .map_err(|error| RetrievalError::Failed(error.to_string()))?;
        for hit in hits {
            let Some(candidate) = search_hit_candidate(hit) else {
                continue;
            };
            merge_search_candidate(&mut merged, &mut index, candidate);
        }
    }

    let mut candidates = rank_and_cap_candidates(merged);
    attach_snippets(
        &mut candidates,
        &request.workspace_root,
        &request.seed_files,
    );
    Ok(candidates)
}

/// Merge one search candidate into the deduplicated result set.
///
/// Relationship placeholders with an empty path are discarded; duplicate block
/// hits keep the highest score without changing first-seen order.
fn merge_search_candidate(
    merged: &mut Vec<RetrievalCandidate>,
    index: &mut HashMap<String, usize>,
    candidate: RetrievalCandidate,
) {
    if candidate.path.trim().is_empty() {
        return;
    }
    let key = candidate_key(&candidate);
    match index.get(&key) {
        Some(&existing) => {
            if candidate.score > merged[existing].score {
                merged[existing] = candidate;
            }
        }
        None => {
            index.insert(key, merged.len());
            merged.push(candidate);
        }
    }
}

/// Stable deduplication key for a retrieval candidate.
fn candidate_key(candidate: &RetrievalCandidate) -> String {
    format!(
        "{}|{}|{}",
        candidate.path,
        candidate.block_id.as_deref().unwrap_or(""),
        candidate.symbol.as_deref().unwrap_or("")
    )
}

/// Confidence ordering used only for deterministic ranking.
fn candidate_confidence_rank(confidence: RetrievalConfidence) -> u8 {
    match confidence {
        RetrievalConfidence::Exact => 4,
        RetrievalConfidence::High => 3,
        RetrievalConfidence::Medium => 2,
        RetrievalConfidence::Low => 1,
    }
}

/// Rank search candidates and cap both total count and per-file repetition.
fn rank_and_cap_candidates(mut candidates: Vec<RetrievalCandidate>) -> Vec<RetrievalCandidate> {
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| {
                candidate_confidence_rank(b.confidence)
                    .cmp(&candidate_confidence_rank(a.confidence))
            })
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.block_id.cmp(&b.block_id))
    });

    let mut per_file: HashMap<String, usize> = HashMap::new();
    let mut kept = Vec::new();
    for candidate in candidates {
        if kept.len() >= MAX_SEARCH_CANDIDATES {
            break;
        }
        let file = candidate
            .path
            .strip_prefix("file://")
            .unwrap_or(&candidate.path)
            .to_string();
        let count = per_file.entry(file).or_insert(0);
        if *count >= MAX_CANDIDATES_PER_FILE {
            continue;
        }
        *count += 1;
        kept.push(candidate);
    }
    kept
}

/// Split a prompt/task objective into a bounded deterministic set of search terms.
///
/// The native search matches a single literal term, so code-like tokens
/// (`DATA_FILE`, `c-alpha-bank`, `Account`) are tried first; short natural
/// language fallbacks are appended when present. Stopwords and generic
/// instruction words are skipped.
fn derive_search_queries(objective: &str) -> Vec<String> {
    const STOPWORDS: &[&str] = &[
        "without",
        "attaching",
        "any",
        "files",
        "file",
        "and",
        "or",
        "but",
        "calling",
        "call",
        "tools",
        "tool",
        "from",
        "workspace",
        "context",
        "alone",
        "project",
        "program",
        "present",
        "numbered",
        "defined",
        "fields",
        "field",
        "struct",
        "the",
        "a",
        "an",
        "in",
        "on",
        "at",
        "by",
        "with",
        "to",
        "of",
        "for",
        "as",
        "is",
        "are",
        "was",
        "were",
        "be",
        "been",
        "being",
        "this",
        "that",
        "these",
        "those",
        "it",
        "its",
        "you",
        "your",
        "we",
        "our",
        "they",
        "their",
        "i",
        "me",
        "my",
        "can",
        "could",
        "should",
        "would",
        "will",
        "shall",
        "do",
        "does",
        "did",
        "done",
        "have",
        "has",
        "had",
        "not",
        "no",
        "what",
        "which",
        "who",
        "whom",
        "where",
        "when",
        "why",
        "how",
        "num",
        "about",
        "into",
        "over",
        "under",
        "then",
        "than",
        "there",
        "here",
    ];

    let mut seen = HashSet::new();
    let mut code_tokens = Vec::new();
    let mut text_tokens = Vec::new();
    for raw in objective.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';'
                    | ':'
                    | '?'
                    | '!'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '"'
                    | '\''
                    | '`'
                    | '<'
                    | '>'
            )
    }) {
        let token = raw.trim_matches(|c: char| matches!(c, '@' | '.' | '*' | '#' | '^' | '&'));
        if token.len() < 2 || !token.chars().any(|c| c.is_alphanumeric()) {
            continue;
        }
        if token.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let lowered = token.to_ascii_lowercase();
        if STOPWORDS.contains(&lowered.as_str()) || !seen.insert(lowered) {
            continue;
        }
        if is_code_like_token(token) {
            code_tokens.push(token.to_string());
        } else {
            text_tokens.push(token.to_string());
        }
    }

    let mut queries = code_tokens;
    queries.extend(text_tokens);
    queries.truncate(MAX_SEARCH_QUERIES);
    queries
}

fn is_code_like_token(token: &str) -> bool {
    let has_underscore = token.contains('_');
    let has_hyphen = token.contains('-') && token.chars().any(|c| c.is_alphanumeric());
    let has_internal_dot = token.contains('.') && !token.starts_with('.') && !token.ends_with('.');
    let has_slash = token.contains('/');
    let uppercase = token.chars().filter(|c| c.is_ascii_uppercase()).count();
    let has_upper_after_first = token.chars().skip(1).any(|c| c.is_ascii_uppercase());
    let has_digit = token.chars().any(|c| c.is_ascii_digit());
    let first_upper = token.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    has_underscore
        || has_hyphen
        || has_internal_dot
        || has_slash
        || has_upper_after_first
        || uppercase >= 2
        || has_digit
        || (first_upper && token.len() >= 3)
}

/// Attach bounded source excerpts to candidates that are not already attached.
fn attach_snippets(
    candidates: &mut [RetrievalCandidate],
    workspace_root: &str,
    seed_files: &[String],
) {
    let attached: HashSet<String> = seed_files
        .iter()
        .map(|path| resolve_candidate_path(workspace_root, path))
        .collect();
    for candidate in candidates {
        if candidate.snippet.is_some() {
            continue;
        }
        let path = resolve_candidate_path(workspace_root, &candidate.path);
        if attached.contains(&path) {
            continue;
        }
        candidate.snippet = source_snippet(&path, candidate);
    }
}

fn resolve_candidate_path(workspace_root: &str, path: &str) -> String {
    let path = path.strip_prefix("file://").unwrap_or(path);
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_string_lossy().into_owned()
    } else {
        Path::new(workspace_root)
            .join(path)
            .to_string_lossy()
            .into_owned()
    }
}

fn source_snippet(path: &str, candidate: &RetrievalCandidate) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let kept: Vec<&str> = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with("#include"))
        .collect();
    let normalized = kept.join(" ");
    let normalized: String = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    let chars: Vec<char> = normalized.chars().collect();
    if chars.len() <= MAX_SNIPPET_CHARS {
        return Some(normalized);
    }

    let is_file_candidate = candidate.kind == RetrievalCandidateKind::File
        || candidate
            .block_id
            .as_deref()
            .is_some_and(|id| id.starts_with("file:"));
    let symbol = candidate.symbol.as_deref().map(|symbol| {
        let symbol = symbol.rsplit("::").next().unwrap_or(symbol);
        symbol.rsplit('.').next().unwrap_or(symbol)
    });

    let match_char = if is_file_candidate {
        0
    } else {
        symbol
            .filter(|symbol| !symbol.is_empty())
            .and_then(|symbol| normalized.find(symbol))
            .map(|byte_index| normalized[..byte_index].chars().count())
            .unwrap_or(0)
    };
    let start = if match_char > MAX_SNIPPET_CHARS / 2 {
        match_char - MAX_SNIPPET_CHARS / 2
    } else {
        0
    };
    let end = (start + MAX_SNIPPET_CHARS).min(chars.len());
    Some(chars[start..end].iter().collect())
}

/// Delta between current (parsed) and target (planned) state (`Delta`).
fn delta_candidates(
    map: &MapHandle,
    request: &RetrievalRequest,
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let entries = map
        .delta(
            request.task_id.clone(),
            stage_label(&request.stage).to_string(),
        )
        .map_err(|error| RetrievalError::Failed(error.to_string()))?;
    let mut candidates = Vec::new();
    for entry in entries {
        let label = match entry.kind {
            0 => "delta add",
            1 => "delta change",
            2 => "delta remove",
            3 => "delta reuse",
            _ => "delta",
        };
        let provenance = if entry.provenance.is_empty() {
            format!("scopemux: {label}")
        } else {
            format!("scopemux: {label}: {}", entry.provenance)
        };
        let confidence = confidence_from_score(entry.confidence);
        if let Some(block) = entry.block {
            if let Some(candidate) =
                candidate_from_block(block, provenance, confidence, entry.confidence, None)
            {
                candidates.push(candidate);
            }
        }
    }
    Ok(candidates)
}

/// Seed nodes and anchors resolved for a task and stage (`Anchors`).
fn resolve_candidates(
    map: &MapHandle,
    request: &RetrievalRequest,
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let items = map
        .resolve(
            request.task_id.clone(),
            stage_label(&request.stage).to_string(),
        )
        .map_err(|error| RetrievalError::Failed(error.to_string()))?;
    Ok(map_query_candidates(items))
}

/// Observability blocks attached to anchored symbols (`Observability`).
///
/// Symbols come from the request's explicit `seed_symbols` plus the projected
/// symbols of its plan nodes, so a review slice can resolve the symbol a task
/// intends to touch to its observability points and covering tests.
fn observability_candidates(
    map: &MapHandle,
    request: &RetrievalRequest,
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let mut symbols = request.seed_symbols.clone();
    for draft in &request.plan_nodes {
        if let Some(symbol) = &draft.projected_symbol {
            if !symbols.contains(symbol) {
                symbols.push(symbol.clone());
            }
        }
    }

    let mut candidates = Vec::new();
    for symbol in &symbols {
        let items = map
            .observability(symbol.clone())
            .map_err(|error| RetrievalError::Failed(error.to_string()))?;
        candidates.extend(map_query_candidates(items));
    }
    Ok(candidates)
}

/// Duplicate/refactor-opportunity clusters (`Duplicates`).
fn duplicates_candidates(
    map: &MapHandle,
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let items = map
        .duplicates(None)
        .map_err(|error| RetrievalError::Failed(error.to_string()))?;
    Ok(map_query_candidates(items))
}

/// Impact of changed files: their blocks plus anchored plans (`Impact`).
fn impact_candidates(
    map: &MapHandle,
    request: &RetrievalRequest,
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let files: Vec<String> = request
        .changed_files
        .iter()
        .map(|p| p.strip_prefix("file://").unwrap_or(p).to_string())
        .collect();
    let items = map
        .change_impact(files)
        .map_err(|error| RetrievalError::Failed(error.to_string()))?;
    Ok(map_query_candidates(items))
}

/// Composed review slice: delta, then duplicates and observability (`Review`).
fn review_candidates(
    map: &MapHandle,
    request: &RetrievalRequest,
) -> Result<Vec<opencode_types::RetrievalCandidate>, RetrievalError> {
    let mut candidates = delta_candidates(map, request)?;
    candidates.extend(duplicates_candidates(map)?);
    candidates.extend(observability_candidates(map, request)?);

    // Keep the first occurrence of each (path, symbol, provenance) triple so a
    // node reached by more than one slice is not duplicated.
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|candidate| {
        seen.insert((
            candidate.path.clone(),
            candidate.symbol.clone(),
            candidate.provenance.clone(),
        ))
    });
    Ok(candidates)
}

/// Convert map query items into candidates.
fn map_query_candidates(items: Vec<MapItemView>) -> Vec<opencode_types::RetrievalCandidate> {
    use opencode_types::RetrievalCandidateKind;

    let mut candidates = Vec::new();
    for item in items {
        let provenance = if item.provenance.is_empty() {
            format!("scopemux: {}", item.reason)
        } else {
            format!("scopemux: {}: {}", item.reason, item.provenance)
        };
        // `4` is `PROJECT_MAP_QUERY_DUPLICATES`; `5` is
        // `PROJECT_MAP_QUERY_OBSERVABILITY` in `ProjectMapQueryKind`.
        let kind_override = match item.kind {
            4 => Some(RetrievalCandidateKind::RefactorOpportunity),
            5 => Some(RetrievalCandidateKind::Observability),
            _ => None,
        };
        let confidence = confidence_from_score(item.confidence);
        if let Some(block) = item.block {
            if let Some(candidate) = candidate_from_block(
                block,
                provenance,
                confidence,
                item.confidence,
                kind_override,
            ) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}

/// Runtime stage label recorded on map requests (not interpreted by the core).
fn stage_label(stage: &opencode_types::TaskStage) -> &'static str {
    use opencode_types::TaskStage;
    match stage {
        TaskStage::Selected => "selected",
        TaskStage::ContextPrepared => "context_prepared",
        TaskStage::Implementing => "implementing",
        TaskStage::Verifying => "verifying",
        TaskStage::Reviewing => "reviewing",
        TaskStage::Repairing => "repairing",
        TaskStage::Completed => "completed",
    }
}

/// Materialize projected plan nodes into the persistent map. Best-effort: a
/// malformed draft is skipped rather than failing retrieval.
fn materialize_plan_nodes(map: &MapHandle, request: &RetrievalRequest) {
    use opencode_types::stage_lifecycle;

    if request.plan_nodes.is_empty() {
        return;
    }

    let task_id = request
        .task_id
        .clone()
        .unwrap_or_else(|| "task".to_string());
    let provenance = format!("task:{task_id}:{:?}", request.stage).to_lowercase();
    let lifecycle = stage_lifecycle(&request.stage).as_ffi();

    for draft in &request.plan_nodes {
        let input = PlanNodeInput {
            slug: draft.slug.clone(),
            kind: draft.kind.as_ffi(),
            title: draft.title.clone(),
            desired_shape: draft.desired_shape.clone(),
            rationale: draft.rationale.clone(),
            projected_symbol: draft.projected_symbol.clone(),
            file_path: draft.file_path.clone(),
            provenance: Some(provenance.clone()),
            lifecycle,
            anchors: draft.anchors.clone(),
        };
        let _ = map.materialize_plan_node(task_id.clone(), input);
    }
}

/// Reconcile materialized plan nodes against parsed state and report evidence.
/// The runtime decides whether to act; this never advances stage or completion.
fn reconcile_plan_nodes(map: &MapHandle) -> Vec<opencode_types::PlanReconciliationSignal> {
    use opencode_types::{PlanLifecycle, PlanReconciliationSignal, ReAnchorResult};

    let signals: Vec<PlanReconciliationSignal> = map
        .reconcile_plan_nodes()
        .unwrap_or_default()
        .into_iter()
        .map(|entry| PlanReconciliationSignal {
            plan_node_id: entry.plan_node_id,
            previous: PlanLifecycle::from_ffi(entry.previous_lifecycle),
            current: PlanLifecycle::from_ffi(entry.new_lifecycle),
        })
        .collect();

    // Record the measurement only; the runtime decides whether to re-plan.
    if !signals.is_empty() {
        let result = if signals
            .iter()
            .any(|signal| signal.current == PlanLifecycle::Conflict)
        {
            ReAnchorResult::Shifted
        } else if signals
            .iter()
            .any(|signal| signal.current == PlanLifecycle::Stale)
        {
            ReAnchorResult::Missing
        } else {
            ReAnchorResult::Anchored
        };
        map.record_re_anchor(result);
    }

    signals
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::engine::native_test_lock;
    use crate::{
        default_provider, language_for_path, model_scope_enabled, provider_for, workspace_supported,
    };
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

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_provider_handles_absolute_file_seed() {
        // Regression: real prompts pass absolute `file://` seeds with an empty
        // objective. The core's search-index text builder must grow for
        // absolute paths and node content instead of failing.
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.rs");
        std::fs::write(&file, "pub fn helper(v: u32) -> u32 {\n    v + 1\n}\n").unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec![]);
        req.seed_files = vec![format!("file://{}", file.display())];
        req.objective = String::new();
        req.changed_files = Vec::new();

        let response = ScopemuxProvider::new()
            .retrieve(&req)
            .await
            .expect("scopemux retrieve should succeed for an absolute file seed");
        assert_eq!(response.provider, "scopemux");
        assert!(
            !response.candidates.is_empty(),
            "expected at least one candidate for an absolute file seed"
        );
    }

    fn write_large_workspace(dir: &std::path::Path) {
        let mut source = String::new();
        for index in 0..1_000 {
            source.push_str(&format!(
                "int generated_{index}(void) {{ return {index}; }}\n"
            ));
        }
        std::fs::write(dir.join("large.c"), source).unwrap();
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_slow_map_build_times_out_with_freshness_and_continues_background() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write_large_workspace(dir.path());
        let root = dir.path().to_string_lossy().to_string();
        let mut req = request(&root, vec!["large.c"]);
        req.objective = "generated_999".to_string();

        let provider = ScopemuxProvider::new().with_build_timeout(Duration::ZERO);
        let error = provider
            .retrieve(&req)
            .await
            .expect_err("an unready map must not block the turn indefinitely");
        let message = error.to_string();
        assert!(
            message.contains("timed out") && message.contains("freshness=unknown"),
            "timeout should carry the bounded reason and unknown freshness: {message}"
        );

        // The worker keeps building off-path; a later retrieval can use the map.
        let map = crate::shared_registry()
            .acquire_with_timeout(&root, Some(Duration::from_secs(30)))
            .expect("background build should become ready for a later turn");
        assert_eq!(map.freshness().state, opencode_types::MapFreshness::Fresh);
        let response = ScopemuxProvider::new()
            .retrieve(&req)
            .await
            .expect("a ready map should serve the later retrieval");
        assert_eq!(response.provider, "scopemux");
        assert!(!response.candidates.is_empty());
    }

    #[cfg(feature = "native")]
    #[tokio::test(flavor = "current_thread")]
    async fn native_retrieval_wait_runs_off_the_tokio_runtime_thread() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        write_large_workspace(dir.path());
        let root = dir.path().to_string_lossy().to_string();
        let req = request(&root, vec!["large.c"]);

        let retrieve_done = Arc::new(AtomicBool::new(false));
        let done_flag = retrieve_done.clone();
        let provider = ScopemuxProvider::new();
        let request_for_task = req.clone();
        let retrieval = tokio::spawn(async move {
            let result = provider.retrieve(&request_for_task).await;
            done_flag.store(true, Ordering::SeqCst);
            result
        });
        let observer_flag = retrieve_done.clone();
        let observed_done = tokio::spawn(async move { observer_flag.load(Ordering::SeqCst) })
            .await
            .unwrap();
        let result = retrieval.await.unwrap();
        assert!(
            result.is_ok(),
            "the background build should finish in time: {result:?}"
        );
        assert!(
            !observed_done,
            "map retrieval blocked the Tokio runtime thread while waiting for the build"
        );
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
    fn workspace_supported_requires_a_supported_seed() {
        assert!(!workspace_supported(&request("/ws", vec!["notes.txt"])));
        assert!(workspace_supported(&request("/ws", vec!["lib.rs"])));
        assert!(workspace_supported(&request(
            "/ws",
            vec!["lib.rs", "main.c"]
        )));
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_provider_returns_candidates_for_c_file() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.objective = "add".to_string();
        let response = ScopemuxProvider::new()
            .retrieve(&req)
            .await
            .expect("scopemux retrieve should succeed for a C workspace");

        assert_eq!(response.provider, "scopemux");
        assert!(
            !response.candidates.is_empty(),
            "expected at least one scopemux candidate"
        );
        assert!(
            response
                .candidates
                .iter()
                .all(|candidate| candidate.origin == Some(opencode_types::RetrievalOrigin::Parsed)),
            "parsed facts should be labeled with parsed origin"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_provider_returns_candidates_for_rust_file() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub struct Worker {\n    pub count: u32,\n}\n\npub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["lib.rs"]);
        req.objective = "add".to_string();
        let response = ScopemuxProvider::new()
            .retrieve(&req)
            .await
            .expect("scopemux retrieve should succeed for a Rust workspace");

        assert_eq!(response.provider, "scopemux");
        assert!(
            !response.candidates.is_empty(),
            "expected at least one scopemux candidate for a Rust file"
        );
        assert!(
            response
                .candidates
                .iter()
                .all(|candidate| candidate.origin == Some(opencode_types::RetrievalOrigin::Parsed)),
            "parsed facts should be labeled with parsed origin"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_provider_reports_plan_reconciliation_evidence() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{PlanLifecycle, PlanNodeDraft, PlanNodeKind};

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.objective = "add".to_string();
        req.task_id = Some("task_plan".to_string());
        req.plan_nodes = vec![
            PlanNodeDraft {
                slug: "implemented".to_string(),
                kind: PlanNodeKind::ModifySymbol,
                title: "implement add".to_string(),
                desired_shape: None,
                rationale: None,
                projected_symbol: Some("add".to_string()),
                file_path: None,
                anchors: Vec::new(),
            },
            PlanNodeDraft {
                slug: "stale".to_string(),
                kind: PlanNodeKind::Remove,
                title: "remove legacy".to_string(),
                desired_shape: None,
                rationale: None,
                projected_symbol: None,
                file_path: None,
                anchors: vec!["sym:does_not_exist".to_string()],
            },
        ];

        let response = ScopemuxProvider::new()
            .retrieve(&req)
            .await
            .expect("scopemux retrieve should succeed");

        let implemented = response
            .plan_signals
            .iter()
            .find(|signal| signal.plan_node_id == "plan:task_plan:implemented")
            .expect("projected symbol present in parsed state should emit a signal");
        assert_eq!(implemented.current, PlanLifecycle::Implemented);
        assert_eq!(implemented.previous, PlanLifecycle::InProgress);

        let stale = response
            .plan_signals
            .iter()
            .find(|signal| signal.plan_node_id == "plan:task_plan:stale")
            .expect("vanished anchor should emit a divergence signal");
        assert!(stale.current.is_divergence());
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_plan_reconciliation_records_reanchor_measurement() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{PlanNodeDraft, PlanNodeKind};

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.objective = "add".to_string();
        req.task_id = Some("task_reanchor".to_string());
        req.plan_nodes = vec![PlanNodeDraft {
            slug: "vanished".to_string(),
            kind: PlanNodeKind::Remove,
            title: "remove legacy".to_string(),
            desired_shape: None,
            rationale: None,
            projected_symbol: None,
            file_path: None,
            anchors: vec!["sym:does_not_exist".to_string()],
        }];

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();
        assert!(
            response
                .plan_signals
                .iter()
                .any(|signal| signal.current.is_divergence()),
            "vanished anchor should emit a divergence signal"
        );

        let map = crate::shared_registry()
            .acquire(&req.workspace_root)
            .unwrap();
        assert!(
            map.freshness().re_anchor.is_some(),
            "reconciliation should record a re-anchor measurement"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_delta_slice_returns_projected_entries() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{
            PlanNodeDraft, PlanNodeKind, RetrievalOrigin, RetrievalRepresentation,
        };

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.stage = TaskStage::ContextPrepared;
        req.role = MapRole::Slice;
        req.representation = RetrievalRepresentation::Delta;
        req.task_id = Some("task_delta".to_string());
        req.plan_nodes = vec![PlanNodeDraft {
            slug: "new-helper".to_string(),
            kind: PlanNodeKind::NewSymbol,
            title: "add a helper".to_string(),
            desired_shape: Some("fn helper()".to_string()),
            rationale: Some("objective".to_string()),
            projected_symbol: Some("helper".to_string()),
            file_path: None,
            anchors: Vec::new(),
        }];

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert_eq!(response.representation, RetrievalRepresentation::Delta);
        assert!(
            !response.candidates.is_empty(),
            "delta slice should report the projected change"
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.provenance.contains("delta")),
            "delta entries should carry delta provenance: {:?}",
            response.candidates
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.origin == Some(RetrievalOrigin::Planned)),
            "the projected node should be labeled planned"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_repair_slice_reanchors_reopen_reason() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{
            MapRole, PlanNodeDraft, PlanNodeKind, RetrievalOrigin, RetrievalRepresentation,
        };

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let add_path = dir.path().join("add.c").to_string_lossy().to_string();
        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.stage = TaskStage::Repairing;
        req.role = MapRole::Project;
        req.representation = RetrievalRepresentation::Impact;
        req.changed_files = vec![add_path.clone()];
        req.reopen_reason = Some("verification failed for `add`".to_string());
        req.task_id = Some("task_repair".to_string());
        req.plan_nodes = vec![
            PlanNodeDraft {
                slug: "objective".to_string(),
                kind: PlanNodeKind::ModifySymbol,
                title: "add".to_string(),
                desired_shape: None,
                rationale: Some("objective: add".to_string()),
                projected_symbol: Some("add".to_string()),
                file_path: Some(add_path.clone()),
                anchors: vec![format!("file:{add_path}")],
            },
            PlanNodeDraft {
                slug: "reopen-verification-failed-for-add".to_string(),
                kind: PlanNodeKind::RefactorOpportunity,
                title: "verification failed for `add`".to_string(),
                desired_shape: None,
                rationale: Some("reopen: verification failed for `add`".to_string()),
                projected_symbol: None,
                file_path: Some(add_path.clone()),
                anchors: vec![format!("file:{add_path}")],
            },
        ];

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert_eq!(response.representation, RetrievalRepresentation::Impact);
        assert!(
            !response.candidates.is_empty(),
            "repair slice should re-anchor the reopen reason"
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.path.ends_with("add.c")),
            "repair slice should include the affected anchor: {:?}",
            response.candidates
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.provenance.contains("changed file")),
            "repair slice should carry changed-file impact provenance: {:?}",
            response.candidates
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.origin == Some(RetrievalOrigin::Planned)),
            "prior plan nodes anchored to the changed file should surface: {:?}",
            response.candidates
        );
        assert!(
            response
                .plan_signals
                .iter()
                .any(|signal| signal.plan_node_id.ends_with(":objective")),
            "the realized objective should still reconcile: {:?}",
            response.plan_signals
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_mixed_language_workspace_degrades_per_file() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.md"), "# notes\n").unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c", "notes.md"]);
        req.objective = "add".to_string();

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert!(
            !response.candidates.is_empty(),
            "supported files should still produce map candidates"
        );
        assert!(
            response
                .candidates
                .iter()
                .all(|candidate| !candidate.path.ends_with("notes.md")),
            "prose must not be parsed as code: {:?}",
            response.candidates
        );
        assert!(
            response
                .provider_notes
                .iter()
                .any(|note| note.contains("skipped unsupported language: notes.md")),
            "unsupported files should carry explicit provenance: {:?}",
            response.provider_notes
        );
        assert_eq!(response.fallback_reason, None);
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_supported_workspace_with_no_matches_reports_no_matches() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.representation = RetrievalRepresentation::Reconcile;

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert!(response.candidates.is_empty());
        assert_eq!(
            response.fallback_reason,
            Some(opencode_types::RetrievalFallbackReason::NoMatches)
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_search_uses_the_persistent_whole_workspace_registry() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.c"), "int alpha(void) { return 1; }\n").unwrap();
        std::fs::write(dir.path().join("b.c"), "int beta(void) { return 2; }\n").unwrap();

        // The provider now queries the persistent whole-workspace map, so a
        // file on disk is visible even when it is not an explicit seed.
        let mut req = request(&dir.path().to_string_lossy(), vec!["a.c"]);
        req.objective = "beta".to_string();
        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.path.ends_with("b.c")),
            "the persistent map must include unseeded workspace files: {:?}",
            response.candidates
        );

        // Repeated retrieval reuses the same map entry (no per-call context).
        let root = dir.path().to_string_lossy().to_string();
        let first = crate::shared_registry().acquire(&root).unwrap();
        let second = crate::shared_registry().acquire(&root).unwrap();
        assert!(
            first.is_same_map(&second),
            "provider retrieval must reuse one persistent map per workspace"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_text_only_search_finds_workspace_files_without_seeds() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("account.h"),
            "#pragma once\n#define DATA_FILE \"data/accounts.dat\"\ntypedef struct {\n    int accountNumber;\n    char name[50];\n    double balance;\n} Account;\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("main.c"),
            "int main(void) {\n    printf(\"1. Create Account\\n\");\n    printf(\"2. View Accounts\\n\");\n    printf(\"3. Deposit\\n\");\n    printf(\"0. Exit\\n\");\n    return 0;\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("account.c"),
            "void createAccount(void) { FILE *fp = fopen(DATA_FILE, \"ab\"); }\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec![]);
        req.objective =
            "Without attaching any files: what is DATA_FILE, what are struct Account fields, and what menu options exist?"
                .to_string();

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert_eq!(response.provider, "scopemux");
        assert!(!response.candidates.is_empty());
        assert!(response
            .candidates
            .iter()
            .any(|candidate| candidate.path.ends_with("account.h")));
        assert!(response
            .candidates
            .iter()
            .any(|candidate| candidate.path.ends_with("main.c")));
        let unique: std::collections::HashSet<&str> = response
            .candidates
            .iter()
            .map(|candidate| candidate.path.as_str())
            .collect();
        assert_eq!(
            unique.len(),
            response.candidates.len(),
            "search candidates should be one per file after dedupe/cap"
        );
        assert!(response.candidates.len() <= MAX_SEARCH_CANDIDATES);
        let header = response
            .candidates
            .iter()
            .find(|candidate| candidate.path.ends_with("account.h"))
            .unwrap();
        assert!(header
            .snippet
            .as_deref()
            .is_some_and(|snippet| snippet.contains("data/accounts.dat")));
        let main = response
            .candidates
            .iter()
            .find(|candidate| candidate.path.ends_with("main.c"))
            .unwrap();
        assert!(main
            .snippet
            .as_deref()
            .is_some_and(|snippet| snippet.contains("Create Account")));
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_duplicates_slice_flags_matching_symbols() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{RetrievalCandidateKind, RetrievalRepresentation};

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.c"),
            "int dup(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("b.c"),
            "int dup(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["a.c", "b.c"]);
        req.representation = RetrievalRepresentation::Duplicates;

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert_eq!(response.representation, RetrievalRepresentation::Duplicates);
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.kind == RetrievalCandidateKind::RefactorOpportunity),
            "matching symbols should be flagged as a refactor opportunity"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_observability_slice_resolves_symbol_points() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{PlanNodeDraft, PlanNodeKind, RetrievalCandidateKind};

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("add.c"),
            "int add(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["add.c"]);
        req.representation = RetrievalRepresentation::Observability;
        req.seed_symbols = vec!["add".to_string()];
        req.task_id = Some("task_obs".to_string());
        req.plan_nodes = vec![PlanNodeDraft {
            slug: "observe-add".to_string(),
            kind: PlanNodeKind::ObservabilityPoint,
            title: "log add inputs".to_string(),
            desired_shape: None,
            rationale: Some("debugging".to_string()),
            projected_symbol: Some("add".to_string()),
            file_path: None,
            anchors: Vec::new(),
        }];

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert_eq!(
            response.representation,
            RetrievalRepresentation::Observability
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.kind == RetrievalCandidateKind::Observability),
            "observability plan node anchored to the symbol should resolve: {:?}",
            response.candidates
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn native_review_slice_composes_delta_and_duplicates() {
        use opencode_retrieval::RetrievalProvider;
        use opencode_types::{PlanNodeDraft, PlanNodeKind, RetrievalCandidateKind};

        let _guard = native_test_lock();

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.c"),
            "int dup(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("b.c"),
            "int dup(int a, int b) {\n  return a + b;\n}\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["a.c", "b.c"]);
        req.stage = TaskStage::Reviewing;
        req.role = MapRole::Project;
        req.representation = RetrievalRepresentation::Review;
        req.task_id = Some("task_review".to_string());
        req.plan_nodes = vec![PlanNodeDraft {
            slug: "modify-dup".to_string(),
            kind: PlanNodeKind::ModifySymbol,
            title: "change dup".to_string(),
            desired_shape: None,
            rationale: Some("criterion".to_string()),
            projected_symbol: Some("dup".to_string()),
            file_path: None,
            anchors: Vec::new(),
        }];

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert_eq!(response.representation, RetrievalRepresentation::Review);
        assert!(
            !response.candidates.is_empty(),
            "review slice should compose delta and duplicate signals"
        );
        assert!(
            response
                .candidates
                .iter()
                .any(|candidate| candidate.kind == RetrievalCandidateKind::RefactorOpportunity),
            "review slice should include duplicate/refactor flags: {:?}",
            response.candidates
        );
    }

    fn test_candidate(
        path: &str,
        symbol: Option<&str>,
        block_id: Option<&str>,
        score: f32,
        kind: RetrievalCandidateKind,
    ) -> RetrievalCandidate {
        RetrievalCandidate {
            kind,
            path: path.to_string(),
            symbol: symbol.map(str::to_string),
            block_id: block_id.map(str::to_string),
            snippet: None,
            provenance: "test".to_string(),
            confidence: RetrievalConfidence::High,
            score,
            estimated_tokens: None,
            origin: None,
            lifecycle: None,
        }
    }

    #[test]
    fn derive_queries_prefers_code_identifiers_from_prompt() {
        let queries = derive_search_queries(
            "Without attaching any files: in the c-alpha-bank project, what is DATA_FILE defined as, what are the fields of struct Account, and what menu options does it present?",
        );
        assert_eq!(queries[0], "c-alpha-bank");
        assert_eq!(queries[1], "DATA_FILE");
        assert_eq!(queries[2], "Account");
        assert!(queries.len() <= MAX_SEARCH_QUERIES);
        assert!(!queries.iter().any(|q| q == "without" || q == "struct"));
    }

    #[test]
    fn derive_queries_falls_back_to_text_terms() {
        assert_eq!(
            derive_search_queries("where is the parser defined"),
            vec!["parser".to_string()]
        );
        assert!(derive_search_queries("").is_empty());
    }

    #[test]
    fn merge_dedupes_filters_empty_paths_and_caps_per_file() {
        let raw = vec![
            test_candidate(
                "a.c",
                Some("dup"),
                Some("sym:a.dup"),
                100.0,
                RetrievalCandidateKind::Symbol,
            ),
            test_candidate(
                "",
                Some("rel"),
                Some("sym:rel"),
                500.0,
                RetrievalCandidateKind::Snippet,
            ),
            test_candidate(
                "a.c",
                Some("dup"),
                Some("sym:a.dup"),
                120.0,
                RetrievalCandidateKind::Symbol,
            ),
            test_candidate(
                "a.c",
                Some("a1"),
                Some("sym:a.a1"),
                90.0,
                RetrievalCandidateKind::Symbol,
            ),
            test_candidate(
                "a.c",
                Some("a2"),
                Some("sym:a.a2"),
                80.0,
                RetrievalCandidateKind::Symbol,
            ),
            test_candidate(
                "a.c",
                Some("a3"),
                Some("sym:a.a3"),
                70.0,
                RetrievalCandidateKind::Symbol,
            ),
            test_candidate(
                "b.c",
                Some("b1"),
                Some("sym:b.b1"),
                60.0,
                RetrievalCandidateKind::Symbol,
            ),
        ];
        let mut merged = Vec::new();
        let mut index = HashMap::new();
        for candidate in raw {
            merge_search_candidate(&mut merged, &mut index, candidate);
        }
        assert_eq!(merged.len(), 5);
        assert!(merged.iter().all(|c| !c.path.is_empty()));
        let kept = rank_and_cap_candidates(merged);
        assert_eq!(
            kept.iter().filter(|c| c.path == "a.c").count(),
            MAX_CANDIDATES_PER_FILE
        );
        assert!(kept.iter().any(|c| c.path == "b.c"));
        assert!(kept.len() <= MAX_SEARCH_CANDIDATES);
        assert!(
            kept.iter()
                .any(|c| c.block_id.as_deref() == Some("sym:a.dup") && c.score == 120.0),
            "dedupe should keep the highest-scoring duplicate"
        );
    }

    #[test]
    fn source_snippets_are_bounded_and_skip_attached_files() {
        let dir = tempfile::tempdir().unwrap();
        let header = dir.path().join("account.h");
        std::fs::write(
            &header,
            "#pragma once\n#define DATA_FILE \"data/accounts.dat\"\ntypedef struct { int accountNumber; char name[50]; double balance; } Account;\n",
        )
        .unwrap();
        let root = dir.path().to_string_lossy().to_string();
        let mut candidates = vec![
            test_candidate(
                &header.to_string_lossy(),
                Some("Account"),
                Some("sym:account.h.Account"),
                10.0,
                RetrievalCandidateKind::Symbol,
            ),
            test_candidate(
                &header.to_string_lossy(),
                Some("Account"),
                Some("sym:account.h.Account2"),
                9.0,
                RetrievalCandidateKind::Symbol,
            ),
        ];
        attach_snippets(
            &mut candidates,
            &root,
            &[format!("file://{}", header.display())],
        );
        assert!(
            candidates.iter().all(|c| c.snippet.is_none()),
            "already attached files should not be re-read for injection"
        );

        let mut fresh = vec![test_candidate(
            &header.to_string_lossy(),
            Some("Account"),
            Some("sym:account.h.Account"),
            10.0,
            RetrievalCandidateKind::Symbol,
        )];
        attach_snippets(&mut fresh, &root, &[]);
        let snippet = fresh[0].snippet.as_deref().expect("snippet should attach");
        assert!(snippet.contains("DATA_FILE"));
        assert!(snippet.chars().count() <= MAX_SNIPPET_CHARS);
    }

    #[test]
    fn model_scope_is_local_qwen_only() {
        assert!(model_scope_enabled(Some("ollama"), Some("qwen3:30b")));
        assert!(model_scope_enabled(Some("OLLAMA"), Some("Qwen2.5-Coder")));
        assert!(!model_scope_enabled(Some("ollama"), Some("llama3:8b")));
        assert!(!model_scope_enabled(
            Some("deepseek"),
            Some("deepseek-flash")
        ));
        assert!(!model_scope_enabled(Some("ollama"), None));
        assert!(!model_scope_enabled(None, Some("qwen3:30b")));
        assert!(!model_scope_enabled(None, None));
    }

    #[test]
    fn provider_for_keeps_generic_outside_the_scoped_model() {
        // Off-scope models and the absence of a model fall back to the generic
        // provider regardless of the native feature.
        assert_eq!(
            provider_for(Some("deepseek"), Some("deepseek-flash")).name(),
            "generic"
        );
        assert_eq!(
            provider_for(Some("ollama"), Some("llama3:8b")).name(),
            "generic"
        );
        assert_eq!(provider_for(None, None).name(), "generic");
    }

    #[cfg(feature = "native")]
    #[test]
    fn provider_for_activates_scopemux_for_local_qwen() {
        assert_eq!(
            provider_for(Some("ollama"), Some("qwen3:30b")).name(),
            "scopemux"
        );
    }

    #[test]
    fn default_provider_matches_feature() {
        let provider = default_provider();
        #[cfg(not(feature = "native"))]
        assert_eq!(provider.name(), "generic");
        #[cfg(feature = "native")]
        assert_eq!(provider.name(), "scopemux");
    }

    /// Stub exact-fact source for enrichment tests.
    #[cfg(feature = "native")]
    #[derive(Clone)]
    struct StubExactFacts {
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        outcome: opencode_retrieval::ExactFactOutcome,
    }

    #[cfg(feature = "native")]
    #[async_trait::async_trait]
    impl opencode_retrieval::ExactFactProvider for StubExactFacts {
        async fn exact_facts(
            &self,
            _request: opencode_retrieval::ExactFactRequest,
        ) -> opencode_retrieval::ExactFactOutcome {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.outcome.clone()
        }
    }

    #[cfg(feature = "native")]
    fn exact_fact(target: &str) -> opencode_retrieval::ExactFact {
        opencode_retrieval::ExactFact {
            kind: opencode_retrieval::ExactFactKind::Definition,
            locations: vec![opencode_retrieval::ExactFactLocation {
                file: target.to_string(),
                start_line: 0,
                start_character: 0,
                end_line: 0,
                end_character: 1,
            }],
            server_id: "stub-server".to_string(),
            document_version: Some(1),
            file_hash: 7,
            cached: false,
        }
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn exact_fact_enrichment_labels_edges_exact_with_provenance() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub fn add(a: u32, b: u32) -> u32 { a + b }\n",
        )
        .unwrap();
        let target = dir.path().join("target.rs");
        std::fs::write(&target, "pub struct Target;\n").unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["lib.rs"]);
        req.objective = "add".to_string();

        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider =
            ScopemuxProvider::with_exact_facts(Some(std::sync::Arc::new(StubExactFacts {
                calls: calls.clone(),
                outcome: opencode_retrieval::ExactFactOutcome::Exact(exact_fact(
                    &target.to_string_lossy(),
                )),
            })));

        let response = provider.retrieve(&req).await.unwrap();

        assert_eq!(
            response.provider, "scopemux",
            "enrichment must not change the provider identity"
        );
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "expected at least one exact-fact anchor query"
        );
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) <= MAX_EXACT_FACT_ANCHORS,
            "exact-fact queries must stay bounded"
        );
        let exact = response
            .candidates
            .iter()
            .find(|candidate| candidate.provenance.contains("exact definition"))
            .expect("exact edge should be present");
        assert_eq!(exact.confidence, opencode_types::RetrievalConfidence::Exact);
        assert!(exact.provenance.contains("stub-server"));
        assert!(response.provider_notes.is_empty());
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn unavailable_exact_facts_keep_heuristic_candidates() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub fn add(a: u32, b: u32) -> u32 { a + b }\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["lib.rs"]);
        req.objective = "add".to_string();

        let baseline = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider =
            ScopemuxProvider::with_exact_facts(Some(std::sync::Arc::new(StubExactFacts {
                calls: calls.clone(),
                outcome: opencode_retrieval::ExactFactOutcome::Unavailable {
                    reason: opencode_retrieval::ExactFactUnavailable::NoServer,
                },
            })));

        let response = provider.retrieve(&req).await.unwrap();

        assert_eq!(
            response.candidates, baseline.candidates,
            "an unavailable exact-fact source must leave the map result unchanged"
        );
        assert!(
            response
                .candidates
                .iter()
                .all(|candidate| !candidate.provenance.contains("exact definition")),
            "unavailable facts must not produce exact edges"
        );
        assert!(
            response
                .provider_notes
                .iter()
                .any(|note| note.contains("unavailable")),
            "fallback reason should be recorded: {:?}",
            response.provider_notes
        );
        assert!(
            !response.candidates.is_empty(),
            "heuristic map candidates must remain"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn exact_fact_queries_are_bounded_per_request() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        let mut source = String::new();
        for i in 0..40 {
            source.push_str(&format!("pub fn helper_{i}() -> u32 {{ {i} }}\n"));
        }
        std::fs::write(dir.path().join("lib.rs"), source).unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["lib.rs"]);
        req.objective = "helper".to_string();
        req.token_budget = Some(40);

        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider =
            ScopemuxProvider::with_exact_facts(Some(std::sync::Arc::new(StubExactFacts {
                calls: calls.clone(),
                outcome: opencode_retrieval::ExactFactOutcome::Exact(
                    opencode_retrieval::ExactFact {
                        kind: opencode_retrieval::ExactFactKind::Definition,
                        locations: Vec::new(),
                        server_id: "stub-server".to_string(),
                        document_version: None,
                        file_hash: 0,
                        cached: false,
                    },
                ),
            })));

        provider.retrieve(&req).await.unwrap();

        let calls = calls.load(std::sync::atomic::Ordering::SeqCst);
        assert!(calls > 0, "expected at least one anchor to be queried");
        assert!(
            calls <= MAX_EXACT_FACT_ANCHORS,
            "expected at most {MAX_EXACT_FACT_ANCHORS} exact-fact queries, got {calls}"
        );
    }

    #[cfg(feature = "native")]
    #[tokio::test]
    async fn without_a_fact_provider_the_map_is_unchanged() {
        use opencode_retrieval::RetrievalProvider;

        let _guard = native_test_lock();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub fn add(a: u32, b: u32) -> u32 { a + b }\n",
        )
        .unwrap();

        let mut req = request(&dir.path().to_string_lossy(), vec!["lib.rs"]);
        req.objective = "add".to_string();

        let response = ScopemuxProvider::new().retrieve(&req).await.unwrap();

        assert!(response.provider_notes.is_empty());
        assert!(response
            .candidates
            .iter()
            .all(|candidate| !candidate.provenance.contains("exact definition")));
    }
}
