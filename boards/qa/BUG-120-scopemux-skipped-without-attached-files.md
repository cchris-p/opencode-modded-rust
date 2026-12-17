---
id: "BUG-120"
title: "ScopeMux retrieval is skipped for prompts without attached files"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/workspace-intelligence.md"
status: "qa"
created: "2026-12-17"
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


## Dev Notes (2026-12-17)

Implemented on branch `bug/BUG-120-scopemux-text-only-retrieval` (worktree
`~/worktrees/opencode-modded-rust/bug-120`):

- **Text-only activation:** `SessionPrompt::create_user_message` now runs
  retrieval for a prompt with zero `seed_files` when the matching capability
  profile selects the `scopemux` provider. Budget, language bound,
  freshness/fallback behavior, metadata recording, and the
  `retrieval provider selected` log line are preserved. No matching/generic
  profile keeps the existing generic behavior.
- **Query/objective derivation:** `build_request_with_prompt` /
  `retrieve_for_prompt` carry prompt text into `RetrievalRequest.objective`
  when there is no non-empty task objective. The native provider splits that
  objective into a deterministic, bounded set of literal search terms
  (code-like identifiers first, stopwords removed), because the core matches
  one literal term per query.
- **ScopeMux search refinement:** raw hits are deduplicated by stable candidate
  key, empty-path relationship placeholders are dropped, results are ranked and
  capped to one candidate per file (max 10 total), and non-attached candidates
  get bounded normalized source snippets (max 240 chars; comments/`#include`
  stripped). Already attached files are not re-read or re-injected as snippets.
- **Reminder usability:** `retrieval_context_reminder` keeps the 400-token
  budget, avoids duplicating a path in the symbol/provenance fields, and injects
  the candidate snippets so a no-`@file` answer is grounded in workspace content.
- **Workspace support/bounds:** `workspace_supported` treats a text-only
  request as supported when the workspace has at least one parseable source
  file (excluding standard ignored dirs); prose-only workspaces remain
  unsupported. Text-only results are filtered by the profile language bound
  after retrieval and record `unsupported_language` if all matches are
  excluded.
- **Docs:** updated `wiki/workspace-intelligence.md`,
  `invariants/workspace-intelligence.md`, `SCOPE-020`, and
  `FUTURE-PROOFING-015` for the text-only activation boundary and candidate
  refinement.

## Verification (self-QA; 2026-12-17)

All commands run in the worktree with the pinned native bundle:

```
export SCOPEMUX_PREBUILT_DIR="$HOME/.cache/opencode-modded-rust/native/linux-x86_64-b116e1e87608"
cargo fmt --all --check                         # clean
cargo test -p opencode-retrieval                # 7 passed
cargo test -p opencode-scopemux                 # 8 passed
cargo test -p opencode-scopemux --features native --lib  # 55 passed
cargo test -p opencode-session --lib            # 204 passed
cargo clippy -p opencode-session -p opencode-retrieval -p opencode-scopemux --all-targets  # completed; only pre-existing warnings
```

Unit tests added cover text-only activation/metadata, prompt objective
derivation, task-objective precedence, budget/language fallback, provider
generic fallback, query derivation from prompt text, candidate dedupe/cap/rank,
bounded snippets skipping attached files, and a native no-seed workspace search
that returns `account.h`/`main.c` with usable snippets.

## QA evidence — 2026-12-17 (agent self-QA, live Sail Qwen)

Target: worktree binary
`~/worktrees/opencode-modded-rust/.shared-target/debug/opencode-modded-rust`
(with native bundle `linux-x86_64-b116e1e87608`), isolated temp HOME/XDG,
server `--cwd /home/matrillo/apps/c-cpp-projects` (workspace `opencode.json`
unchanged: `sail/Qwen/Qwen3.6-35B-A3B` + `qwen-sail-experiment` profile).
Prompts used the sync `/prompt` route with explicit model so the Sail model was
honored; no owner TUI sessions were touched and the QA server was stopped.

- Warm map: attached-file warm-up on cold map logged the expected BUG-116
  bounded fallback
  `provider=generic profile="qwen-sail-experiment" ... candidates=0 fallback_reason="provider_unavailable"`
  and completed; after waiting 20s the map was warm for the test turns.
- Text-only test (exact acceptance prompt, no attachments), session
  `ses_5ff25d758f674d158d68f4e2e9196389`, user message
  `msg_012fc2c2-e786-45c6-ba66-7ca070c21115`:
  - Stored metadata: `retrieval_provider=scopemux`,
    `retrieval_representation=search`, 10 candidates including
    `c-alpha-bank/include/account.h` and `c-alpha-bank/src/main.c`, no fallback
    reason.
  - Log:
    `provider=scopemux profile="qwen-sail-experiment" representation=Search candidates=10 budget=400 fallback_reason="none"`.
  - Injected ScopeMux context included the `account.h` snippet (`DATA_FILE`,
    `Account` fields) and the `main.c` snippet (menu `1..3` and `0. Exit`).
  - Assistant: `model=sail/Qwen/Qwen3.6-35B-A3B`, `finish=stop`, `error=None`,
    zero tool calls. Answer stated `DATA_FILE` is `"data/accounts.dat"`,
    `accountNumber`/`name[MAX_NAME]`/`balance`, and menu options
    `1. Create Account`, `2. View Accounts`, `3. Deposit`, `0. Exit`.
- Attached-file regression, session
  `ses_6e8357c038a84ae4b4d2dd65acf7a837`:
  - `retrieval_provider=scopemux`, 2 unique candidates
    (`c-alpha-bank/src/account.c`, `cpp-banking-system/include/accounts/BankAccount.hpp`),
    no fallback; attached `account.c` was not re-injected as a snippet.
  - Assistant completed (`finish=stop`, `error=None`, 0 tool calls) with a
    grounded explanation of the file.
- BUG-119 Sail transport did not regress: all live turns ran on
  `sail/Qwen/Qwen3.6-35B-A3B` with `finish=stop` and no provider error.

## Disposition

Implemented and self-QA verified on branch
`bug/BUG-120-scopemux-text-only-retrieval`; card left in `qa` for owner
acceptance (text-only retrieval and answer evidence above marked **PASS**).

## Related

- `BUG-119` — Sail flex-only Qwen transport (fixed/qa).
- `FUTURE-PROOFING-015` — capability-profile activation.
- `SCOPE-020` — ScopeMux live-usage and owner-QA gate.
- `START-025` — retrieval-provider boundary for task context assembly.
- `wiki/workspace-intelligence.md`, `invariants/workspace-intelligence.md`.
