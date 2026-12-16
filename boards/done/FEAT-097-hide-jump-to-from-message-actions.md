---
id: "FEAT-097"
title: "Hide the Jump to option from Message Actions (intentional parity deviation)"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/v1.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# Hide the Jump to option from Message Actions

## Summary

Remove **Jump to** from the Message Actions menu. This is an intentional
deviation from vanilla: the user does not want this option shown at all.

## Why this exists (user report)

> "jump to is pretty fucking useless like it is in opencode. the only non-parity
> thing I want to ensure is that this option doesn't show."

## Current state (grounded)

- `MessageAction` includes `JumpTo` and the menu is built in the order
  Jump to, Revert, Copy, Fork
  (`crates/opencode-tui/src/components/dialogs/message_actions.rs:11-22`,
  `crates/opencode-tui/src/app/app.rs:3310-3335`).
- `run_message_action` maps `JumpTo -> scroll_to_message`
  (`app.rs:3384-3393`).

## Scope

- Stop adding `JumpTo` to the `items` list opened by `open_message_actions`.
- Keep Revert, Copy, Fork (do not reorder them relative to each other).
- Do not break `scroll_to_message`; it stays used by the Timeline dialog
  (Enter = Jump to) and keyboard navigation.
- Update the FEAT-095 done-when text / note that "Jump to in Message Actions" is
  intentionally dropped in ORT.

## Non-goals

- Removing jump-to-message navigation elsewhere (timeline, keyboard).
- Renumbering the enum if it would add churn; a hidden-but-present variant is
  fine as long as it is never rendered.

## Done when

- Opening Message Actions shows Revert, Copy, Fork only — no Jump to.
- Selecting those still works (mouse per `BUG-107`, keyboard per existing path).
- A test asserts the items list does not contain `JumpTo`.

## Related items

- `FEAT-095` (source feature, parity failed)
- `BUG-107` (mouse-operable dialogs)

## Work log (2026-12-13)

- Removed "Jump to" from the Message Actions items: the list is built by
  `message_action_items` and now contains Revert, Copy, Fork only. The
  `MessageAction::JumpTo` variant and `run_message_action` mapping remain, so
  timeline/keyboard jump is unchanged.
- Test `message_actions_omit_jump_to_and_match_vanilla_order` asserts the order
  and that `JumpTo` is absent, plus the Copy/Fork enabled gates.
- `scripts/qa/ort-qa.sh tui-mouse` still PASSES (menu -> Fork flow).

## Closeout (2026-12-13)

- Merged in PR #273 (merge commit `a6f36cc`, feature commit `15d3516`).
- Local QA: menu shows Rewind prompt, Copy, Fork only (test asserts `JumpTo` absent); `tui-mouse` PASSES. Card done.


## Deprecation (2026-12-13)

Real file `Revert` is declined (the owner uses Fork/Copy, not revert). The
prompt-restore action that replaced it, "Rewind prompt", was also removed as not
useful. Message Actions now offers **Copy** and **Fork** only. Earlier references
to Jump to / Revert / Rewind prompt above are historical. `FEAT-098`/`FEAT-099`
are archived.
