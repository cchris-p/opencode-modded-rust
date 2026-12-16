---
id: "BUG-084"
title: "Parity evaluation: pending question/permission prompt must not leave the chat looking active (vs vanilla, code-level)"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-12-04"
updated: "2026-12-15"
---

# Parity evaluation: pending question/permission prompt must not leave the chat looking active

## Parity evaluation (2026-12-13)

Reframed by the owner: stop chasing an absolute "100% parity" (that was hyperbole,
and full OpenCode parity is deferred per the product stance). Evaluate **only**
whether ORT matches vanilla's code-level behavior for the pending
question/permission suspend contract, and close this bug if the owner-visible
defect is absent.

- **Reference (code-level only):** the vanilla source in `$HOME/repos/opencode-modded`
  (mirror of `anomalyco/opencode`) on branch `dev`, fetched fresh before comparing;
  record the exact commit used. **Do not run the vanilla binary.** The last recorded
  pin `f54ce313b99a6661d7758ad042f7a6e05c8e0972` (`1.18.31`, `GATE-004`) is history,
  not the comparison target. *This checkout is absent on this machine today, so the
  evaluation's first step is to provision it and fetch `dev`.*
- **Non-goals:** byte-for-byte TUI rendering parity, and general OpenCode parity.

### Parity checks (each: ORT behavior vs vanilla source)

| # | Surface | Vanilla behavior to confirm in code | ORT today |
|---|---|---|---|
| 1 | Question pending, main session | loop suspends; no second provider step/tool call; TUI waiting state; input blocked | fixed via `awaiting_input`; re-verify |
| 2 | Permission pending, main session | same as #1 | fixed; re-verify |
| 3 | Child `task` question | child question surfaces/aggregates | covered by `BUG-056` option A |
| 4 | Child `task` permission | vanilla behavior (prompt vs auto-allow) | child runner installs no permission callback, so `ask_permission` auto-approves (`routes.rs`); candidate divergence |
| 5 | Pending discovery while `Running` | event not dropped/coalesced | ORT skips full sync while running, relies on `session.updated` + 200 ms throttle |
| 6 | TUI active-state derivation | not solely `SessionStatus` | `awaiting_input` derived from prompt-open booleans |

### Evidence to record

- `scripts/qa/ort-qa.sh question-pause permission-pause tui-question-pause tui-permission-pause`
  — record PASS + the pane text (`waiting for your answer`, no spinner/running).
- Map each ORT code path above to the vanilla source function it claims parity with.
- For #3/#4, state whether vanilla prompts for a `task` subagent permission and
  whether ORT matches; if it diverges, link the follow-up card.

### Disposition rule (establishes done criteria)

- **If checks #1-#2 pass and every remaining difference (#3-#6) is either
  vanilla-identical or tracked on its own card, move `BUG-084` to `done`** with the
  filled table as the evidence record.
- **If a real main-session question/permission divergence remains, keep it in `todo`**
  with only that gap and its scope. Do not reopen the full recurrence list.

## Parity evaluation result (2026-12-15) - DONE

Reference commit: vanilla source checkout at `$HOME/repos/opencode-modded`,
branch `dev`, fetched fresh: `f54ce313b99a6661d7758ad042f7a6e05c8e0972`
(unchanged from the recorded pin). Vanilla binary was not run.

QA checks (`scripts/qa/ort-qa.sh`, development build):

- `question-pause` (server): PASS - pending prompt parked the run, resumed only after answer.
- `permission-pause` (server): PASS - pending prompt parked the run, resumed only after answer.
- `tui-question-pause`: PASS - pane showed `Question` modal + `waiting for your answer`, no spinner/running; resumed after answer.
- `tui-permission-pause`: PASS - pane showed `Permission` modal + `waiting for your answer`, no spinner/running; resumed after answer.

Filled parity table:

