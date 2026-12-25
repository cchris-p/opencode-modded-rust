---
id: "BUG-120"
title: "ScopeMux retrieval is skipped for prompts without attached files"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/workspace-intelligence.md"
status: "done"
created: "2026-12-17"
updated: "2026-12-17"
---

# ScopeMux retrieval is skipped for prompts without attached files

## Intake

- Source: owner QA in session `ses_a4ff4326c6f54cff9becd69058e85b2f`
  (`/home/matrillo/apps/c-cpp-projects`, model
  `sail/Qwen/Qwen3.6-35B-A3B`, active `qwen-sail-experiment` ScopeMux profile).
- Severity: P2 — attached-file prompts do invoke ScopeMux, but text-only
  workspace questions get no retrieval at all, so ScopeMux cannot demonstrate
  value outside `@file` attachments.
- Related: `BUG-119` (Sail Qwen transport), `FUTURE-PROOFING-015`
  (capability-profile activation), `SCOPE-020` (owner ScopeMux QA gate),
  `START-025` (retrieval-provider boundary).

## Reproduction

1. In the live TUI on `sail/Qwen/Qwen3.6-35B-A3B`, send a prompt with no
   attached files and no tool use:
   `Without attaching any files and without calling any tools: from workspace context alone, in the c-alpha-bank project, what is DATA_FILE defined as, what are the fields of struct Account, and what numbered menu options does the program present?`
2. Stored user message `msg_c12ca438-9b30-44da-b18e-de290f0d9c42` has none of
   `retrieval_provider`, `retrieval_representation`,
   `retrieval_candidates`, or `retrieval_fallback_reason`.
3. Assistant message `msg_d7afafb50ffeY35TPWwVyKBPeO` (model
   `sail/Qwen/Qwen3.6-35B-A3B`, `finish=stop`) replied:
   "I don't have that information from context alone — I haven't seen the
   header file, main program, or build config in this conversation. … Without
   reading the files, I can't answer accurately."

Contrast: the earlier `@c-alpha-bank/src/account.c` turn
(`msg_da2d1639-a40b-49e1-89ce-d7341aaf94da`, 17:04) did record
`retrieval_provider=scopemux`, `retrieval_representation=search`, 20
retrieval candidates (all `c-alpha-bank/src/account.c`), with no fallback
reason. But that turn also had the full file inlined via `@file`, and the
agent called the `read` tool on it, so the reply did not prove ScopeMux added
context.

## Root cause

- `crates/opencode-session/src/prompt.rs:431` builds `seed_files` only from
  `PartInput::File` (non-`data:` URLs), then `prompt.rs:464` skips retrieval
  entirely: `if seed_files.is_empty() { None } else { retrieve(...) }`.
- `crates/opencode-session/src/retrieval.rs:43` (`build_request_with_budget`)
  derives the request objective from `session.task`; for a chat turn with no
  task it sets `objective: String::new()` and carries no prompt-text query.
- `crates/opencode-session/src/retrieval.rs:135`
  (`retrieval_context_reminder`) injects only `scopemux` candidates, so with
  no retrieval call there is no ScopeMux context.

## Required change / decision

First decide the activation policy: either

- (preferred if ScopeMux is meant to be general workspace intelligence) run
  retrieval for text-only prompts whenever the active capability profile
  enables it, deriving the request query/objective from prompt text and/or
  task state even with zero `seed_files`; or
- explicitly document that ScopeMux is file-seeded only and adjust the QA
  expectations/UI so it is not presented as answering general workspace
  questions.

If implementing text-only retrieval:

- Relax the `seed_files.is_empty()` skip when an active profile permits it;
- carry the prompt text / task objective into `RetrievalRequest` so an empty
  seed list still produces a meaningful query;
- preserve profile budget, language bounds, freshness checks, and generic
  fallback;
- avoid duplicate/expensive retrieval on the already attached-file path;
- record deterministic metadata/logs (`retrieval_provider`, candidates,
  representation, fallback reason) for text-only turns.

## Acceptance

- With `qwen-sail-experiment` active, a text-only workspace question with no
  `@file` produces either `retrieval_provider=scopemux` with relevant
  candidates or a recorded explicit fallback reason (not missing metadata).
