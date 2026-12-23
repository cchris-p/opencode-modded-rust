# Workspace Intelligence Protocol (WIP)

## Purpose

Define the long-term role of ScopeMux in `opencode-modded-rust` as a **Workspace
Intelligence Protocol (WIP)**: a stable, versioned, capability-negotiated way for the
harness to ask a workspace-intelligence provider for structured context, map state, and
task projections.

This document locks in the strategic choice and the terminology. It is the companion to
`invariants/workspace-intelligence.md`; the invariant is normative, this document explains
the reasoning and the target architecture.

## Decisions locked

- **Option B: Workspace-intelligence layer.** ScopeMux is not just a retrieval
  optimization and not a general LSP replacement. It is the owned context/data capability
  that builds a persistent map of a workspace's current and target state and serves
  token-budgeted slices to the harness.
- **Term: Workspace Intelligence Protocol (WIP).** The contract between the harness and a
  workspace-intelligence provider is called WIP. ScopeMux is the first implementation.
- **LSP analogy is useful for the contract, not the scope.** WIP should borrow LSP's
  discipline: client/server boundary, capability negotiation, versioning, lifecycle,
  health, multiple implementations. WIP is not an LSP and must not duplicate
  `opencode-lsp`.
- **ScopeMux is part of the project substrate.** It is not a side experiment or a
  separate product. `opencode-modded-rust` is the main utilizer and the reference
  implementation.
- **Small models and subagents are the primary beneficiary.** The map exists to make a
  small local model and a spawned subagent efficient: return the smallest faithful slice,
  not a file dump.
- **Qwen-only activation is an initial experiment, not the permanent policy.** Long-term
  activation is capability-profile-driven (see `FUTURE-PROOFING-015`).
- **Keep/expand/retire criteria are open.** Options are recorded below; the decision is
  pending.

## Terms

| Term | Meaning |
|---|---|
| `scopemux-core` | The native C engine: Tree-sitter parsing, project IR, InfoBlocks, search, prompt assembly. |
| ScopeMux provider | `opencode-scopemux`, the Rust FFI adapter behind the retrieval boundary. |
| ScopeMux map | The current/target-state model: locate, slice, project, reconcile. |
| ScopeMux program | The integration plus upstream `scopemux-core`/`scopemux-notes` work. |
| WIP | The versioned contract between the harness and a workspace-intelligence provider. In this document WIP always means Workspace Intelligence Protocol, never work-in-progress. |
| Workspace-intelligence provider | Any implementation of WIP. ScopeMux is the first. |

## What WIP is

WIP answers four questions for the harness:

| Operation | Question | Typical consumer |
|---|---|---|
| **Locate** | Which nodes matter for this task and stage? | retrieval, subagents, review |
| **Slice** | What is the cheapest faithful representation? | context assembly, compaction |
| **Project** | What is the delta between current and target state? | planning, implementation, review, repair |
| **Reconcile** | How do we keep the map current after changes? | watcher, incremental indexer |

It is layered:

| Layer | Content |
|---|---|
| L0 Parse | CST/AST, byte and line ranges |
| L1 Structural IR | symbols, resolved references, call graph, import/dependency graph |
| L2 InfoBlocks | addressable units, tiers, token estimates, dispositions |
| L3 Task/plan | projected target-state nodes, lifecycle, anchors, rationale |
| L4 Views | delta, review, debug, observability, refactor slices |

The map is more than an index. An index answers "what exists"; a map also represents
"what is intended" and "what changed," which is where the context savings come from.

## What WIP is not

- It is not an LSP and not a second LSP client. It does not implement hover, completion,
  diagnostics, formatting, rename, go-to-definition, find-references, document symbols,
  implementations, type definitions, or call hierarchy. `opencode-lsp` remains the sole
  language-semantics client.
- It does not add a type checker, inference engine, or compiler frontend. Exact semantic
  facts may enter the map as optional `confidence = exact` enrichment, but ScopeMux never
  resolves types itself.