| # | Result | ORT code path vs vanilla code | Disposition |
|---|---|---|---|
| 1 | PASS | `question_callback_for` (`crates/opencode-server/src/routes.rs:7842`) awaits its waiter; vanilla `question.ask` (`packages/opencode/src/tool/question.ts:24`) awaits `Question.Service.ask` (`packages/opencode/src/question/index.ts`, Deferred). No second provider step. | Parity |
| 2 | PASS | `permission_callback` (`routes.rs:4892`) awaits its waiter; vanilla `Permission.ask` (`packages/opencode/src/permission/index.ts:67`) awaits Deferred after rule evaluation. | Parity |
| 3 | PASS | Child runner installs `with_ask_question_callback(question_callback_for(...))` (`routes.rs:4112`); `pending_questions_for_session` includes descendants (`routes.rs:8012`); vanilla child asks publish with child sessionID and TUI aggregates children (`packages/tui/src/routes/session/index.tsx:236-239`). | Parity (BUG-056 option A) |
| 4 | DIVERGENT | Vanilla child tool context asks with child sessionID (`packages/opencode/src/session/tools.ts:60,81`); TUI aggregates child permissions (`routes/session/index.tsx:232-235`). ORT child runner has no `with_ask_callback` (`routes.rs:4112`), so `ToolContext::ask_permission` returns `Ok(())` (`crates/opencode-tool/src/tool.rs:619-625`) and the ask auto-approves; TUI also filters permissions to the exact active session (`crates/opencode-tui/src/app/app.rs:4198-4200`). | Tracked separately in **BUG-111** |
| 5 | PASS (equivalent) | Vanilla TUI consumes `permission.asked` / `question.asked` events directly (`packages/tui/src/context/sync.tsx:196,243`). ORT server emits `session.updated` on `question.request` (`routes.rs:7892`) and `permission.request` (`routes.rs:4967`); TUI `SessionUpdated` syncs immediately or stores `pending_session_sync` (200 ms throttle, `app.rs:64-72,1132`) and Tick retries. `sync_session_from_server` calls `sync_pending_interactions` during running. No drop/coalesce loss observed. | Equivalent transport, no defect |
| 6 | PASS (equivalent) | Vanilla hides `session_prompt` and renders the permission/question prompt while one is pending (`packages/tui/src/routes/session/index.tsx:240-241,1297-1307`), so no active spinner is visible. ORT sets `awaiting_input` from open prompt booleans (`app.rs:5228,5315`), suppresses the spinner (`app.rs:5242`), and shows `waiting for your answer` (`crates/opencode-tui/src/components/prompt.rs:1562`). | Parity on the defect; prompt stays visible with waiting text |

Done rule applied: checks #1-#2 pass; #3/#5/#6 are vanilla-identical or
behaviorally equivalent; the remaining #4 difference is tracked on its own
card (`BUG-111`). Moved to `done`.

Follow-up filed: **BUG-111** - child `task` subagent permission asks auto-approve
and are not surfaced in the parent TUI.


The sections below are the historical investigation trail for this card.

## Summary

When `ort` presents a `question` or a permission ask, the run actually parks on
the user's answer (the suspend contract works), but the TUI kept rendering the
turn as **active**: an animated spinner, `thinking  esc interrupt`, and the tool
row as `running…`. To the operator the chat looked like it was still thinking and
continuing the task instead of stopping for input. The operator's requirement is
that both the question menu and the permission prompt stop the chat entirely
until they are answered.

This is a **display/state honesty defect**, not a runtime suspend bug. The
runtime is covered by `BUG-056` (question) and `FEAT-043` (question permission
integration); this card covers the shared TUI state for both prompt surfaces.

## Reported behavior (owner, 2026-12-04)

> ort asks a question and instead of stopping, it continues with the task as well
> as thinking (same thing happens with permissions too). Both permission ask and
> questions menu popups should stop the chat entirely until those are answered.

## Root cause

The TUI derived "is the turn running?" only from the session status
(`SessionStatus::Running`/`Retrying`), which stays non-idle while the run is
parked on an answer:

- `crates/opencode-tui/src/app/app.rs` `sync_prompt_spinner_state`: set the
  spinner active whenever status was not `Idle`, with no awareness of an open
  question/permission prompt.
- `crates/opencode-tui/src/components/prompt.rs` `status_line_for_session`:
  rendered `thinking  esc interrupt` for `SessionStatus::Running`.
- `crates/opencode-tui/src/components/session.rs`: marked the first unresolved
  tool call of the active assistant message as `running…`
  (`is_active_assistant` -> `running_tool_call`), even when that tool was the one
  waiting on a permission/question.

