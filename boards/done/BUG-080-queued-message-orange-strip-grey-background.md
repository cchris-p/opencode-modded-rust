---
id: "BUG-080"
title: "Queued message shows an orange strip and grey background"
priority: "P3"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "done"
created: "2026-12-04"
updated: "2026-12-24"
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
- ~~Changing `QUEUED` badge/footer text, colors, or lifecycle.~~ Superseded by the
  2026-12-07 QA feedback below (remove the `QUEUED` badge, keep the acknowledgement footer,
  recolor the strip).
- State-handling/correctness of queued markers (that is `BUG-079`).

## QA Feedback (2026-12-07)

Owner QA of the shipped queued styling requested three refinements:

1. **Alignment.** There is horizontal margin/padding between the terminal's left edge and the
   orange queued strip. Remove it so the strip aligns with the prompt input box's left border.
2. **No `QUEUED` badge.** Remove the `QUEUED` text and use the acknowledgement debug indicator
   (`✓ acknowledged · will be considered`) as the queued-row indicator.
3. **Color.** Change the reddish-orange strip (`Rgb(236, 91, 43)`) to the standard orange used
   by the build indicator (`Rgb(245, 167, 66)` / the theme's build-agent accent) for
   consistency.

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

## Implementation (2026-12-07)

Applied the QA refinements from above.

- **Strip alignment.** The transcript's left frame is no longer drawn as a
  `Paragraph` block border (which pushed message content one column right of the input box).
  It is now painted as a per-line frame in `session.rs::paint_left_frame`. A queued line uses
  the orange strip as its frame cell and drops the leading `┃` from its own gutter, so the
  strip starts at the same column as the prompt input box border. A full-height `Block` left
  border underlay preserves the frame on empty rows below the windowed content.
- **Badge removed.** `session_message.rs::render_user_message_with_code` no longer emits the
  ` QUEUED ` badge; a queued row's pending indicator is the acknowledgement footer
  (`✓ acknowledged · will be considered`). The consumed state still shows
  `✓ acknowledged · now being considered`.
- **Standard orange.** `message_palette.rs::queued_border_color` now returns the build-agent
  accent (`theme.agent_colors[hash("build") % len]`, i.e. `theme.warning` /
  `Rgb(245, 167, 66)` for the default `opencode` theme) instead of the hardcoded
  `Rgb(236, 91, 43)`, matching the prompt input box's build indicator.
- **Tests.** Updated the queued badge/footer unit tests; added a regression test
  (`queued_strip_aligns_with_the_prompt_input_border_and_uses_build_orange`) asserting the
  queued strip column equals the prompt input border column and carries the build orange.
  Updated the transcript ordering tests to assert the acknowledgement footer instead of the
  removed badge.
- **Docs.** `invariants/message-queuing.md` invariant 7 and decision 7 now record the orange
  strip + acknowledgement footer (no `QUEUED` badge).
- Verification: `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib` (276 passed),
  `cargo fmt -p opencode-tui -- --check` clean, `cargo clippy -p opencode-tui --all-targets`
  (pre-existing warnings only).

## Merge (2026-12-07)

- Implemented directly on `development` (owner requested direct implement/merge) in the
  `fix(tui): align queued strip with input box and use build orange` commit.
- Card stays in `qa`; visual QA of the aligned build-orange strip, absent `QUEUED` badge, and
  acknowledgement footer is the remaining gate.

## QA pass (2026-12-24) — PASSED

- Owner live QA confirmed the queued-message orange strip, grey background, and
  acknowledgement footer work correctly.
- Automated: `cargo test -p opencode-tui --lib queued` passed (12/12),
  including `queued_strip_aligns_with_the_prompt_input_border_and_uses_build_orange`,
  `queued_message_uses_orange_strip_and_grey_background`, and
  `queued_surface_uses_grey_background_and_orange_border`.
- Accepted as done.
