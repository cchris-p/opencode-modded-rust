---
id: "BUG-107"
title: "Message Actions and Fork dialogs cannot be operated with a mouse; any click just closes them"
priority: "P0"
type: "bug"
area: "BUG"
spec: "wiki/v1.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# Message Actions and Fork dialogs cannot be operated with a mouse; any click just closes them

## Summary

After the Message Actions menu opens, clicking an item (Fork, Revert, Copy) does
not run it. Clicking anywhere while a dialog is open only closes the dialog.
Neither the Message Actions menu nor the Fork Session dialog implements mouse
hit-testing. A mouse-only user therefore cannot fork at all — this is the main
reason "Fork doesn't do anything."

Rework of part of `FEAT-095`.

## Why this exists (user report)

> "fork doesnt work, doesnt spin up a new session. doesnt do anything."
> "I am click every fucking where and nothing is popping up."
> "I hit that option and I see Revert pending" (i.e. only keyboard Enter ever
> runs an item).

## Root cause (grounded)

- `App::handle_dialog_mouse` handles `MouseEventKind::Down(MouseButton::Left)` by
  calling `close_top_dialog()` and returning `true`
  (`crates/opencode-tui/src/app/app.rs:1617-1620`). It never forwards the click
  to the active dialog.
- `MessageActionsDialog` has no hit-testing: it exposes `move_up`/`move_down`/
  `selected_action` and render only
  (`crates/opencode-tui/src/components/dialogs/message_actions.rs`). No rows are
  resolved from a screen coordinate.
- `ForkDialog` is the same: keyboard only, no mouse resolution
  (`crates/opencode-tui/src/components/dialogs/fork.rs`).
- Menu/fork actions only run on `KeyCode::Enter`
  (`app.rs:2261-2304`). There is no mouse path to select-and-confirm a row.

## Impact

- Mouse users cannot use Message Actions or Fork at all; clicking closes the
  dialog and appears to "do nothing."
- This is the difference between "feature shipped" and "feature usable." The
  keyboard path exists but the primary interaction (click) is broken.

## Fix direction

- Add row hit-testing + click-to-confirm to `MessageActionsDialog` and
  `ForkDialog` (store the rendered `List` area and item index per row, mirror the
  existing `tool_toggle_hits` pattern, or compute from the list rect + first row).
- In `handle_dialog_mouse`, when a dialog is open and the click lands inside it,
  forward the click to that dialog instead of closing it. Close only when the
  click is outside the dialog (or on an explicit cancel row).
- Disabled rows must not fire (same `enabled` gate as Enter).
- Add tests: opening Message Actions, clicking "Fork" opens the fork dialog;
  clicking "Copy" copies; clicking a fork entry performs the fork; clicking the
  backdrop closes without side effects.

## Done when

- Mouse: click message -> Message Actions -> click Fork -> click an entry ->
  fork happens and the view switches.
- Mouse: click Revert / Copy runs them.
- Clicking the dialog backdrop closes it; clicking inside never silently closes.

## Related items

- `BUG-106` (transcript click mapping — must land together for the full mouse flow)
- `FEAT-095` (source feature, parity failed)
- `FEAT-096` (hover/selection affordance)

## Work log (2026-12-13)

- Added row hit-testing to `MessageActionsDialog` and `ForkDialog`
  (`contains` + `row_at` + `select_row`) with geometry shared by render and
  hit-testing.
- `App::handle_dialog_mouse` forwards a left-down inside either dialog to the
  dialog: a row click selects and fires it (respecting `enabled`), a click inside
  the frame is swallowed, and only a backdrop click closes it. Enter and mouse
  share `confirm_selected_message_action` / `confirm_selected_fork`.
- Tests: row mapping + disabled gate for Message Actions, row mapping + boundary
  selection for Fork.
- Local QA: `scripts/qa/ort-qa.sh tui-mouse` PASSES end-to-end (click message ->
  Message Actions -> click Fork -> click entry -> new `(fork #1)` session active).

## Closeout (2026-12-13)

- Merged in PR #272 (merge commit `8cdd36f`, feature commit `5860b2a`).
- Local QA: `scripts/qa/ort-qa.sh tui-mouse` PASSES (message click -> Message Actions -> Fork -> entry -> new `(fork #1)` session active). Card done.