- It is not a second task store. Plan nodes are projections of the authoritative task
  record; the task record wins.
- It is not a runtime authority. It cannot advance a stage, declare completion, verify,
  review, or change a disposition.
- It is not a general platform for every harness. It is the project substrate for this
  product, with a contract clean enough that another implementation or consumer is
  possible.
- It is not mandatory for V1 or for the eight future-proofing tests.

## The LSP analogy

Useful parts:

- client/server boundary,
- capability negotiation,
- versioned protocol,
- lifecycle and health,
- multiple implementations,
- testability,
- the harness does not embed provider internals.

Misleading parts:

| LSP | WIP |
|---|---|
| Per-language | Cross-language |
| Document-centric | Project- and task-centric |
| Editor features | Context economics and task projection |
| Mostly stateless request/response | Persistent map with reconciliation |
| Mature standard | Bespoke, still forming |
| Does not fit a token budget | Explicitly token-budgeted and stage-aware |

The right sentence is: **WIP is an LSP-like protocol for workspace intelligence, not an
LSP.** Compose with `opencode-lsp`; do not replace it. The concrete division of labor,
redundancies to remove, and optional LSP-derived type-fact policy are defined in
`wiki/scopemux-lsp-boundary.md`.

### Ownership boundary with `opencode-lsp`

One owner per query class:

| Concern | Owner |
|---|---|
| CST/AST, ranges, InfoBlocks, token estimates, slicing | ScopeMux parser |
| Project map, delta, plan nodes, observability, duplication, reconciliation | ScopeMux |
| Exact definition/reference/type/implementation/call-hierarchy facts | `opencode-lsp` (optional) |
| Diagnostics | `opencode-lsp` (optional) |
| Semantic edge confidence | LSP = exact; ScopeMux = heuristic |
| Budgets, stage, inclusion, disposition | Runtime |

Precedence: exact LSP facts outrank heuristic ScopeMux edges, ScopeMux may consume LSP
facts as optional enrichment, ScopeMux must never require LSP, and low-confidence links
must not override explicit task scope (`invariants/retrieval.md`). This boundary is
enforced by the architecture guard in `crates/opencode-core/tests/scope_lsp_boundary.rs`.

## Why ScopeMux matters

The expensive resource for a coding agent is context, not compute.

- A small local model cannot hold a large repository in its window.
- A subagent has an even smaller effective budget and a narrower task.
- A frontier model can explore a codebase, but it still pays tokens for every file it
  reads, and it does not own the project's current/target state.

A map that returns the smallest faithful slice is a direct efficiency and reliability
lever. That is the primary case: **small models and subagents**.

## Placement in the future-proofing plan

ScopeMux is not a separate moat. It is the concrete implementation of the **context/data**
pillar, with a measured contribution to **efficiency**, and it is a **data source** for the
decision layer.

| Pillar | Role |
|---|---|
| Runtime / lifecycle | None. No stage, verification, review, or completion authority. |
| Trust | Indirect evidence only (observability, duplicate/risk signals). |
| Efficiency | Token reduction through structure-aware, budgeted slices. Measured. |
| Context / data | **Primary.** Persistent current/target map with provenance. |
| Decisions | **Input only.** Supplies evidence; the decision layer decides. |
| Orchestration | None. Events/coordination are a separate frontier. |

## Is it necessary?

| Goal | Necessary? |
|---|---|
| Pass the eight future-proofing tests | No. WIP must itself pass them. |
| Ship V1 | No. It remains optional. |
| Local-model daily driver on large/multi-file repos | **Likely yes for competitiveness.** |
| Subagent efficiency | **Yes, high value.** |
| Frontier-model-only thin harness | No. Models absorb codebase exploration. |
| Owned context/data moat | **Yes, if** the map includes task projection, provenance, and outcomes. |
| General platform | No. Out of scope. |

