---
id: "FEAT-084"
title: "Add a command to scroll the chat to the bottom"
priority: "P3"
type: "feature"
area: "FEAT"
spec: "invariants/future-proofing.md"
status: "qa"
created: "2026-12-01"
---

# Add a command to scroll the chat to the bottom

## Summary

Adds a first-class command that jumps the session transcript to the newest content and
resumes follow, so a user who has scrolled up into older messages can return to the
bottom of the chat in one step instead of paging down repeatedly.

- New slash command `/bottom` (aliases `/scroll-bottom`, `/jump-bottom`).
- New command-palette entry "Scroll to bottom" under the `View` category.
- New `SessionView::scroll_to_bottom()` that clamps to the max scroll offset and clears
  any suspended follow state so freshly streamed output stays pinned.

## Intake

- Source: owner request (2026-12-01).
- Severity: `P3` (UX convenience; no data or execution impact).
- Product: `opencode-modded-rust` (TUI session transcript).

## Reproduction

1. Open a long session and scroll up so the newest message is off-screen.
2. Before: there was no single command to return to the bottom; the user had to page
   down or drag the scrollbar.
3. After: running `/bottom` (or selecting "Scroll to bottom" in the command palette)
   jumps to the latest content and keeps following new output.

## Fix

- `crates/opencode-tui/src/components/session.rs`: add `scroll_to_bottom()` which sets
  `scroll_offset` to `max_scroll_offset()` and clears `follow_suspended`.
- `crates/opencode-tui/src/command.rs`: add `CommandAction::ScrollToBottom` and register
  the `/bottom` slash command (Navigation category).
- `crates/opencode-tui/src/components/dialogs/command_palette.rs`: add the
  "Scroll to bottom" palette entry.
- `crates/opencode-tui/src/app/app.rs`: dispatch `CommandAction::ScrollToBottom` to
  `SessionView::scroll_to_bottom()`.

The existing `Home`/`End` keys are intentionally not reused, because `End` is already
consumed by the prompt editor for cursor movement.

## Verification

- `cargo check -p opencode-tui`: **pass**.
- `cargo test -p opencode-tui scroll_to_bottom`: **1 passed, 0 failed**.
- New test: `session::tests::scroll_to_bottom_jumps_to_max_offset_and_resumes_follow`.

## QA (owner, pending)

- TUI check: scroll up in a long session, run `/bottom` and confirm it jumps to the
  newest message and keeps following streamed output. Card remains in `qa` until the
  owner confirms.
