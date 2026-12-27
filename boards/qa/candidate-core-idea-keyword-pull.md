---
id: "SCOPE-022"
title: "Candidate core-idea keyword pull for ScopeMux search"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "qa"
created: "2026-12-18"
updated: "2026-12-18"
---

# Candidate core-idea keyword pull for ScopeMux search

> **Gate mapping:** Required prerequisite for `SCOPE-020` (ScopeMux live-usage
> and owner-QA gate). The owner will test this before driving with ScopeMux;
> the quality test blocks the path forward, so this is part of the main testing
> gate, not a deferred/separate optional item.

## Summary

Owner pre-drive test item (2): link keywords to a block/chunk (InfoBlock) so a
task objective can pull candidate code directly instead of grepping the
filesystem. The fit question is resolved: this is a natural ScopeMux feature —
the missing half of the search index the map already owns — provided v1 is
scoped to deterministic lexical postings inside the existing map, with grep
kept as fallback.

## Source request (2026-12-18)

> 2. Candidate core-idea keyword pull — keyword linked to a block/chunk can
> replace grepping; fit not yet decided.
>
> gitnexus is similar though. how can we solve (2) ?

GitNexus comparison/adoption is out of scope for this card.

## Fit decision (2026-12-18)

- **(2) is a natural ScopeMux feature and should be included**, scoped tightly
  so it does not become complex. It is not a separate subsystem; it is the
  missing half of the search index ScopeMux already owns.
- Do **not** treat it as optional/follow-on: the quality test blocks the path
  forward for driving with ScopeMux, so this card is mapped as a required gate
  on `SCOPE-020`.
- Scope v1 as lexical block-keyword postings + IDF ranking inside the map's
  derived search index. Exclude semantic/embedding search, LLM "core idea"
  summarization, and replacing grep outright from v1.

## Refined v1 decisions (2026-12-18)

Owner answers closing the refinement gate:

- **Implementation owner:** implement the postings index and keyword query in
  the `scopemux-core` C engine (`$HOME/apps/scopemux-core`,
  `core/src/parser/project_context/tiered_context.c` and its header/FFI), then
  bump the pinned core revision in this repo (`scripts/bump-scopemux-pin.sh
  <rev>`, verified with `scripts/fetch-scopemux-core.sh --check`). Do not build
  a long-lived Rust-side second index; the provider only adapts the core call.
- **Per-block core-idea keywords are required in v1.** Each InfoBlock derives a
  compact, deterministic set of top TF-IDF identifier/keyword terms (top 8; no
  LLM, no embeddings) stored alongside the block in the derived index, used
  for ranking boosts and matched-term explainability.
- **Single tokenizer/query path:** core owns tokenization, camelCase/snake_case
  splitting, stopwords, IDF, and BM25-style scoring. The provider sends the raw
  objective/keyword query once for `Search`/`code_search` (not one call per
  term) and receives hits with matched terms and scores; existing anchored
  (seed file/symbol) `Search` behavior and boosts are preserved.
  `text_only_search_terms` is retired or confined to non-map fallback so there
  is one tokenizer.
- **Incremental equivalence:** keyword postings and per-block keywords are
  rebuilt through the existing InfoBlock dirty-set/incremental rebuild path;
  the correctness criterion remains incremental result == full rebuild.

## Design response (recorded 2026-12-18)

The recorded design response below is the basis for the decisions above; the
v1 decisions above resolve its open alternatives (core ownership and required
per-block keywords).

(2) fits the map you already have — it is an index-time posting problem, not a
new retrieval path. What's missing today is that `scopemux-core`'s keyword
search is a linear `strstr` over each block's lowercased text
(`project_context_search_info_blocks`,
`$HOME/apps/scopemux-core/core/src/parser/project_context/tiered_context.c:1566`)
and the provider just runs that once per extracted objective token
(`search_candidates`, `crates/opencode-scopemux/src/provider.rs:303` +
`text_only_search_terms`, `crates/opencode-scopemux/src/lib.rs:311`).
GitNexus's equivalent is just BM25/FTS over graph nodes. You can solve it inside
the existing map/InfoBlock layer.

### What you already have

- Chunks exist: InfoBlocks are the addressable units — `id`, `name`,
  `qualified_name`, `file_path`, `kind`, `tier`, `estimated_tokens`, `origin`,
  `lifecycle`, `provenance`, `confidence`
  (`crates/opencode-scopemux/src/engine.rs:33`).
- Searchable text exists: `build_search_text_for_block` already concatenates
  name, qualified name, path, signature, docstring, `raw_content`, plus plan
  fields (`tiered_context.c` ~440-498).
- Graph links exist: the search index already links related blocks
  (file/dir/project, resolved refs, call edges, dependencies) in
  `build_search_index` (`tiered_context.c:1355`).