ScopeMux is a **strategic bet with an exit ramp**, not an invariant. It must earn its
place through measured token savings and task outcomes, and it must remain removable.

## Authority and fallback

- Plan nodes are a projection of the authoritative task record.
- The task record wins on any disagreement.
- Map output is evidence, not truth; heuristic links are confidence-labeled.
- The runtime owns inclusion thresholds, token budgets, role filtering, and stage.
- The generic repository-local provider is the default and fallback.
- Unsupported language, absent provider, provider failure, or budget exhaustion degrades
  to generic behavior; the task still completes.
- WIP never advances a stage, verifies, reviews, or declares completion.

## Language coverage and fallback matrix

`scopemux-core` parses a fixed grammar set. Coverage is per file, not per workspace:
mixed-language workspaces parse the supported files and skip the rest with explicit
provenance instead of failing the whole request.

| Language / file type | Parse | Symbols / references | Confidence | Known gaps | Fallback |
|---|---|---|---|---|---|
| C (`.c`, `.h`) | Yes | Yes | Exact parsed facts; heuristic cross-file edges | Preprocessor/macro-heavy code, complex include graphs | Generic on no match/provider failure |
| C++ (`.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`) | Yes | Yes | Exact parsed facts; heuristic cross-file edges | Templates, heavy macros, ambiguous overloads | Generic on no match/provider failure |
| Python (`.py`) | Yes | Yes | Exact parsed facts; heuristic cross-file edges | Dynamic dispatch, decorators, runtime `__getattr__` | Generic on no match/provider failure |
| JavaScript (`.js`, `.mjs`, `.cjs`) | Yes | Yes | Exact parsed facts; heuristic cross-file edges | Dynamic property access, framework conventions | Generic on no match/provider failure |
| TypeScript (`.ts`, `.tsx`) | Yes | Yes | Exact parsed facts; heuristic cross-file edges | Complex generics, conditional types, some module resolution | Generic on no match/provider failure |
| Rust (`.rs`) | Yes, first-class | Yes, with known resolution gaps | Exact parsed facts; heuristic trait/macro edges | Trait-object dispatch, macro expansion, generic binding | Generic on no match/provider failure |
| Markdown / prose (`.md`, `.txt`, docs) | No | No | Not code | Not a code grammar | Generic text search (grep/path), never code-grammar search |
| Other / unsupported extensions | No | No | N/A | N/A | Generic search; explicit `unsupported_language` provenance |

Rust is first-class for this product even though its resolution is not at C/C++ parity.
Markdown and prose are intentionally not parsed as code; they use the generic search path.

Fallback provenance on `RetrievalResponse.fallback_reason`:

| Value | Meaning | Runtime behavior |
|---|---|---|
| `None` | The map returned at least one candidate | Use the map slice |
| `no_matches` | Supported workspace parsed, no candidates matched | Generic retrieval can still answer; the empty map result is not treated as a real absence |
| `unsupported_language` | No referenced file is in a supported language | Generic search/path retrieval; task still completes |
| `provider_unavailable` | The map provider errored in a supported workspace | Generic fallback; task still completes |

The provider is selected before parsing, so an all-prose request never enters the code
grammar path. For mixed workspaces, skipped files are recorded in `provider_notes`
(`skipped unsupported language: <path>`) so "unsupported" is distinguishable from
"no matches".

## Shared contracts (single source of truth)

The persistent-map program (`SCOPE-015`/`SCOPE-018`) centralizes vocabulary and policy so
the engine, supervisor, provider, tool, and watcher cannot drift:

