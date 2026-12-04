---
id: "BUG-084"
title: "Pending question/permission prompt leaves the chat looking like it is still thinking/running"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-04"
updated: "2026-12-04"
---

# Pending question/permission prompt leaves the chat looking like it is still thinking/running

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
