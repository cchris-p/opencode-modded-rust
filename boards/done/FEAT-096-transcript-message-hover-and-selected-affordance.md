---
id: "FEAT-096"
title: "Transcript message hover and selected-message affordance (grey user background, lighter on hover, orange selection bar)"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "wiki/v1.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# Transcript message hover and selected-message affordance

## Summary

Make the transcript tell the user a message is interactive. Today every
conversation surface uses the same panel background, there is no hover feedback,
and there is no selected-message treatment. Required:

- A user-sent message uses a grey background (not the shared panel color).
- On hover the message background lightens to a lighter grey.
- A selected/targeted message renders a distinct background **plus an orange
  vertical line** on its left edge.
- Clicking a message opens Message Actions (enforced together with `BUG-106`
  and `BUG-107`).

This is the top user-facing UX gap from the `FEAT-095` rework.

## Why this exists (user report)

> "when I click on a past message (which should fucking show a different
> background color and orange fucking vertical line as I requested in the past
> ... need a board item if it doesnt exist). ... if not highlight background
> color of message user sends is grey, on hover, it shows more lighter grey.
> this is most important out of everything."

## Current state (grounded)

- All conversation surfaces share `background_panel`:
  `user_message_bg`, `assistant_message_bg`, `thinking_message_bg` all return
  `theme.background_panel`
  (`crates/opencode-tui/src/components/message_palette.rs:24-45`).
- User rows paint with `ctx.user_bg` and a per-agent border color, one style for
  the whole block — no hover/selected state
  (`crates/opencode-tui/src/components/session.rs:1496-1517`,
  `paint_block_lines` used at `session.rs:1510-1516`).
- There is no hover tracking: `MouseEventKind::Moved` only calls
  `handle_dialog_mouse` and sets `event_caused_change = false`
  (`crates/opencode-tui/src/app/app.rs:1070-1075`). `SessionView` has no
  `hovered_message`.
- `focused_message` exists only as click/jump bookkeeping; it does not drive any
  style (`session.rs:1044-1068`).
- The only grey + orange treatment today is the *queued* message strip
  (`message_palette::queued_message_bg` = `background_element`,
  `queued_border_color` = build orange), which is a separate state
  (`message_palette.rs:33-43`).

## Scope

- Introduce a dedicated user-message background token (grey) distinct from the
  assistant/thinking panel background.
- Track the hovered message in `SessionView` from `MouseEventKind::Moved`, gated
  to when the pointer is over a message row (resolve via the same fixed
  row->message mapping as `BUG-106`).
- Track the selected/targeted message (`focused_message`) and render:
  - selected: distinct background + a bright orange left vertical bar;
  - hovered (not selected): lighter grey background;
  - default user: grey background.
- Keep assistant/thinking surfaces unchanged unless a matching selected state is
  explicitly wanted.
- Include the hover/selected state in the render cache hash so a hover change
  repaints (see `globals_hasher` at `session.rs:728-746`).
- Ensure a click selects the message and opens Message Actions (with `BUG-106`
  and `BUG-107`); the selected bar must correspond to the message that the menu
  will act on.

## Non-goals

- Rebuilding drag selection/copy (`BUG-097`).
- Web/desktop transcript styling.
- Changing queued-message styling (already grey + orange).

## Done when

- A user message has a grey background; hovering it lightens the grey.
- A selected message shows a distinct background and a visible orange vertical
  bar aligned to its left edge.
- Hover/selected repaint correctly while scrolling and while streaming.
- The selected message is exactly the message Message Actions will operate on.
- Tests cover hover set/clear, selected style selection, and that hover/selected
  changes bust the render cache.

## Related items

- `BUG-106` (click mapping — prerequisite for correct hover/selection)
- `BUG-107` (mouse-operable dialogs)
- `BUG-080` (queued message orange strip / grey background reference)
- `FEAT-095` (source feature, parity failed)

## Work log (2026-12-13)

- `message_palette`: dedicated user-message grey (`background_element`), a
  lighter hover grey, a distinct selected grey, and the selected bar reusing the
  build-accent orange (same as queued strips).
- `SessionView` tracks `hovered_message` (set/cleared from `MouseEventKind::Moved`
  via the shared `message_at_screen` mapping) and drives selected styling from
  `focused_message`; the selected message is exactly the one Message Actions
  acts on. The selected message's left frame is painted with a `┃` orange bar.
- Hover/selected are hashed per message in `message_sig`, so only the affected
  message re-lays out when hover/selection changes.
- Tests: palette ramp (grey < hover < selected, orange bar), `message_sig`
  changes on hover/selection and not for an unrelated message, and a rendered
  TestBackend check of grey/hover/selected backgrounds plus the orange bar cell.
- `scripts/qa/ort-qa.sh tui-mouse` still PASSES.

## Closeout (2026-12-13)

- Merged in PR #273 (merge commit `a6f36cc`, feature commit `15d3516`).
- Local QA: `scripts/qa/ort-qa.sh tui-mouse` PASSES; the rendered TestBackend test asserts grey/hover/selected backgrounds and the orange bar cell exactly; `cargo test -p opencode-tui --lib` (328) green. Card done.
