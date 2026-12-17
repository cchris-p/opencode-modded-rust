---
id: "BUG-120"
title: "ScopeMux retrieval is skipped for prompts without attached files"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/workspace-intelligence.md"
status: "todo"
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

## Related

- `BUG-119` — Sail flex-only Qwen transport (fixed/qa).
- `FUTURE-PROOFING-015` — capability-profile activation.
- `SCOPE-020` — ScopeMux live-usage and owner-QA gate.
- `START-025` — retrieval-provider boundary for task context assembly.
- `wiki/workspace-intelligence.md`, `invariants/workspace-intelligence.md`.