- Refresh exists: the supervisor's watcher/dirty-set + `rebuild_info_blocks`
  keeps the derived store incrementally current.

So the mechanism is mostly there — it's just not an index.

### How to solve it

**Index-time (derived, discardable, rebuilt with the map):**

1. Tokenize each InfoBlock's text instead of only lowercasing it: split
   camelCase/snake_case/kebab, qualified names, paths; drop stopwords and
   1-char tokens.
2. Build a keyword→block postings index: `term -> [(block_id, field-weighted tf)]`
   with field boosts (name/qualified > path/signature > docstring/raw content >
   prose), plus workspace document frequencies for IDF.
3. Optionally compute a small per-block "core-idea keywords" set — top TF-IDF
   identifiers/terms from that block — stored as a compact annotation linked to
   `block_id`. Use it for ranking boosts and explainability with candidate
   output ("matched: storage, retry_policy"), not as the only key.
4. Invalidate by file in the existing dirty-set path. Because it's derived from
   InfoBlocks, content hash + incremental `rebuild_info_blocks` handles it;
   nothing durable is overwritten.

**Query-time ("pull"):**

1. Reduce the task objective/seed text to the same normalized keyword
   vocabulary (reuse/extend `text_only_search_terms`; ideally move the tokenizer
   into the map so provider and index don't drift).
2. Query the postings once (not one search per term): score blocks by
   BM25/IDF-weighted overlap, keep the existing exact-name/anchor/related boosts
   so exact symbol lookups still win, and require at least one term hit.
3. Pull top-k InfoBlocks under token budget, then optionally expand one hop
   through the existing related-block graph (callers/callees/imports) as
   separate evidence candidates.
4. Return them as `RetrievalCandidate`s with `block_id`, matched keywords,
   score, heuristic confidence, and freshness — same evidence contract the
   runtime already owns. The runtime still decides inclusion/budget/fallback.

**Where to implement:**

- Preferred owner: `scopemux-core` next to `ProjectSearchIndexEntry`
  (`tiered_context.c:16`): extend `ProjectSearchRequest`/search to take
  multiple terms + weights and return matched terms; keep one owner for
  incremental rebuild and graph linkage.
- If you want a cheap first experiment before touching C: build the postings
  index in `opencode-scopemux`'s supervisor from `BlockView`s, backed by the
  same per-file invalidation, and keep `project_context_search_info_blocks` as
  the fallback. That tells you whether it's worth moving into core (the
  existing `FUTURE-PROOFING-017` measurement card is the right place to compare
  it against generic retrieval).

**What it replaces vs. what stays:**

- Replaces grep for *"where/what is the code about X"* discovery:
  semantic-ish workspace lookup from an objective with no anchor file.
- Grep stays for exact literal/regex `code_search` queries,
  prose/Markdown/unsupported languages (the coverage matrix keeps Markdown out
  of the code grammar path), stale/unavailable maps, and no-posting fallback.
- "Core idea" should stay deterministic (TF-IDF/identifier extraction), not an
  LLM summary per chunk. If you later need paraphrase/synonym recall, that's a
  second semantic layer behind the same search contract (embeddings + RRF),
  not a prerequisite for (2).

Net: (2) is a good fit as an internal upgrade to the ScopeMux search index —
tokenized postings + IDF ranking + query keyword extraction, exposed through the
existing `WorkspaceSearch`/retrieval provider path.

### Complexity framing (recorded 2026-12-18)

Short answer: (2) is a natural ScopeMux feature and should be included — just
scoped tightly so it doesn't become complex. It isn't a separate subsystem; it
is the missing half of the search index ScopeMux already owns.

Reasoning from what's already in the codebase:

- ScopeMux already owns the chunks (InfoBlocks), their searchable text, the
  related-block graph, incremental rebuild, and the `Search` representation on
  the retrieval path (`provider.rs:303`, `tiered_context.c:1356`,
  `engine.rs:354`). Today keyword matching is just a linear `strstr` scan over
  lowercased block text.
- "Keyword linked to a block/chunk" is therefore a **derived index upgrade**:
  tokenize block text, store term→block postings with IDF/field boosts, query
  once from the objective, pull blocks. No new state, no new authority, no LLM
  dependency; it follows the same watcher/dirty-set/freshness rules.
- It is also the clearest test of ScopeMux's actual value: for text-only
  prompts (no attached file), the alternative is grepping the filesystem; a map
  that pulls candidate blocks by keyword is exactly the "smallest faithful
  slice instead of grep/file dump" problem ScopeMux exists to solve.

What makes it *look* complex — and what to exclude from v1:

- Semantic/concept search (embeddings, synonym graphs, LLM "core idea"
  summaries). That's a second-layer bet, not part of (2).