Headless QA proved the runtime issued **no** second provider step while the
prompt was pending, so the spinner/"thinking"/"running…" display was false.

## Fix (2026-12-04)

Added an `awaiting_input` state to `AppContext`, set whenever a question or
permission prompt is open, and used it to stop presenting the parked run as
active:

- `crates/opencode-tui/src/context/app_context.rs`: new `awaiting_input` flag +
  `set_awaiting_input` / `awaiting_input`.
- `crates/opencode-tui/src/app/app.rs`: `sync_prompt_spinner_state` and `draw`
  set `awaiting_input = permission_prompt.is_open || question_prompt.is_open`;
  the prompt spinner is not activated while awaiting input.
- `crates/opencode-tui/src/components/prompt.rs`: `status_line_for_session`
  renders `waiting for your answer` instead of `thinking  esc interrupt` while a
  prompt is open.
- `crates/opencode-tui/src/components/session.rs`: `MessageRenderCtx` carries
  `awaiting_input`; the active assistant is not treated as running, so the
  unresolved tool call no longer renders `running…`.

Input was already blocked while these prompts are open (key handling returns
early in `App::handle_event`), so no new-prompt submission change was needed.

## Verification (agent-run, isolated HOME/DB, mock provider)

New QA checks added to the `QA-003` suite; see `docs/qa-self-qa.md`.

- `scripts/qa/ort-qa.sh question-pause` and `permission-pause` (server path):
  PASS - pending prompt parks the run (no second conversation provider step for
  4s), and the run resumes after the answer/reject.
- `scripts/qa/ort-qa.sh tui-question-pause` and `tui-permission-pause` (real TUI
  in tmux): PASS - the TUI shows the prompt, the run stays parked, and it resumes
  after the answer.
- Before the fix the TUI pane during a pending prompt showed
  `⠧ thinking  esc interrupt` (question) and `→ read  running…` +
  `⠦ thinking  esc interrupt` (permission). After the fix the same panes show
  `waiting for your answer` with no spinner/running indicator.
- `cargo fmt --all -- --check` clean; `cargo test -p opencode-tui --lib` -> 262
  passed; `scripts/qa/ort-qa.sh all` -> ALL CHECKS PASSED on the development
  build.

## Residual

- The installed/stable `v0.1.6` binary (`88e0502`) still renders the old
  "thinking/running" state; this fix is on `development` and needs the normal
  `development -> main` release to reach the live `ort` on the fleet.
- This harness covers main-session questions and permission asks. A subagent
  (`task`) question is covered by `BUG-056`'s option-A aggregation and still
  wants a live subagent check.

## Related

- `BUG-056` - session continues instead of stopping when the `question` tool is
  presented; the runtime suspend contract this card's display now matches.
- `FEAT-043` - question permission integration parity.
- `BUG-057` - interrupt does not stop a thinking turn (adjacent running-state /
  control surface).
- `QA-003` - ORT self-QA suite; hosts the new pause checks.

## Release - 2026-12-04 (v0.1.7 shipped and deployed)

- Release PR #223 (`development -> main`) merged as `6dc24cb`; `v0.1.7`
  published with Linux/macOS/native assets and the manifest.
- Fleet deploy: all active machines verified at `6dc24cb`; inactive/disabled
  skipped (`~/.local/share/ort/deploy-reports/standards-deploy-ort-20261204T224003Z.tsv`).
- Post-deploy QA on the installed `v0.1.7` binary: `scripts/qa/ort-qa.sh all`
  PASSED, including `tui-question-pause` and `tui-permission-pause` (the panes
  show `waiting for your answer`, no spinner/`running…`).
- Card stays in `qa` for owner live confirmation; the code and release are
  delivered.

## Recurrence on v0.1.9 - 2026-12-06 (another attempt needed)

Owner report on the installed stable binary:

> version 0.1.9 is installed. when questions are asked or when permissions are
> requested, chat keeps going instead of stopping. update board item. we need yet
> another attempt

Verified locally:

- Installed artifact `~/.local/share/ort/bin/current/opencode-modded-rust
  --version` prints `opencode-modded-rust 0.1.9`.
- The same binary still shows the non-stopping behavior for both a `question`
  and a permission ask, so the `v0.1.7` `awaiting_input` fix and its QA pass did
  not cover the path the owner actually hit.

