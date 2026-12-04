---
id: "BUG-080"
title: "Queued message shows an orange strip and grey background"
priority: "P3"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "qa"
created: "2026-12-04"
---

# Queued message shows an orange strip and grey background

## Summary

Make a queued user message visually distinct in the transcript: render an orange strip next
to it and give the message a grey background. Nothing else.

The existing queued styling is accepted as good for now. This card is limited to the two
visual changes below.

## Styling Request

- **Orange strip** appears next to the queued message (the left gutter/border of the row).
- **Grey background** fills the queued message so it stands out from surrounding turns.

These two changes only, applied to a message rendered in the queued state.

## Why It Happens

- User messages are drawn with a two-space, agent-colored gutter and no row background
  (`crates/opencode-tui/src/components/session_message.rs`, `render_user_message_with_code`;
  `border_char`/`border_style`).
- The queued state currently only adds the `QUEUED` badge/footer; it does not change the
  gutter color or add a background (`session_message.rs`, `if queued { ... }` block).

## Non-goals

- Placement/ordering of the queued row, hoisting, or the queue region. Deprecated from this
  card.
- Changing `QUEUED` badge/footer text, colors, or lifecycle.
- State-handling/correctness of queued markers (that is `BUG-079`).

## Done When

- A queued message renders an orange strip in its left gutter.
- A queued message renders with a grey background.
- Non-queued user messages are unchanged.
- Existing queued footer/order tests still pass.

## Notes

- Refocused 2026-12-04: prior placement/hoisting/decision content removed. Owner: queued
  message styling is good for now; the only requested change is the orange strip plus grey
  background.
- On hold (`boards/hold/`) when scoped; out of scope for `BUG-079`; do not fold into the state
  fix. Implemented 2026-12-04 and moved to `qa`.

## Dev Notes

- Queued user messages now use `┃ ` as their gutter (a recognized gutter glyph), painted with
  the orange strip color `Color::Rgb(236, 91, 43)`; non-queued messages keep the two-space
  padding gutter.
- Queued messages paint on `theme.background_element` (grey) instead of
  `theme.background_panel`, so they stand out from surrounding turns. The `QUEUED` badge keeps
  its own background.
- Changes:
  - `crates/opencode-tui/src/components/session_message.rs`: queued gutter glyph + orange
    foreground, grey background applied to every queued line/span; new unit test.
  - `crates/opencode-tui/src/components/message_palette.rs`:
    `queued_message_bg` / `queued_border_color` helpers; new unit test.
  - `crates/opencode-tui/src/components/session.rs`: user branch selects the queued palette
    when `is_queue_message(...)`.
- Verification: `cargo test -p opencode-tui --lib` (269 passed), `cargo fmt --check`, and
  `cargo clippy -p opencode-tui --all-targets` (pre-existing warnings only).

## Closeout (2026-12-04)

- PR #225 (`fix/BUG-080-queued-message-styling`) merged into `development`.
- Remote and local task branch cleaned up; checkout returned to synced `development`.
- Awaiting QA on `development`; no QA report recorded yet. Merge alone does not promote this
  card.