- The no-`@file` test question above is answerable from workspace context
  (DATA_FILE, Account fields, main menu) or clearly reports fallback.
- Attached-file turns continue to work and do not regress `BUG-119`.
- Unit tests cover text-only activation, query derivation, budget/fallback,
  and unchanged attached-file behavior.
- `wiki/workspace-intelligence.md` and `invariants/workspace-intelligence.md`
  state the activation boundary, and `SCOPE-020` QA criteria reflect it.

## Non-goals

- Do not change the Sail background Responses transport (`BUG-119`).
- Do not make ScopeMux mandatory or the default provider.
- Do not remove `@file` attachment support.

## Related

- `BUG-119` — Sail flex-only Qwen transport (fixed/qa).
- `FUTURE-PROOFING-015` — capability-profile activation.
- `SCOPE-020` — ScopeMux live-usage and owner-QA gate.
- `START-025` — retrieval-provider boundary for task context assembly.
- `wiki/workspace-intelligence.md`, `invariants/workspace-intelligence.md`.

## Dev Notes (2026-12-17)

- Owner directed implementing text-only ScopeMux retrieval (not a
  file-seeded-only product scope).
- `crates/opencode-session/src/prompt.rs`: when the active capability profile
  selects `scopemux`, a prompt with no `@file` seeds and non-empty text (or an
  authoritative task) triggers retrieval; the prompt text is passed to the
  retrieval request. Attached-file prompts keep the existing seed/objective
  path.
- `crates/opencode-session/src/retrieval.rs`: added `build_request_with_prompt`
  and `retrieve_with_prompt`; a task-free request with no seed files uses the
  trimmed prompt text as `RetrievalRequest.objective` (task objective wins when
  a task exists), while seeded task-free requests keep the prior empty
  objective. `profile_rejects_request` no longer pre-rejects text-only requests
  on a language bound; `enforce_profile_languages` filters returned map
  candidates to the profile's allowed languages (setting
  `unsupported_language` if everything is filtered out). Budget/default and
  generic fallback remain intact.
- `crates/opencode-scopemux/src/lib.rs`: `workspace_supported` accepts a
  text-only request with a non-empty workspace root (map discovery decides
  parsed files). Added `text_only_search_terms` to reduce natural-language
  prompt text to at most six ranked search terms (identifiers/file names/paths
  first, prose stopwords skipped).
- `crates/opencode-scopemux/src/provider.rs`: `search_candidates` keeps the
  anchored query unchanged for file-seeded requests; text-only requests query
  the whole persistent map with the derived terms, dedupe blocks, sort by score,
  and cap at `SEARCH_MAX_HITS` (20). Added native regression test
  `native_text_only_search_uses_objective_without_seeds`.
- `scripts/scopemux-qa-check.sh`: added `--text-only` and `--prompt` options
  and prints the observed `fallback_reason`.
- Docs/criteria updated: `wiki/workspace-intelligence.md`,
  `invariants/workspace-intelligence.md`, and `SCOPE-020` Scope criteria now
  state text-only prompts must activate ScopeMux without requiring `@file`
  seeds.

### Verification (branch)

