---
id: "FEAT-107"
title: "Cancel queued prompts without interrupting the active run"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "done"
created: "2026-12-26"
updated: "2026-12-26"
---

# Cancel queued prompts without interrupting the active run

## Summary

Allow the user to remove one or more prompts that are waiting in the per-session queue immediately, while the currently running agent thought/tool work continues uninterrupted. The server already exposes per-message queued-prompt cancellation (`POST /session/{id}/prompt/cancel`) that removes the queued entry and its materialized user message without aborting the active run; the TUI needs API/client wiring and a user-facing control for queued messages (currently not actionable in message actions).

## Problem / Evidence

- Server queue state is per-session (`SESSION_QUEUES`) with pending prompt entries materialized as user messages carrying `queued_pending` metadata (`crates/opencode-server/src/routes.rs`: `is_queued_pending`, queue state, `session_prompt`/accept path).
- `cancel_queued_prompt` (`POST /session/{id}/prompt/cancel`, `crates/opencode-server/src/routes.rs`) removes only the targeted waiting prompt, deletes its materialized user message, broadcasts `session.updated` (`source: prompt.cancelled`), and recalculates run status without aborting the active run. This is the intended no-interruption primitive.
- `abort`/Esc is different: it cancels the active run/tool work and clears queued prompts (`abort_active_session_prompt` / TUI Esc path). The requested feature must not use abort semantics.
- TUI renders queued user messages with the queued/acknowledged footer (`crates/opencode-tui/src/components/session_message.rs`) and tracks `queued`/`acknowledged` in `SessionContext` (`crates/opencode-tui/src/context/session_context.rs`).
- TUI currently blocks actions for queued/active messages: `open_message_actions` returns early when `message.queued || session_message_is_active(...)` (`crates/opencode-tui/src/app/app.rs`). There is no `ApiClient` method for `prompt/cancel` and no command/key affordance to cancel queued prompts.

## Requested Behavior

- When a session has one or more queued user prompts waiting behind an active run, the user can cancel a queued prompt immediately.
- Cancelling a queued prompt removes only that queued prompt (or a clearly defined selected set) from the waiting queue; it does **not** stop, abort, or perturb the active run/tool execution.
- The cancelled queued message disappears from the transcript/state consistently after server confirmation (or is otherwise clearly marked cancelled if implementation chooses an explicit cancelled marker; prefer the existing server behavior: remove materialized queued message).
- Normal abort/interrupt behavior remains unchanged: Esc/abort still stops active work and clears queued prompts as today.

## Scope

- Add TUI API client support for `POST /session/{session_id}/prompt/cancel` with `message_id` body.
- Add a user-facing TUI affordance for queued prompt cancellation. Preferred minimal path: allow message actions for queued user messages and expose a `Cancel queued prompt` action (label only shown/active for queued prompts). Keep existing protections for active/streaming assistant/user messages that are not queued-waiting.
- On confirm/action, call the cancel endpoint asynchronously; handle success/failure with existing toast/error patterns. On success, rely on server `session.updated` + session refresh/message reconciliation rather than inventing local-only queue state.
- Ensure cancelling a queued prompt does not call abort and does not change the active run spinner/status except through normal server status updates.
- If multiple queued prompts exist, cancelling one must leave others intact and preserve FIFO order.
- Update any TUI docs/help text only if a new explicit command/key is introduced; if implemented via message actions, no global keymap change is required.

## Non-Goals

- No change to server queue semantics except bug fixes strictly required by this feature.
- No "cancel all queued prompts" command unless trivially added on top of per-message cancel (not required).
- No ability to cancel the currently active/running prompt via this feature (that remains abort/interrupt).
- No editing/reordering queued prompts.
- No web/desktop/UI work outside the TUI.

## Acceptance Criteria

- [ ] A queued user prompt shows an actionable way to cancel it in the TUI (message action or equivalent documented affordance).
- [ ] Invoking cancel removes the selected queued prompt from the session queue and transcript after refresh/event reconciliation; other queued prompts remain.
- [ ] Cancelling a queued prompt does not interrupt the active running turn/tool call and does not emit abort semantics.
- [ ] Attempting to cancel a non-queued/already-consumed message is harmless (server returns `cancelled:false` or UI hides action) and surfaces no crash.
- [ ] Existing Esc abort behavior still cancels active work and clears queued prompts.
- [ ] Rust tests cover the TUI action visibility/state transition and/or API client wiring as feasible; server behavior is already covered by existing queue tests (add/adjust only if needed).

## Verification