| Contract | Owner | Consumed by |
|---|---|---|
| Ignore/exclusion policy (`EXCLUDED_DIRS`, `is_excluded_dir`, `path_has_excluded_dir`, `default_ignore_globs`) | `opencode-types` | grep, watcher, map indexer/supervisor |
| Code/prose predicate (`SourceLanguage`, `is_code_path`, `is_prose_path`) | `opencode-types` | provider, tool routing, `SCOPE-010` matrix |
| Evidence shape (`RetrievalCandidate`, including `block_id`) | `opencode-types` | retrieval and the code-search tool; no tool-only result type |
| Freshness vocabulary (`MapFreshness`, `MapFreshnessReport`, `ReAnchorResult`) | `opencode-types` | supervisor measurement, `SCOPE-009` policy |
| Fallback vocabulary (`RetrievalFallbackReason`) | `opencode-types` | provider, runtime |
| Activation + capability (`WorkspaceSearch` injected through `ToolContext`) | runtime decides; trait in `opencode-types` | tool surface; never model-string parsing |
| Path normalization and token budget (`normalize_path`, `resolve_workspace_path`, `estimate_tokens`, `truncate_to_token_budget`) | `opencode-types` | provider, tool output, prompt assembly |

DRY applies to decisions and vocabulary, not to forcing grep and map search to share an
algorithm. The map remains evidence-only; the runtime owns activation, inclusion, budgets,
and the fresh/lagging/stale/unknown response.

## Map freshness and staleness SLOs (`SCOPE-009`)

Freshness is part of the capability contract. A correct stale map is worse than no map
because it can anchor a task to code that no longer exists.

States (`MapFreshness`):

| State | Meaning | Runtime behavior |
|---|---|---|
| `fresh` | Last update succeeded within the SLO; dirty set empty | Use the map slice |
| `lagging` | Update succeeded but exceeded the SLO, or a batch is pending | Use with a warning note; no fallback |
| `stale` | An update failed and the previous map is retained | Fall back to generic with `fallback_reason=stale_map` |
| `unknown` | No measurement yet / map unavailable | Fall back to generic |

Measurement (`MapFreshnessReport`): last revision, dirty-set size, watcher-to-apply lag,
last incremental rebuild duration, and the re-anchor result. Thresholds are implementation
constants reviewed with this SLO: `SLO_WATCHER_LAG_MS = 1000` and
`SLO_REBUILD_MS = 500`.

Per-operation SLOs:

| Operation | Target |
|---|---|
| Locate/search after an edit | `fresh` when watcher lag <= 1 s and incremental rebuild <= 500 ms; otherwise `lagging` until the next successful batch |
| Delta after a change | Same as locate/search; the delta slice never invents nodes for a stale map |
| Plan-node reconciliation | Stale/conflict nodes are surfaced within one update cycle and are never silently dropped; the re-anchor result is recorded |
| Review slice | Only `fresh` results are presented as current; `lagging` is warned; `stale`/`unknown` fall back |

Plan nodes whose anchors change are marked `stale` or `conflict` through
`PlanReconciliationSignal`; the runtime decides whether to re-plan. The map never advances
stage, verification, review, or completion.

Measurement is exercised on a real workspace by the supervisor edit/unlink tests and the
LAN-Ollama provider QA run (`provider=scopemux`, candidates from the persistent map).

## Capability ladder

Each rung is independently enableable and measurable. Higher rungs are not prerequisites
for lower ones.

| Rung | Capability | Fallback |
|---|---|---|
| W0 | Parser/index: symbols, references, search | generic grep/read |
| W1 | Map: delta, observability, refactor opportunities | generic retrieval |
| W2 | Task projection: plan nodes, reconciliation signals | task record only |
| W3 | Map-backed tools: locate/search over the node registry | bounded grep |
| W4 | Decision integration: retrieval sufficiency, compaction, review triage | model/rules |

The product should be able to ship W0 and W1 without W2/W3/W4, and disable any rung
independently.

## Protocol

WIP is versioned and capability-negotiated.

Minimum contract:

- protocol version,
- provider id and implementation version,
- supported capabilities (locate, slice, project, reconcile, observability, duplicates,
  search),
- supported languages,
- map schema version,
- health/status,
- request/response schemas for each capability,
- fallback and error semantics,
- provenance and confidence fields.

