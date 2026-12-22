---
id: "H-034"
title: "Overflow continuation contract, bounded tool results, and recovery errors - Handoff"
status: "ready"
created: "2026-12-21"
updated: "2026-12-21"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
investigation: "BUG-125"
items: ["BUG-114", "BUG-127", "BUG-126"]
---

# Overflow continuation contract, bounded tool results, and recovery errors - Handoff

## Objective

Make **every active model able to finish the task after a model switch or
provider overflow** on a shared session. Implement, in order:

1. `BUG-114` — the core compaction kernel: large tool results and actual
   streaming usage must trigger compaction, proactive compaction must apply to
   the same request, and compaction must stop retaining the entire bloated
   current-turn tail.
2. `BUG-127` — the product continuation contract: deterministic compaction
   marker ordering across shared-state merge/persistence/reload, guaranteed
   next-prompt recovery after a terminal overflow (including after switching
   models), and truthful, actionable overflow error messages.
3. `BUG-126` — safe binary/image handling: no unbounded base64 in textual
   tool results; bounded metadata/preview for text-only models and a
   capability-gated image attachment path for vision models; a central
   tool-result size bound.

Investigation card: **`BUG-125`** (`boards/todo/Investigate post-compaction
overflow continuation safety and read-tool binary context blowup
(ses_9daeadc8).md`). It records the live session evidence, the confirmed
accidental-recovery mechanism, and the split decision. This handoff is the
implementation wrapper for the cards above.

## Required reading and constraints

- `AGENTS.md`, `invariants/coding-session-behavior.md`.
- `BUG-125`, `BUG-114`, `BUG-127`, `BUG-126` cards in full.
- Relevant source paths:
  - `crates/opencode-session/src/prompt.rs`:
    `should_compact` (`:3391`), `token_usage_from_messages` (`:3254`),
    proactive trigger/retry block (`:1600-1635`), reactive overflow branch
    (`:1687-1720`), `filter_compacted_messages` (`:3242`),
    `resolve_model_limits` (`:3293`), `prune_after_loop` (`:3699`),
    `trigger_compaction`/`reactive_compact`/`compact_history`
    (`:3775-3852`), `parts_to_content` file/image handling (`:2853-2970`),
    tool-result materialization (`:2450-2630`).
  - `crates/opencode-server/src/routes.rs`: `merge_session_snapshot`
    (`:4435`), `apply_session_snapshot` (`:4514`).
  - `crates/opencode-storage/src/repository.rs`: `list_for_session`
    (`:852-863`), `sync_for_session` (`:1231`).
  - `crates/opencode-tool/src/read.rs`: `MAX_BYTES` (`:13`),
    `handle_binary_file` (`:237-273`).
  - `crates/opencode-tool/src/webfetch.rs`: `MAX_RESPONSE_SIZE` (`:7`),
    image base64 inline (`:165-198`).
  - `crates/opencode-provider/src/provider.rs` (`ModelInfo.supports_vision`),
    `crates/opencode-provider/src/openai_chat.rs:346-393` (file/image
    serialization), `crates/opencode-provider/src/models.rs:339`
    (`supports_vision` helper).
- Non-negotiable behavior:
  - Never retain/send a huge current-turn tool-result tail across compaction
    retry; preserve the newest user prompt and valid
    tool-call/tool-result pairing (`BUG-114`).
  - Switching models shares session history; only the active model's declared
    limits govern compaction/overflow. Do not assume model isolation, and do
    not require a new session when a follow-up can recover (`BUG-127`).
  - Do not "just block images": bounded binary handling + capability-gated
    vision attachment for vision models + bounded metadata/notice for
    text-only models; never raw base64 in tool-result text (`BUG-126`).
  - Provider-valid sequence and durable session state must survive
    compaction, snapshot merge, DB sync/reload, and model changes.
  - Terminal overflow error text must be accurate and actionable; keep
    original provider error detail. Prefer structured error kinds over
    string-only checks.
  - Durable wrap-up state belongs in board cards/handoffs/on disk, not in the
    500-char compaction summary.
  - No comment-only changes; follow repo style; run assertions/tests you add.

## Dependencies and ordering

**Strict sequence: `BUG-114` -> `BUG-127` -> `BUG-126`.** Reasons:

- `BUG-127`'s recovery/error contract depends on `BUG-114` actually shrinking
  the current request/tail; otherwise fixing ordering alone can make the next
  prompt fail again.
