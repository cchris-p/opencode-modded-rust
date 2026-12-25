---
id: "FEAT-095"
title: "Message Actions menu parity: select a previous message, Fork/Revert/Copy/Jump to, and fork replaces the active session"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "wiki/v1.md"
status: "done"
predecessors: ""
created: "2026-12-12"
updated: "2026-12-24"
---

# Message Actions menu parity (select a message -> Fork/Revert/Copy/Jump to)

## Summary

Bring the Rust TUI to 100% parity with vanilla OpenCode for selecting a previous
message in the chat and acting on it. Selecting an earlier message (mouse click,
and the equivalent keyboard path) must open a **Message Actions** menu with
**Jump to**, **Revert**, **Copy**, and **Fork**. Choosing **Fork** must open the
fork-session dialog, fork the conversation at the selected message, and then
**replace the active session with the forked conversation** (switch the session
route to the fork, carrying the selected message's prompt back into the prompt
input), exactly like vanilla.

## Why this exists

The message itself is the natural unit of control in a chat. Vanilla lets the
user click any earlier message and immediately jump, revert, copy, or fork from
that point. The Rust TUI currently has no per-message interaction surface: a
click only toggles tool/thinking blocks, and forking is reachable only through a
separate `/fork` command that lists every message and behaves differently from
vanilla. That is a visible daily-driver parity gap on the primary interaction
surface.

## Current state (grounded)

- Clicking a transcript row only toggles tool/thinking blocks; it never maps the
  clicked row to a message action. `SessionView::handle_click`
  (`crates/opencode-tui/src/components/session.rs:991`) checks `tool_toggle_hits`
  and `thinking_toggle_hits` and returns `false` otherwise.
- The line -> message mapping needed to identify a clicked message already
  exists as `line_to_message` (`crates/opencode-tui/src/components/session.rs`
  `append_message_lines`, ~2057) and `SessionView::scroll_to_message` /
  `message_first_line` (~1162) already implements jump-to-message.
- `/fork` is the only fork entry point. `CommandAction::ForkSession`
  (`crates/opencode-tui/src/command.rs`) calls `handle_fork_session`
  (`crates/opencode-tui/src/app/app.rs:3176`), which builds a `ForkEntry` list
  from **all** messages (user, assistant, system) and opens `ForkDialog`
  (`crates/opencode-tui/src/components/dialogs/fork.rs`).
- Confirming the fork (`crates/opencode-tui/src/app/app.rs:2221`) calls
  `fork_session(session, message_id)`, navigates to the new session, and shows an
  `AlertDialog` ("Forked session created"). It does not prefill the prompt from
  the selected message and does not follow vanilla's route-replace + prompt +
  toast flow.
- Backend fork (`crates/opencode-session/src/session.rs:1200`) copies messages
  **before** the given `message_id` (excludes it) or, with `None`, copies all
  messages. This matches vanilla's `{type:"before"}` and `{type:"through"}`, but
  the TUI only ever sends a single message id and never offers "Full session".
- Revert is only a last-user-message `Undo` command
  (`handle_undo`, `crates/opencode-tui/src/app/app.rs`), not an arbitrary
  selected-message revert with prompt restore.
- Timeline (`TimelineDialog`, `handle_open_timeline`) on Enter scrolls to the
  selected message (`crates/opencode-tui/src/app/app.rs:2198`). It does not open
  Message Actions for that message.

## Vanilla parity reference

Vanilla `packages/tui/src/routes/session/dialog-message.tsx` (Message Actions):

1. **Jump to** - "view message in session"; closes the dialog.
2. **Revert** - "undo messages and file changes"; stages a revert for the
   message and, for a user message, restores that message's prompt input.
3. **Copy** - "message text to clipboard"; user text, or assistant text parts
   joined.
4. **Fork** - "create a new session"; only allowed for a **user** message;
   replaces the dialog with `DialogFork`.

Vanilla `dialog-fork.tsx`:

- Options are **Full session** (`boundary: {type:"through"}`) first, followed by
  every **user** message in reverse order (`boundary: {type:"before", messageID}`).
- On fork success it `route.navigate({type:"session", sessionID: fork.id,
  prompt: <projected prompt of the message>})`, so the fork becomes the active
  session and the prompt input is prefilled; it then closes the dialog and shows
  a "Forked session" success toast.