Transport:

- in-process Rust trait is the first implementation,
- an out-of-process transport (stdio/JSON-RPC or equivalent) is the target for
  testability, isolation, and reuse (`SCOPE-011`),
- both must implement the same contract; the harness uses the in-process path by default
  and falls back.

Compatibility:

- a provider advertises capabilities; the harness only asks for what is advertised,
- a missing capability degrades to the next rung, not an error,
- schema versions are checked; incompatible providers are rejected with a clear reason,
- the contract is tested with a stub provider and the generic provider.

## Capability profiles and activation

Activation is policy, not a model-ID branch in code.

- A capability profile declares whether a workspace-intelligence provider is enabled for a
  model, workspace, or task class.
- The Qwen-via-Ollama ScopeMux path is the **initial experiment profile**.
- New models and subagents get a profile; they do not get a code change.
- A profile records the enabled rungs, token budgets, and fallback.
- The profile is recorded in the session and the decision log.

This replaces the permanent `ollama + qwen*` rule in `invariants/providers.md` with a
profile-driven rule (`FUTURE-PROOFING-015`).

Profiles live under `workspaceIntelligence.profiles` in `opencode.jsonc`, tried in order.
The built-in Qwen-via-Ollama experiment is the default when the section is absent; an
explicit empty list disables workspace intelligence. Enabling ScopeMux for DeepSeek is a
config change:

```jsonc
{
  "workspaceIntelligence": {
    "profiles": [
      {
        "name": "deepseek-experiment",
        "provider": "scopemux",
        "models": ["deepseek/deepseek-flash"],
        "rungs": ["W0", "W1", "W3"],
        "languages": ["rust", "python"],
        "tokenBudget": 400,
        "fallback": "generic",
        "experiment": true
      }
    ]
  }
}
```

`provider` is `generic` or `scopemux`; `models` selectors support `*` (`deepseek/*`,
`*/deepseek-flash`, or a bare token); `rungs` and `languages` are optional bounds; the
first validated matching profile wins. Invalid profiles are rejected and fall back to
generic. The active profile, budget, and rungs are recorded on the session
(`workspace_intelligence_profile`) and in the `retrieval provider selected` log line.

### Default activation and local Qwen4

When the effective config has no `workspaceIntelligence` section, ORT uses the built-in
`qwen-ollama-experiment` profile as the default. That profile selects ScopeMux for the
model selector `ollama/qwen*`; it is the preserved behavior of the original Qwen
experiment, not a Qwen4-specific rule.

Consequences to know when enabling local Qwen4:

- The local Qwen4 ORT launchers (`orti`, `ortii`) pass models as
  `ollama/qwen4-35b-a3b-unc-*`, so they match `ollama/qwen*` and select ScopeMux
  automatically in any workspace whose effective config has no `workspaceIntelligence`
  section.
- A workspace config that defines `workspaceIntelligence.profiles` replaces the
  built-in default. For example, this repo's `opencode.jsonc` lists only the
  `deepseek-experiment` profile, so Qwen4 does not match there unless a matching profile
  is added.
- An explicit empty list (`"workspaceIntelligence": { "profiles": [] }`) disables
  workspace intelligence. Adding `"models": ["ollama/qwen*"]` to a profile enables the
  same behavior explicitly.
- Colab Qwen4 uses the `colab-q4km` / `colab-iq2xs` providers, so it does not match the
  built-in `ollama/qwen*` selector unless a profile for it is added.

### Map runtime settings (`workspaceIntelligence.map`)

Map lifecycle/cadence settings are optional config; defaults preserve the previous
behavior plus init-time prewarm and a periodic reconcile tick:

```jsonc
{
  "workspaceIntelligence": {
    "map": {
      "scanOnInit": true,
      "relevantRepos": ["../shared-lib"],
      "refreshIntervalMs": 60000,
      "debounceMs": 100,
      "idleTtlMs": 1800000,
      "buildTimeoutMs": 5000
    }
  }
}
```