- Replacing grep outright. Grep stays for exact literals/regex,
  prose/Markdown, unsupported languages, stale maps, and fallback.
- Building a second index owner. Keep postings in the map (or as a Rust-side
  spike over `BlockView` first to test fit before touching `scopemux-core`).

Testing order: test (1) (`SCOPE-021`) as the operational prerequisite
(scan/cadence/correctness), then test (2) here as the **required** quality gate:
does keyword pull return better/smaller context than grep on anchorless prompts?
Per owner direction (2026-12-18), the quality test still blocks driving with
ScopeMux, so it stays inside the main `SCOPE-020` gate rather than being split
off as a non-blocking follow-on.

## Scope

- Tokenized keyword postings index over canonical InfoBlocks (parsed and
  projected plan blocks alike) in `scopemux-core`, derived and rebuildable with
  the map: field-weighted terms, workspace IDF, BM25-style scoring, and a
  required compact deterministic top-keyword set per InfoBlock (core-idea
  keywords; no LLM/embeddings).
- Core-owned tokenizer/stopword handling and query scoring; the provider sends
  one query (raw objective/keywords) per search and receives hits with matched
  terms and scores. Anchored/exact symbol and related-block boosts are
  preserved; top-k and token budget are supported.
- Provider/FFI adapter extension in `opencode-scopemux` that consumes the core
  keyword search and emits shared `RetrievalCandidate` evidence with
  `block_id`, matched terms, provenance, confidence, and freshness.
- Incremental invalidation tied to the existing dirty-set/InfoBlock rebuild,
  with incremental result equal to a full rebuild; no separate durable store.
- Core pin bump after the upstream `scopemux-core` change lands, plus this
  repo's provider tests and native bundle verification.
- Keep bounded grep fallback for exact/regex, prose/unsupported, stale/absent
  map, and no-match; no removal of grep.
- Record the quality comparison (ScopeMux keyword pull vs grep/generic on
  anchorless prompts) on `SCOPE-020`.

## Non-goals

- No embeddings/vector search, synonym graph, or LLM-generated summaries in v1.
- No new tool name or separate provider; `WorkspaceSearch` /
  `RetrievalProvider` boundaries stay the entry points.
- No markdown/prose parsing as code; no new language grammars.
- No task authority, decision-layer work, or changes to activation/fallback
  invariants (`invariants/workspace-intelligence.md`,
  `invariants/providers.md`).
- No second index owner outside the workspace map.

## Acceptance criteria

- [ ] `scopemux-core` indexes InfoBlocks as tokenized keyword postings with
      field weights, workspace IDF, BM25-style scoring, and a required compact
      deterministic core-idea keyword set per block (top 8 TF-IDF terms; no
      LLM/embeddings).
- [ ] Core owns the tokenizer/stopword/scoring path; the provider sends the
      anchorless/text-only objective in one map query (no per-term loop) and
      pulls ranked InfoBlocks with matched terms, `block_id`, provenance,
      heuristic confidence, and freshness.
- [ ] Exact symbol/name and anchor/related boosts are preserved; multi-term
      ranking prefers blocks matching more/specific keywords under budget.
- [ ] Incremental file edits update postings and per-block keywords through the
      existing dirty-set/InfoBlock rebuild path and match a full rebuild; stale
      map behavior/fallback is unchanged.
- [ ] Grep remains available and is used for exact literal/regex,
      prose/unsupported, stale/absent, and no-match fallback.
- [ ] No new state authority, tool surface, or provider; generic provider
      remains default/fallback and ScopeMux remains evidence-only.
- [ ] The `scopemux-core` revision is bumped in this repo and native provider
      tests/QA pass on the pinned build.
- [ ] Owner quality test passes before driving with ScopeMux: on a recorded
      anchorless prompt set, the expected file/block appears in the returned
      candidates at acceptable latency and token cost vs the grep/generic
      baseline, with matched terms visible; pass/fail and numbers recorded on
      `SCOPE-020`.

## Verification

- Native `scopemux-core` C tests for tokenization (camelCase/snake_case/paths),
  field weights, IDF/BM25 scoring, per-block core-idea keyword derivation,
  matched-term provenance, anchor/exact boosts, budget truncation, and
  incremental == full-rebuild equivalence.
- Rust/provider integration tests: text-only retrieval with no seeds returns
  blocks with matched terms; an edit updates postings; stale/absent map falls
  back; grep fallback still triggers; anchored behavior is unchanged.
- Targeted Rust checks, e.g.
  `cargo test -p opencode-scopemux -p opencode-session -p opencode-tool --features native`
  plus `scripts/fetch-scopemux-core.sh --check` and `ort-build`/native bundle
  verification after the pin bump.