This report reopens the card. "Keeps going" now has two possible meanings and
the next attempt must distinguish them before changing code:

- **Display-only recurrence** - the run actually parks but the TUI still renders
  the turn as active (spinner, `thinking  esc interrupt`, `running…`). This means
  `BUG-084`'s `awaiting_input` derivation is still missing a real path.
- **Runtime recurrence** - the run issues another model step, streams more text,
  or executes another tool while the prompt is pending. That is a `BUG-056`
  suspend-contract regression and must be handled there, not only in the display
  layer.

### Candidate gaps to check first

1. **`awaiting_input` only trusts the prompt UI state.** It is derived from
   `permission_prompt.is_open || question_prompt.is_open`
   (`crates/opencode-tui/src/app/app.rs:4901`, `:4988`). If either prompt fails
   to open for the pending ask, the turn is presented as active again even
   though the server is parked.
2. **Pending interactions are discovered only by polling the active session.**
   `sync_pending_interactions` filters permissions to the exact active session
   (`app.rs:3906-3911`) while questions come from `list_questions(session_id)`
   (`app.rs:3914`). A permission ask from a child/`task` session is therefore
   not surfaced, unlike a child question (`BUG-056` option-A aggregation).
3. **No pending-interaction sync while streaming.** During
   `SessionStatus::Running` the tick intentionally skips the periodic full
   session sync (`app.rs:1199-1206`), so prompt discovery relies on
   `session.updated` events plus the 200 ms stream-sync throttle. A dropped,
   deferred, or coalesced event can leave the prompt closed and the spinner
   running.
4. **The child/subagent runner has a question callback but no permission ask
   callback.** `prompt_child_subagent` installs
   `.with_ask_question_callback(...)` (`crates/opencode-server/src/routes.rs:4071`)
   but only the main runner installs `.with_ask_callback(permission_callback)`
   (`routes.rs:5188-5189`). With no callback, `ToolContext::ask_permission`
   returns `Ok(())` (`crates/opencode-tool/src/tool.rs:619-625`), so a subagent
   permission ask is silently auto-approved and never parks or prompts.

### Diagnostics required for this attempt

- Reproduce on the installed `v0.1.9` artifact and on a `development` build from
  this checkout; record the binary path and version for each.
- Record which surface was pending (`question` vs permission), and whether the
  turn belonged to the main session or a `task` subagent.
- After the prompt appears, capture whether any new assistant text,
  `message.part.delta`, tool call, or `session.updated` step arrives. If yes, the
  runtime is continuing (treat as `BUG-056`); if no, only the display is wrong.
- Capture the session id, server log, and the sequence of `question.asked` /
  `permission.request` / `question.replied` / `permission.replied` /
  `session.updated` events.
- Check whether `question_prompt.is_open` / `permission_prompt.is_open` were
  actually set while the run was parked; if not, identify which sync path was
  missed.

### Required direction for the next attempt

- Make the "awaiting input" state authoritative from the server's pending
  interactions for the session **and its descendants**, not only from local
  prompt-open booleans. Bring permissions to the same descendant aggregation the
  question path already has.
- Ensure every runner that can ask for permission has a permission ask callback,
  or explicitly withholds the tool / denies it, so no ask is silently
  auto-approved.
- Guarantee pending interaction discovery even while the status is `Running`, or
  open the prompt directly from a dedicated push event instead of relying on
  throttled `session.updated` polling.
- Prove the runtime suspend contract at the same time; if it regressed, fix it
  under `BUG-056` and link the evidence here.

### QA gate for this attempt

- Live repro on the installed `v0.1.9` and on the fixed build, for both a main
  session and a subagent, for both question and permission.
- Extend the `QA-003` pause checks so a subagent permission ask is covered (the
  existing checks cover main-session questions and permission asks only).
- Add a regression test that fails while the prompt is pending if the TUI still
  reports the turn as active, and a runtime test that fails if a second provider
  step is issued before the ask resolves.

## Related (recurrence)

- `BUG-056` - runtime suspend contract for questions; owns the runtime half if
  the next attempt shows continued model/tool work.
- `BUG-057` - interrupt/streaming control surface; adjacent running-state work.
- `FEAT-043` - question permission integration parity.
- `QA-003` - self-QA suite that hosts the pause checks.