- `BUG-126` reduces the trigger and adds notices, but is not a substitute for
  compaction fixes; all three touch `crates/opencode-session/src/prompt.rs`,
  so keep their edits sequential (avoid concurrent worktrees editing the same
  function regions unless ownership boundaries are agreed).
- `BUG-126` may land before `BUG-127` if the owner chooses, but do not treat
  it as satisfying `BUG-127` acceptance.

## Phase 0 - preparation

1. Sync the checkout to the `development` branch (verify PR base) and create
   an implementation branch/worktree for the first item. The working tree
   currently has `BUG-125` plus this handoff and the new cards committed;
   start from that commit.
2. Read `BUG-125` evidence and the three implementation cards in full.
3. Capture baseline: run the relevant existing tests and, if useful, a focused
   test/repro of a single oversized tool result blowing context. Do not
   modify unrelated work.

## Phase 1 - `BUG-114` compaction kernel

Implement the card's Scope and Acceptance criteria. Required outcomes:

- `token_usage_from_messages` uses the real streaming usage metadata (the
  `"usage"` object/`prompt_tokens`/completion fields) with compatibility for
  existing stored keys; `should_compact` accounts for `ToolResult` content
  (use the bounded estimate consistent with the tool-result cap from
  `BUG-126`), not only `PartType::Text`.
- Proactive compaction re-filters the request built for the same step, not
  only later steps; do not send the pre-compaction `filtered_messages`
  snapshot after triggering compaction.
- `compact_history`/reactive retry does not preserve an oversized
  current-turn tail: prune/truncate older tool results in the current turn
  before resending (or equivalent bounded strategy), while preserving the
  pending user prompt and provider-valid tool-call/tool-result pairing.
- Cover the fallback where there is nothing older to compact, and add
  regression tests for a long tool-result turn overflowing a declared window,
  compaction shrinking before retry, and provider-valid output.
- Mention/verify the interaction with `BUG-126`'s central bound so both do not
  double-truncate incoherently.

Verification gate before `BUG-127`:

- Targeted `opencode-session` tests pass; no regression in existing
  compaction/reactive tests (`prompt.rs` tests around `:5549-5655`,
  `:6826-6915`).
- `cargo fmt --check` (and clippy/typecheck per repo) passes for touched
  crates; add evidence to `BUG-114`; open/merge PR to `development` and move
  card to `qa` (normal board workflow).

## Phase 2 - `BUG-127` deterministic continuation + error UX

Implement the card's Scope and Acceptance criteria. Required outcomes:

- **Compaction marker ordering is deterministic.** Decide and enforce where
  the marker sits relative to the failed turn/newest prompt so
  `filter_compacted_messages` drops the bloated failed-turn tail on the next
  prompt while keeping the newest user prompt. Make `compact_history`,
  shared-state `merge_session_snapshot`, and storage reload/sync agree; do
  not depend on append-by-new-ID or `created_at` accidentally placing the
  marker after the oversized tool result. Preserve tool-call/tool-result
  pairing across merge/reload.
- **Next-prompt recovery contract.** After any terminal overflow error (even
  when same-turn retry could not shrink enough), the next prompt on the same
  session must succeed from compacted history on the active model, including
  after a provider/model switch; add a regression for the
  `ses_9daeadc8...`-shaped scenario (model A oversized result -> model B
  wrap-up prompt -> small prompt tokens).
- **Model-switch semantics:** keep shared session history and per-active-model
  limits; test switching doesn't break resumability or require isolation.
- **Truthful error messages:** replace the unconditional
  `Context overflow persisted after compaction; start a new session` when a
  follow-up can resume. Name model/limits/approx request size, what
  compaction did (dropped/retained tail), and real recovery action (e.g. send
  a short follow-up like `continue`); reserve "start a new session" for the
  genuinely unrecoverable/no-prior-prompt case. Add structured error kind(s)
  or equivalent so TUI/CLI can render recovery without only parsing provider
  JSON; preserve original error details. Update tests expecting old strings.
- Coordinate with `BUG-126` so bounded/omitted tool-result notices are shown
  consistently.

Verification gate:

- New tests for marker order through merge + persistence round trip; next
  prompt recovery after terminal overflow; model switch; tool pairing; error
  branch wording; targeted `opencode-server` / `opencode-storage` /
  `opencode-session` tests.