- Manual pre-drive quality test in `ort`: compare anchorless objective-only
  prompts with ScopeMux keyword pull vs generic/grep; record candidates,
  matched terms, tokens, latency, and usefulness on `SCOPE-020`.

## Risks

- False-positive context bloat: keep term specificity/IDF weighting, field
  boosts, top-k, and token budget; report matched terms for explainability.
- Tokenizer drift between provider and index: one tokenizer implementation,
  owned by the map (core).
- Incremental IDF/posting maintenance bugs: content-hash dirty-set tests and
  full-rebuild equivalence checks.
- Scope creep into semantic search: embeddings/LLM concepts remain explicitly
  out of v1.

## Related Items

- `SCOPE-020` - ScopeMux live-usage and owner-QA gate (parent required gate;
  this quality test blocks the path forward).
- `SCOPE-021` - Init-time workspace scan and refresh cadence (paired pre-drive
  test).
- `H-033` - ScopeMux pre-drive scan + keyword pull implementation handoff
  (`handoffs/H-033-scopemux-pre-drive-scan-and-keyword-pull-handoff.md`).
- `SCOPE-006` - Replace code grep with ScopeMux node search, grep fallback.
- `SCOPE-019` - Wire persistent map into retrieval and tool search.
- `SCOPE-017` - Persistent map supervisor and watcher incremental updates.
- `SCOPE-015` - Persistent workspace map foundation.
- `SCOPE-009` - Map freshness and staleness SLOs.
- `SCOPE-016` - Safe engine layer and persistent context lifecycle.
- `SCOPE-018` - Shared workspace-map contracts and policy.
- `SCOPE-010` - Language coverage and fallback matrix.
- `FUTURE-PROOFING-013` - Workspace Intelligence Protocol program.
- `FUTURE-PROOFING-015` - Capability-profile activation.
- `FUTURE-PROOFING-017` - Measure ScopeMux against generic retrieval.
- `BUG-120` - ScopeMux skipped without attached files (text-only retrieval).
- `BUG-116` - Non-blocking initial map build.
- `wiki/workspace-intelligence.md`, `wiki/scopemux-map-integration.md`
- `$HOME/apps/scopemux-core/core/src/parser/project_context/tiered_context.c`
  (external in-scope ScopeMux source).

## Implementation / QA evidence — 2026-12-18

- **PR #300** merged to `development` (`ea3fd9f`); core support in
  `cchris-p/scopemux-core#41` merged (`015e7929c403592ca75176fc9888b2f83af8d51b`,
  pinned in this repo via `scripts/bump-scopemux-pin.sh`).
- Delivered in `scopemux-core`: tokenized keyword postings index with field
  weights, workspace IDF and BM25-style scoring; required deterministic top-8
  core-idea keywords per InfoBlock; core-owned tokenizer/query scoring;
  `matched_terms` on search hits; collision-safe query behavior (identifier
  queries require all tokens; natural-language objectives rank by term overlap);
  derived snapshot includes normalized/keyword text for cache restore.
- Delivered in product: provider sends one objective query per search across
  workspace + configured relevant roots instead of per-term loops; candidate
  provenance includes `[matched: ...]`; legacy `text_only_search_terms` retired
  to test-only fallback documentation; anchored/exact boosts and grep fallback
  preserved.
- Verification: `SCOPEMUX_CORE_DIR=... cargo test -p opencode-scopemux --features native --lib`
  57 passed (includes `native_keyword_pull_ranks_multiterm_matches_and_reports_terms`
  and `keyword_pull_reports_matched_terms_and_block_core_keywords`);
  `bash scripts/bump-scopemux-pin.sh 015e7929...` passed pinned check +
  native tests; scopemux-core Docker C example tests all passed; workspace
  check/clippy/fmt and PR CI all passed.
- **Owner quality test pending** on mb1 after production deployment; record
  anchorless prompt candidates, matched terms, tokens, latency, and pass/fail on
  `SCOPE-020`.

## QA evidence — 2026-12-24 (quality gate not passing on software-analysis)

- Pre-fix telemetry/transcript review (`SCOPE-027`) shows the deployed keyword
  pull still matches stopwords and numeric fragments (`if`, `not`, `read`,
  `get`, `per`, `re`, `yet`, `12`, `200`, `60`) and repeatedly returns one stale
  TGT-0005 file for unrelated TGT-0007/TGT-0008 tasks.
- Candidate lists are dominated by duplicates and empty strings (`BUG-141`); in
  10 candidate-bearing sessions, zero distinct candidates were read by the
  model. The injected reminder was three blocks from the same stale file.
- This is direct owner-quality-test evidence: do not treat `SCOPE-022` as passed
  or use its output as live-usage proof for `SCOPE-020`. The follow-up gate is
  `SCOPE-028`; sequencing is `H-036`; baseline is `SCOPE-027`.