- `scanOnInit` starts the workspace map build in the background at server/TUI init when
  the resolved profile selects ScopeMux; startup stays non-blocking and generic profiles
  do not prewarm.
- `relevantRepos` lists explicit additional repo roots (relative paths resolve against
  the workspace root). Each root keeps its own map/cache/watcher; the retrieval provider
  queries and merges candidates. No automatic repo discovery, no cross-root graph edges.
- `refreshIntervalMs` is the periodic reconcile cadence (`0` disables). Watcher-driven
  incremental updates remain the fast path; the tick catches missed/out-of-band changes
  and updates revision/freshness like a normal batch.
- `debounceMs` and `idleTtlMs` configure watcher batching and idle eviction; zero/invalid
  values normalize to their defaults.
- `buildTimeoutMs` is the bounded initial build wait; `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS`
  still overrides it.
- The derived map/search registry is cached per canonical root under
  `dirs::cache_dir()/opencode/scopemux/maps/<root-key>/`, keyed by root, binary/query-key
  version, and file content fingerprints. A valid cache is loaded without reparsing; a
  missing/corrupt/version-mismatched cache rebuilds cleanly. Only derived state is
  cached; durable plan nodes are never stored in or wiped by this cache.

Text-only and anchorless `Search`/`code_search` queries use the core's tokenized keyword
index (field-weighted postings, workspace IDF/BM25-style ranking, required top-8
deterministic core-idea keywords per InfoBlock) and return matched terms alongside
block evidence. Existing anchored/exact-symbol boosts, grep fallback for exact/regex and
prose/unsupported paths, and all evidence-only/fallback invariants remain unchanged.

When a matching profile selects `scopemux`, activation also covers text-only prompts with
no `@file` seeds (BUG-120): the runtime uses the prompt text as the retrieval objective
(or the authoritative task objective when a task exists) and searches the workspace map.
A text-only request is supported when the workspace contains at least one parseable
source file; prose-only workspaces remain unsupported and fall back explicitly.
File-seeded prompts keep their explicit seeds and existing objective behavior. A profile
with `languages` still filters map candidates to the allowed languages. Map search
results are deduplicated (empty-path relationship placeholders dropped, duplicate hits
keep the highest score), ranked, and capped to one candidate per file (max 10); candidates
that are not already attached receive a bounded source snippet, and already attached files
are not re-read or re-injected as duplicate content. With no matching profile, text-only
prompts do not activate ScopeMux; the generic provider remains the default and fallback.

## System-1 runtime governance

A static profile is the bound; a System-1 decision can choose within it. The decision
layer may route, per task or subagent:

- `generic` — skip WIP,
- `wip:w0`..`wip:w3` — use a specific rung,
- `escalate` — switch model or ask,
- and a follow-up **context sufficiency** decision (enough / one more slice / different
  source / fall back).

Why: a one-line edit does not need a map; an unfamiliar multi-file change does; a subagent
has a different budget from its parent; a stale map should fall back to generic. A cheap,
calibrated decision can make that call without a model turn.

Guardrails:

- the capability profile is a hard bound; the classifier cannot enable a rung, provider,
  or budget outside it,
- low confidence falls back to the profile default,
- the runtime enforces; the classifier only proposes,
- no authority over stage, verification, review, completion, or disposition,
- local-first egress; no sensitive content to a hosted engine,
- shadow first; promotion only after evaluation.

This is an evaluation hypothesis, not a settled behavior. Tracked by `DECISION-017`.

## Subagents and small models

Subagents are the clearest use case:

- each subagent has a narrow objective and a small budget,
- it should receive a scoped slice, not the parent's context,
- the map can anchor the subagent to the relevant nodes and return a delta,
- the subagent's retrieval result and outcome become training/eval data.

Requirements:

- a subagent request carries its own objective, stage, seed nodes, and budget,
- the map slice is scoped to the subagent's task, not the parent session,
- the parent remains authoritative for the task and the subagent's result is evidence,
- per-subagent token and cost budgets are enforced,
- a subagent with no map support falls back to generic retrieval.

Tracked by `SCOPE-007`.

## Evaluation and exit criteria

Compare three arms on real tasks:

1. generic only,
2. static WIP profile,
3. System-1 routing within the profile bounds (`DECISION-017`).

Record:

- tokens saved per task and per subagent,
- context precision/recall,
- task success,
- review quality,
- p50/p95 latency,
- map freshness/staleness,
- fallback rate,
- cost per successful task,
- routing accuracy against the arm that would have been best.

Evaluation must use held-out and out-of-distribution tasks, not only the repo the map was
tuned on.

### Keep/expand/retire decision (2026-10-24)

**Selected: B + D — tiered, time-boxed.**

- **B (tiered):** keep WIP as an optional profile for local models and subagents if it
  helps there; expand to other models only when it beats generic on both cost and outcome.
- **D (time-boxed):** first review when 20 real tasks and 10 subagent tasks are recorded,
  or after 6 weeks, whichever comes first. Fixed evaluation budget.
- **Expand** only with >= 10% token reduction or a measurable task/review improvement,
  no task-success regression, and no worse cost per successful task.
- **Keep tiered** if it helps local models/subagents but not frontier models.
- **Retire or keep experimental** if there is no measurable benefit after the review.
- A null result for System-1 routing does not block the tiered keep; it only means static
  profiles are sufficient for routing.

The decision is recorded in `FUTURE-PROOFING-017`; the review trigger is tracked there.

## Data and provenance

Record for every retrieval:

- provider and WIP version,
- capability and representation,
- map schema version,
- candidates, confidence, and provenance,
- plan signals,
- fallback reason,
- downstream task/review outcome.

This feeds the decision log and the owned data flywheel. It is subject to
`wiki/decision-log-egress.md`; code content is sensitive and local-first.

The emit slice (`SCOPE-023`/`SCOPE-024`) records retrieval dimensions on the
existing ORT performance telemetry `turn` sample (`retrieval_activated`,
`retrieval_provider`, `retrieval_profile`, `retrieval_representation`,
`retrieval_candidate_count`, `retrieval_budget`, `retrieval_skip_reason`,
`retrieval_fallback_reason`, `retrieval_freshness`, `retrieval_latency_ms`,
`retrieval_injected_tokens`): counts, labels, and timings only, with no paths
or code. Skipped matched-profile turns record `retrieval_skip_reason`
(`no_objective` | `no_seeds`); failed retrieval records
`provider_unavailable`; empty results record `no_matches`; stale/unknown map
fallback records `stale_map` and preserves the measured freshness. See
`wiki/agent-evaluation-strategy.md`.

The transcript surface (`SCOPE-025`) records the same provenance labels on the
user message metadata for every matched-profile turn, including skipped and
failed retrieval: `retrieval_activated`, `retrieval_provider`,
`retrieval_profile`, `retrieval_representation`, `retrieval_candidates`,
`retrieval_fallback_reason`, `retrieval_freshness`, `retrieval_skip_reason`.
Candidate paths remain only in the existing `retrieval_candidates` key for
responses; skipped/failed turns add no candidates.

The outcome-joined data contract (`SCOPE-008`) adds provider/version/map-schema
provenance (`retrieval_provider_version`, `retrieval_map_schema_version`,
`retrieval_max_confidence`, `retrieval_plan_signal_count`) plus a downstream
task-outcome join (`task_id`, `task_stage`, `task_verification_status`,
`task_review_status`, `task_reopened`) to the same `turn` record and emits a
`record_type = "task"` snapshot on task-state transitions. Labels and ids only;
no prompt, objective, notes, code, or candidate paths. The local surface is
`opencode-modded-rust debug perf` (including the per-task `tasks` summary),
governed export (`debug perf-export`, minimized allowlist with sensitivity and
retention manifest per `wiki/decision-log-egress.md`), and deletion
(`debug perf-prune`, atomic rewrite plus a text-free tombstone).