- Record evidence on `BUG-127`, merge PR to `development`, move card to `qa`
  (or keep card open until all tests pass).

## Phase 3 - `BUG-126` bounded tool results and safe image path

Implement the card's Scope and Acceptance criteria. Required outcomes:

- `read` no longer inlines unrestricted base64 for images/PDFs; apply bounded
  handling in `handle_binary_file`:
  - vision-capable active model (`supports_vision` from model catalog /
    provider metadata, not name guessing) gets a size-bounded image/file
    attachment through the existing `PartType::File` / `image_url` serialization
    path (with downscale/reject-over-cap policy and clear errors);
  - text-only/unknown-vision model gets bounded metadata/preview + explicit
    "not inlined / use vision model or tool" notice and **no base64 blob**.
- `webfetch` image/binary responses use the same bounded policy instead of
  embedding base64 text up to 5 MB.
- Add/centralize a tool-result size bound on the path where tool outputs
  become `PartType::ToolResult` (including MCP/future tools), preserving
  paired result IDs and setting `truncated: true` + a clear omission notice.
- Tests: large PNG on text-only model (small result, no base64, token usage
  stays under window), image on vision model (bounded attachment path),
  over-cap behavior, webfetch image, central cap with tool pairing preserved.
- Coordinate the central cap's limit/notice with `BUG-114`'s compaction
  estimate and `BUG-127`'s error/metrics wording.

Verification gate:

- Targeted `opencode-tool` + session tests pass; `ort-build` builds cleanly;
  run lint/typecheck (`cargo fmt --check`, `cargo clippy` per repo). Record
  evidence on `BUG-126`, merge PR to `development`, move card to `qa`.

## Final handoff completion

- All three covered cards (`BUG-114`, `BUG-127`, `BUG-126`) implemented,
  tested, with evidence recorded and moved to `qa` (or `done` if QA/owner
  evidence recorded).
- `BUG-125` updated with links to implementation cards/PRs and final result;
  this handoff's status updated to `complete` only when all covered PRs are
  merged. If anything remains human-gated, record it in `needs_human` and the
  relevant card rather than marking complete.
- Run the exact live-shaped verification: oversized image/tool result cannot
  produce a multi-million-token request; after an overflow terminal error a
  short follow-up (including after model switch) resumes and can write a
  board/handoff update; TUI/CLI error text gives truthful recovery action.
- Confirm no orphan servers/tasks from QA; clean branches as per repo
  workflow.

## Implementation sequence (copy/paste)

1. Prep: sync `development`, create implementation branch/worktree, read
   `BUG-125`, `BUG-114`, `BUG-127`, `BUG-126`, run baseline tests.
2. `BUG-114`: fix usage/tool-result compaction estimate, re-filter same-step
   request, trim/prune current-turn tail, add tests; commit, PR, merge to
   `development`, record evidence, move to `qa`.
3. `BUG-127`: fix deterministic compaction-marker ordering across
   compact/merge/persistence/reload; enforce next-prompt and model-switch
   recovery; implement truthful structured error messages; tests; commit, PR,
   merge, evidence, move to `qa`.
4. `BUG-126`: bound `read`/`webfetch` binary output, capability-gated image
   attachment vs text-only metadata/notice, central tool-result cap; tests;
   `ort-build`/lint; commit, PR, merge, evidence, move to `qa`.
5. Update `BUG-125` with implementation links/outcome; verify live-shaped
   scenario; move handoff to `complete` when all PRs are merged.

## BUG-128 reconciliation (2026-12-22) — manual-only compaction invariant

Owner invariant (BUG-128): compaction is exclusively user-initiated via `/compact`;
ORT must never compact automatically for any reason. This supersedes the automatic
compaction assumptions in the objective, constraints, Phase 1, Phase 2, and
implementation sequence above:

- BUG-114's compaction kernel (`compact_history`, current-turn tail trim, timestamp
  normalization) remains, but is reachable only through manual
  `POST /session/{id}/compaction` -> `compact_session_history`.
- Proactive `should_compact`/`trigger_compaction`, reactive overflow compact-and-retry,
  `prune_after_loop`, and the `LlmProcessor` automatic compaction path are removed.
- BUG-127's overflow contract is now a non-mutating terminal error instructing the user
  to run `/compact` or start a new session; do not restore automatic compaction or
  same-turn retry.
- BUG-126 is unaffected and remains required to bound tool results at the source.