- `cargo test -p opencode-tui` (focused tests for message actions / session context / app handling).
- Existing server queue tests remain green: `cargo test -p opencode-server session_queue -- --nocapture` (or full server tests if touched).
- Manual TUI check: start a long-running prompt, queue two prompts, cancel the first queued prompt; confirm active run continues, cancelled prompt is removed, remaining queued prompt still runs later; confirm Esc still aborts active run.

## Open Questions

- Preferred affordance: message-action entry on queued user messages (recommended, minimal surface) vs. a dedicated key/command to cancel the latest queued prompt?
- When cancelling from message actions, should the UI show a confirmation toast only on failure, or also a small success toast like `Cancelled queued prompt`?

## Notes

Refined by agent: confirmed server-side cancel endpoint already exists and is safe (removes queued prompt only, no abort). Resolved open questions with recommended defaults (message-actions affordance; success toast only on confirmed cancel). Left implementation scoped to TUI wiring/UI.

## Refinement Decisions (ready to implement)

- **Affordance (default):** expose `Cancel queued prompt` in the existing message-actions dialog for queued user messages only. This is minimal-surface and matches existing TUI patterns; no new global keybinding/command required.
- **Message action visibility:** `open_message_actions` currently returns early for `message.queued`; change it to allow queued *user* messages while still blocking active/streaming messages and non-actionable cases. `message_action_items` should return only the cancel action (and optionally no copy/jump noise) for queued user messages, since copy/fork/revert semantics are not the requested behavior.
- **Result feedback:** show a small success toast (`Cancelled queued prompt`) only when server confirms `cancelled:true`; show error/no-op toast when `cancelled:false` or request fails. Do not show success on failure.
- **State update:** after success trigger normal session refresh/reconciliation (`session.updated` is already broadcast by server). No local queue mutation beyond existing refresh flow.
- **Safety:** do not call abort; do not touch active prompt state; keep Esc abort semantics unchanged.

## Implementation Touchpoints

- `crates/opencode-tui/src/api.rs`: add `cancel_queued_prompt(session_id, message_id)` client method (`POST /session/{id}/prompt/cancel`).
- `crates/opencode-tui/src/components/dialogs/message_actions.rs`: add `CancelQueuedPrompt` action + label.
- `crates/opencode-tui/src/app/app.rs`: allow opening actions for queued user messages; build queued-specific action list; dispatch cancel action via background task/API call; toast on result; refresh session as needed.
- Optional test touchpoints: `crates/opencode-tui/src/components/dialogs/message_actions.rs` tests, `crates/opencode-tui/src/app/app.rs`/session tests as practical.

## Ready-To-Implement Gate

Card is ready when the two decisions above are accepted (message-action affordance + success toast on confirmed cancel only). No product ambiguity remains for the minimal implementation.

Owner clarified: prefer click popup (message action) as primary; also add a backup slash command (no keybind). Implementation will support both.


## Implementation

- Added TUI API client method `cancel_queued_prompt(session_id, message_id)` (`POST /session/{id}/prompt/cancel`) in `crates/opencode-tui/src/api.rs`.
- Added `CancelQueuedPrompt` message action + popup label in `crates/opencode-tui/src/components/dialogs/message_actions.rs`.
- Queued user messages now open message actions (click popup) with only `Cancel queued prompt`; action calls cancel endpoint, shows success toast only on `cancelled:true`, syncs session on success, and does not call abort (`crates/opencode-tui/src/app/app.rs`).
- Added backup slash command `/cancel-queued` (aliases `/cancel-queue`, `/dequeue`, no keybind) to cancel the latest waiting queued prompt (`crates/opencode-tui/src/command.rs`, `crates/opencode-tui/src/app/app.rs`).
- Active-run interrupt behavior unchanged (Esc/abort path untouched).

## Verification

- `cargo test -p opencode-tui message_actions_offer_copy_everywhere_and_fork_only_for_user_prompts -- --nocapture` (pass)
- `cargo test -p opencode-tui queued_user_message_offers_cancel_without_interrupting_actions -- --nocapture` (pass)
- `cargo test -p opencode-tui message_actions -- --nocapture` (4 passed)
- Manual TUI interaction not run in this non-interactive session.

## Closeout

Implemented and moved to done after passing targeted tests. Manual QA still recommended in a live TUI: queue 2 prompts during a long run, click queued prompt -> Cancel queued prompt, confirm active run continues and only that prompt is removed; also try `/cancel-queued`.

Released in `v0.1.30` (main merge `f2d45dc`) and deployed to the fleet on
2026-12-26; all active machines verified.