- `cargo fmt --all --check` — pass.
- `TMPDIR=<realpath> SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session`
  — full suite pass (retrieval `17/17`; text-only prompt metadata `2/2`).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-scopemux` — `9/9` pass
  (includes `workspace_supported_allows_text_only_requests`,
  `text_only_search_terms_prefer_identifiers_file_names_and_paths`).
- `SCOPEMUX_PREBUILT_DIR=<cached> cargo test -p opencode-scopemux --features
  native native_text_only_search_uses_objective_without_seeds` — pass.
- `SCOPEMUX_PREBUILT_DIR=<cached> cargo build -p opencode-cli` — pass.
- Live QA against the branch build with `scripts/scopemux-qa-server.sh` /
  `scripts/scopemux-qa-check.sh` on `~/worktrees/scopemux-qa` (`sample.rs`):
  - file-seeded positive: `provider=scopemux candidates=20 fallback_reason="none"` — PASS;
  - text-only default prompt: `provider=scopemux candidates=20 fallback_reason="none"` — PASS;
  - text-only identifier prompt (`Worker.count` / `helper`): `provider=scopemux candidates=16 fallback_reason="none"` — PASS;
  - generic direction (`opencode-go/deepseek-v4.1-flash`): `provider=generic candidates=0 fallback_reason="no_matches"` — PASS;
  - forced fallback (`OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS=0`): `provider=generic fallback_reason="provider_unavailable"` — PASS;
  - text-only answerability prompt on `sample.rs` produced a ScopeMux-backed answer referencing `Worker`, `helper`, `run`, `bump` from workspace context.
- Merged-development `ort-qa.sh all` and post-merge ScopeMux QA: see QA Report below.

## QA Report — 2026-12-17 (merged `development`)

- Artifact: `target/debug/opencode-modded-rust` built from merged `development`
  at `74102b5` (`opencode-modded-rust 0.1.21`, sha256
  `451a0db89fe84c95fed949c9c1e17f10535fe913a50670f5b5e99804bfe251ae`).
- `QA_BIN=target/debug/opencode-modded-rust scripts/qa/ort-qa.sh all`:
  **ALL CHECKS PASSED** (16 checks; log `/tmp/ort-qa-all-bug120.log`).
- Live ScopeMux QA on merged `development`:
  - file-seeded positive (`sample.rs`): session `ses_ce49019dee2b41658989b0ee3d9ca52c`
    — `provider=scopemux candidates=20 fallback_reason="none"` PASS;
  - text-only default prompt: session `ses_faf8f0464b884cd38c8d3159a164b76a`
    — `provider=scopemux candidates=20 fallback_reason="none"` PASS;
  - text-only identifier prompt (`Worker.count` / `helper`): session
    `ses_13f38f7014a74a4dbc902aab0234cdfe` — `provider=scopemux candidates=16
    fallback_reason="none"` PASS;
  - exact BUG-120 text-only prompt on a synthetic `c-alpha-bank` fixture
    (`DATA_FILE`, `struct Account`, menu): session
    `ses_7c9930910d0f4efcaf5b6ade36016b8e` — `provider=scopemux candidates=8
    fallback_reason="none"` PASS;
  - generic direction (`opencode-go/deepseek-v4.1-flash`): session
    `ses_31608c0305d34eed85395e6164c26eb9` — `provider=generic candidates=0
    fallback_reason="no_matches"` PASS;
  - forced fallback (`OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS=0`): session
    `ses_6b8fb71ffa57403f844526c81a971edb` — `provider=generic candidates=0
    fallback_reason="provider_unavailable"` PASS;
  - answerability prompt on `sample.rs`: session
    `ses_dfb6fce8bf0f47bba9e3f51d7e4ed852` — answer identified `Worker`,
    `new`, `bump`, `helper`, and `run` from workspace context and the server log
    recorded `provider=scopemux candidates=20`.
- CI on PR #296: `fmt`, `check`, `clippy`, `test`, and `native (ubuntu-22.04)`
  passed; `Native artifacts build (macos-15)` cancelled by runner availability
  (ubuntu build passed; not a code failure).
- Acceptance met; promotion `qa -> done` recorded 2026-12-17.

## Merge Closeout (2026-12-17)

- PR #296 (`bug/BUG-120-text-only-scopemux-retrieval`) merged into `development`
  at merge commit `74102b5`.
- Local and remote PR branch deleted; checkout returned to synced `development`.

## Refinement resolution (2026-12-22, PR #297)

- PR #297 was originally opened from the pre-#296 base with a parallel text-only
  implementation plus candidate refinement; it conflicted with merged
  `development`. Resolved by preserving the merged `development` behavior
  (BUG-120 activation, SCOPE-024/025 telemetry, SCOPE-026 perf reader, and
  core keyword pull search) and layering the still-relevant refinement:
  - map search candidates drop empty-path relationship placeholders, dedupe
    repeated hits keeping the highest score, rank deterministically, and cap to
    one candidate per file (max 10);
  - candidates not already attached receive bounded (240-char) source snippets;
    attached files are not re-read/re-injected; the context reminder dedupes
    path duplication in symbol/provenance and carries up to 400 chars of snippet;
  - text-only workspace support requires at least one parseable source file
    (prose-only workspaces fall back explicitly);
  - task requests with an empty objective derive it from the prompt text.
- Unit tests cover candidate dedupe/filter/rank/per-file cap, snippet bounds and
  attached-file skipping, and text-only workspace support scanning.