Tracked by `SCOPE-008` and `SCOPE-023`.

## Packaging and schema versioning

- The native provider must be consumable as a pinned artifact, not a per-machine C build.
- Reuse the `INFRA-006`/`INFRA-007` artifact path.
- Version the native provider and the map schema independently.
- A missing or incompatible artifact degrades to generic retrieval.
- The source build remains a contributor path.
- The shipped binary must be self-contained: the C core and grammars link statically, and
  the Tree-sitter query set is embedded and materialized to a version-keyed cache at
  runtime. It must not reference a build machine's `OUT_DIR`, checkout, or native cache.
  A missing query set is an explicit fallback reason, not a silent empty map.
- `debug scopemux-queries` prints the resolved query directory for packaging smoke tests.

Tracked by `FUTURE-PROOFING-016` and `INFRA-008`.

## Decision-layer integration

WIP supplies evidence; the decision layer decides:

| Decision class | WIP input / output |
|---|---|
| WIP routing | choose generic vs WIP, rung, budget, and sufficiency within profile bounds |
| Retrieval sufficiency | candidate coverage, anchors, confidence, token estimate |
| Compaction trigger | delta size, token estimates, which spans must survive |
| Review triage | delta, observability, duplicate/refactor signals |
| Model/tier routing | task complexity signal (advisory only) |

One-way rule: map -> decision -> runtime. The map never advances state, and the decision
layer never lets the map widen its own authority. A WIP-routing decision can narrow the
profile, never widen it.

Tracked by `DECISION-016` and `DECISION-017`.

## Gaps this closes

1. ScopeMux was absent from the substrate docs.
2. Activation was hardcoded to a model id.
3. No capability ladder; all-or-nothing.
4. No evaluation/exit criteria.
5. No data contract for retrieval provenance.
6. Packaging was not part of the substrate.
7. No versioned protocol or capability negotiation.
8. No decision-layer interaction.
9. Terminology was overloaded.
10. The "grep replacement" card undersold the role.

## Non-goals

- Replacing `opencode-lsp` or building a second LSP client.
- Adding a type checker, inference engine, or compiler frontend to ScopeMux.
- Owning task state, lifecycle, verification, review, or completion.
- Making ScopeMux a V1 hard dependency.
- A general-purpose platform for every harness.
- Treating heuristic links as truth.
- Sending private code to a hosted engine.
- Building a second core loop.

## Board

- `FUTURE-PROOFING-013` — Workspace Intelligence Protocol program (epic)
- `SCOPE-006` — map-backed locate tool with grep fallback (one WIP capability)
- `FUTURE-PROOFING-014` — WIP contract, capability negotiation, and versioning
- `FUTURE-PROOFING-015` — capability-profile activation
- `FUTURE-PROOFING-016` — artifact packaging and map schema versioning
- `FUTURE-PROOFING-017` — evaluation and keep/expand/retire criteria
- `DECISION-016` — map signals into retrieval, compaction, and review decisions
- `DECISION-017` — System-1 routing of WIP provider/rung/budget at runtime
- `SCOPE-007` — subagent-scoped workspace intelligence
- `SCOPE-008` — retrieval provenance and outcomes into the data flywheel
- `SCOPE-009` — map freshness/staleness SLOs
- `SCOPE-010` — language coverage and fallback matrix
- `SCOPE-011` — out-of-process WIP transport

## Open decisions

- Whether WIP transport should be stdio/JSON-RPC or another protocol.
- Whether a profile may enable WIP for frontier models, or only local/subagent paths in
  the first phase.
- Whether System-1 WIP routing is advisory or gated after evaluation. It cannot widen a
  profile either way.