- If invoked with a preselected `messageID`, it forks that message immediately.

Source issues/PRs for exact UX: anomalyco/opencode #56277 (Message Actions order
Jump to -> Revert -> Copy -> Fork), #60208 (More actions menu), #65903
(type-to-filter in the menu).

## Scope

- **Message selection opens Message Actions.** Clicking a transcript row for a
  previous message opens the menu (not just code/thinking toggles). Add an
  equivalent keyboard command path so parity does not depend on a mouse. Active
  (pending/streaming) messages must not open a stale menu.
- **Menu items and semantics match vanilla exactly, in order:** Jump to, Revert,
  Copy, Fork.
  - Jump to: scroll the transcript to that message (reuse
    `scroll_to_message`).
  - Revert: stage a revert for the selected message (not just the last user
    message) and restore that message's prompt input when it is a user message.
  - Copy: copy the whole message text (user text; assistant text parts joined)
    with the same clipboard path as other copy actions.
  - Fork: enabled only for user messages; opens the fork dialog.
- **Fork dialog parity.** List **Full session** first, then user messages newest
  first; selecting either forks with the correct boundary (`through` vs
  `before`) and then **replaces the active session view with the forked
  session**, prefills the prompt with the selected message's projected prompt,
  closes the dialog, and shows a success toast. Keep a pending/"Forking..."
  state so the menu cannot double-submit.
- **Disabled states.** Fork disabled/hidden for non-user messages and while the
  message is pending; Copy disabled when the message has no text.
- **Timeline integration.** From the timeline dialog, allow opening Message
  Actions for the selected message (keep Enter = Jump to; add the action entry
  point vanilla uses).
- **Reuse, do not fork the flow.** The existing `/fork` slash command should be
  backed by the same parity fork-dialog implementation rather than its own
  all-message picker. Remove/replace the old all-roles `ForkDialog` list.
- **API boundary.** Extend the client/route surface so the fork boundary is
  explicit (`through` vs `before message_id`) instead of relying on
  `Option<message_id>` semantics that the TUI never exposes; keep the existing
  `/session/{id}/fork` behaviour compatible.

## Non-goals

- Rebuilding the whole transcript rendering or selection/copy drag behaviour
  (tracked separately in `BUG-097`).
- The compact-context fork modes (`FEAT-003`, `FEAT-004`) or `send-to-fork` /
  `send-to-fork-compact` commands.
- Merging fork results back into the source session, or a multi-session task
  graph.
- A web/desktop message-actions UI; this card is the TUI.
- Adding a `message_click_actions` config toggle (vanilla PR #25572 was closed);
  only add it if a real need appears.

## Done when

- Clicking a previous message row opens the Message Actions menu; a keyboard
  path opens it for the focused/last selected message too.
- The menu shows Jump to, Revert, Copy, Fork in that order with vanilla's
  descriptions and disabled states.
- "Jump to" scrolls to the message; "Revert" stages a revert for that message
  and restores its prompt when it is a user message; "Copy" copies the full
  message text.
- "Fork" opens the fork dialog listing Full session + user messages only,
  newest first.
- Confirming a fork creates the fork with the correct boundary, switches the
  active session to the forked conversation, prefills the prompt from the
  selected message, closes the dialog, and shows a success toast.
- The source session is unchanged apart from fork traceability, and remains
  usable.
- `/fork` reuses the parity flow (no separate all-message picker remains).
- Existing `/session/{id}/fork` callers keep working.

## Recommended verification

- Seed a session with several user and assistant turns, including at least one
  tool block and one file change, so revert has something to undo.
- Click an earlier **user** message: confirm the Message Actions menu opens with
  Jump to/Revert/Copy/Fork, Fork enabled, Copy enabled.
- Click an **assistant** message: confirm Fork is disabled/unavailable and Copy
  copies the joined text.
- From the menu choose Fork -> dialog lists "Full session" plus only user
  messages newest-first -> pick a message: confirm a new session is created, the
  TUI switches to it, the prompt input contains the selected message's prompt,
  and a success toast appears. Confirm the source session is intact.
- Choose "Full session": confirm the whole transcript is carried and the TUI
  switches to the fork.
- Choose Revert on a middle user message: confirm later messages/file changes
  are staged away and the prompt input is restored from that message; the source
  session history is recoverable.
- Open Timeline -> select a message -> open Message Actions and confirm the same
  menu works.
- Run `cargo fmt --all`, `cargo clippy`, and the `opencode-tui` test suite; add
  focused tests for row -> message -> action routing, fork boundary selection,
  and prompt prefill after fork.

## Product decisions

- Match vanilla order Jump to, Revert, Copy, Fork; do not reorder the default
  (vanilla #32967/#56277 show the default is contentious upstream).
- "Replace the session" means the forked conversation becomes the active
  session via the session route, with the source session retained (not deleted),
  matching vanilla `route.navigate`.
- Fork is user-message-only, matching vanilla; the fork dialog lists user
  messages plus "Full session".
- Keep the current backend "before/through" fork semantics but make them
  explicit in the request so both launchers are unambiguous.

## Related items

- `FEAT-003` Add compact fork context for session branching
- `FEAT-004` Add in-session send-to-fork commands
- `FEAT-001` Improve historical chat transcripts workflow
- `BUG-097` Selection edge auto-scroll / selection-copy parity
- `FEAT-047` TUI subagent navigation parity
- `ensure-timeline-lists-every-user-prompt` (timeline entry points)

## Notes

- This is the "select a message and act on it" parity card; it is the UI/flow
  layer, while `FEAT-003`/`FEAT-004` cover the context modes and direct
  send-to-fork commands.
- The transcript already tracks `line_to_message` and can jump to a message, so
  the missing work is the action surface and the fork replace/prefill flow, not
  row-to-message resolution.
## Work log (2026-12-12)

- Transcript row -> message routing: `SessionView::handle_click` now records the
  clicked message (`pending_message_click` + `focused_message`); the app opens
  Message Actions on mouse-up only when the gesture was a click, not a drag
  selection (`Selection::is_click`).
- Added `MessageActionsDialog` with the vanilla order Jump to, Revert, Copy,
  Fork, descriptions, and disabled states (Copy without text; Fork non-user).
- Rewrote `ForkDialog` to list Full session first, then user messages newest
  first, with explicit `ForkBoundary::{FullSession, Before(id)}`.
- Fork now sends an explicit boundary (`{"type":"through"}` /
  `{"type":"before","message_id"}`); the server accepts it while keeping the
  legacy `Option<message_id>` behaviour.
- Confirming a fork switches the active session to the fork, prefills the prompt
  from the selected user message, and shows a "Forked session" toast.
- Revert acts on the selected message (restoring the prompt for user messages);
  Copy copies user text or joined assistant text parts.
- `/fork` now reuses the parity dialog. Added `/actions` (`/message`,
  `/message-actions`) as the keyboard entry point and `a` in the Timeline
  dialog to open Message Actions for the selected message.
- Tests added: row -> message click routing, focused-message jump, fork dialog
  boundary selection/preselect, and server through/before fork boundaries.
- Verification run: `cargo fmt --all`, `cargo check --workspace`,
  `cargo test -p opencode-tui --lib` (306 passed),
  `cargo test -p opencode-server --lib` (95 passed).
- Remaining: runtime/TUI QA of the exact flows in "Recommended verification"
  (clicking earlier messages, timeline `a`, fork prefill, revert recovery).
- Merged in PR #264 (`35a98fa`) into `development`. CI `fmt`, `clippy`, and
  `check` passed; the native and test jobs were still running at merge time.
  Card moved to `qa`; promote to `done` only after the manual runtime QA above.

## Runtime QA findings (2026-12-13) — FAILED, rework required

Owner runtime test on a long/old session: parity is **not** achieved. Root
causes were traced in code, not guessed:

- **[BUG-106] Clicks do nothing on scrolled/old chats.** `line_to_message` is
  built relative to the render window (`session.rs:852-863`, `:953`) but
  `handle_click` indexes it with an absolute line
  (`session.rs:1011`, `:1047-1050`). Works only when `scroll_offset == 0`
  (fresh chat), which is exactly what the owner observed.
- **[BUG-107] Mouse cannot operate the menus.** `handle_dialog_mouse` closes the
  top dialog on any left-down (`app.rs:1617-1620`); neither
  `MessageActionsDialog` nor `ForkDialog` has hit-testing. Fork via mouse never
  executes — "fork does nothing."
- **[BUG-108] Revert does not revert.** `/session/{id}/revert` stores a marker
  only (`session.rs:734-737`); the TUI sends no snapshot/diff
  (`api.rs:1196-1217`), so the card always says "no diff preview available" and
  the transcript is never rolled back. Label/toast overstate behavior.
- **[FEAT-096] No hover/selected affordance.** User and assistant both use
  `background_panel` (`message_palette.rs:24-45`); no hover tracking
  (`app.rs:1070-1075`); no selected background or orange vertical line.
- **[FEAT-097] Jump to must be hidden** (intentional deviation) — still shown
  in `open_message_actions` (`app.rs:3310-3335`).
- **[QA-005]** This merged with "runtime/TUI QA" listed as remaining and only
  lint/compile in CI; add a local TUI mouse check so this cannot recur.

Fork itself is correct server-side (`session.rs:1200-1226`; `(fork #N)` title at
`session.rs:489-500`) and the keyboard Enter path is wired
(`app.rs:2261-2304`); the failure is the mouse/click path plus missing runtime
coverage. This card stays in `qa` and is not done until the linked items land and
are verified.

## Rework completion (2026-12-13)

All H-030 gates landed and are verified locally:

- **Gate 1** (PR #272, `8cdd36f`): BUG-106 scrolled-click mapping, BUG-107
  mouse-operable dialogs, QA-005 `tui-mouse` local check. The check FAILED on the
  pre-fix binary and PASSES on the merged code.
- **Gate 2** (PR #273, `a6f36cc`): FEAT-096 grey/hover/selected message
  affordance with the orange selected bar, FEAT-097 hides "Jump to".
- **Gate 3** (PR #274, `b572537`): BUG-108 renames Revert to "Rewind prompt"
  (accurate prompt restore, no misleading marker card); real revert filed as
  FEAT-098.

Definition of done verified locally with no production deploy:

- `scripts/qa/ort-qa.sh tui-mouse` passes on `development`.
- Mouse: click message -> Message Actions -> Fork -> entry -> new active
  `(fork #1)` session, source retained.
- User messages grey, hover lighter, selected shows the orange bar and matches
  the acted-on message.
- Menu shows Rewind prompt, Copy, Fork only.
- Revert no longer claims to undo file changes.

FEAT-095 is done.


## Deprecation (2026-12-13)

Real file `Revert` is declined (the owner uses Fork/Copy, not revert). The
prompt-restore action that replaced it, "Rewind prompt", was also removed as not
useful. Message Actions now offers **Copy** and **Fork** only. Earlier references
to Jump to / Revert / Rewind prompt above are historical. `FEAT-098`/`FEAT-099`
are archived.

## Refinement and QA pass (2026-12-24)

- Per owner direction, Message Actions now offers **Fork only for user prompts**
  in the conversation. Assistant responses, thinking blocks, and tool calls no
  longer show a Fork row (`message_action_items` omits the item for non-user
  messages instead of rendering it disabled).
- **Copy remains unchanged on every selectable message** (user prompts and
  assistant/thinking/tool sections), enabled when the message has text.
- Updated TUI unit coverage to assert user prompts show Copy + Fork, while
  assistant messages show Copy only.
- Extended `scripts/qa/ort-qa-tui-mouse.sh` (`scripts/qa/ort-qa.sh tui-mouse`)
  to click a visible assistant response and assert Message Actions offers Copy
  only (no Fork), then click a user prompt and run the full Fork flow.
- QA evidence on `development` (HEAD `1daa22d` + local change, binary
  `target/debug/opencode-modded-rust`):
  - `cargo fmt --all --check` passed.
  - `cargo test -p opencode-tui --lib` passed (355/355).
  - `scripts/qa/ort-qa.sh tui-mouse` PASSED: assistant response shows Copy
    only; user prompt -> Message Actions -> Fork -> entry -> new `(fork #1)`
    session active; source retained and prompt prefilled.
- Copy selection/drag behavior is unchanged; existing copy tests pass.
