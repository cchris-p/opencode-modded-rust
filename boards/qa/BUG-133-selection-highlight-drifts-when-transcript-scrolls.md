---
id: "BUG-133"
title: "Mouse selection highlight drifts when the transcript scrolls instead of staying pinned to the selected text"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "qa"
created: "2026-12-24"
updated: "2026-12-24"
---

# Mouse selection highlight drifts when the transcript scrolls instead of staying pinned to the selected text

## Summary

When the user selects text with the mouse in a session transcript with the
intent to copy it, then scrolls through the TUI, the selection highlight moves
with the scroll instead of remaining on the originally selected text. The
selection should remain exactly anchored to the selected content.

## Reported Behavior

- Drag-select text in the transcript (for example a multi-line answer).
- Scroll the transcript (mouse wheel or keyboard) after selecting.
- The inverted highlight stays on the same screen rows while different content
  scrolls under it, so the visible selection no longer matches what was selected.

## Root Cause

`ContentSelection` already stores the anchor/cursor in absolute transcript
content-line coordinates, and copy (`transcript_selection_text`) uses those
coordinates. However, the render highlight overlay only used content
coordinates once auto-scroll had set the `scrolled` flag:

- `crates/opencode-tui/src/app/app.rs`: `let content_select = transcript_selection.filter(|ts| ts.scrolled());`
- `crates/opencode-tui/src/ui/selection.rs`: `ContentSelection::scrolled` / `mark_scrolled`.

A normal mouse selection never sets `scrolled`, so its highlight is painted from
fixed screen coordinates (`Selection::is_selected(y, x)`). Scrolling changes the
content under those fixed rows, making the selection appear to move.

## Fix Direction

Always render a transcript selection's highlight from content-line coordinates
(current scroll offset + screen row -> content line), matching the copy path.
Screen-coordinate selection remains for non-transcript surfaces.

## Verification

- Add a regression test asserting that the same selected content cell is
  highlighted at different screen rows for different scroll offsets and that the
  old screen row is no longer highlighted after scrolling.
- `cargo fmt -p opencode-tui -- --check`
- `cargo check -p opencode-tui`
- `cargo test -p opencode-tui`

## Dev Notes

Implemented on `development` (uncommitted as of 2026-12-24).

- Transcript selection highlights now always render from content-line
  coordinates (`transcript_scroll_offset + (screen_row - messages_area.y)`),
  matching the copy path. Screen-coordinate selection is still used for
  non-transcript surfaces.
- Extracted `screen_cell_is_selected` in `crates/opencode-tui/src/app/app.rs`
  so the mapping is directly unit-testable.
- Removed the obsolete `ContentSelection::scrolled` / `mark_scrolled` state and
  the auto-scroll call that only existed to switch the highlight coordinate
  system.

## Verification

- Added `transcript_selection_highlight_stays_pinned_to_content_when_scrolled`:
  the same selected content cell is highlighted at the row matching the
  current scroll offset, and the old screen row is no longer highlighted after
  scrolling.
- `cargo fmt -p opencode-tui -- --check`: clean.
- `cargo check -p opencode-tui`: clean.
- `cargo test -p opencode-tui -- --test-threads=1`: 356 passed, 0 failed.
  (Parallel runs intermittently trip the pre-existing shared-counter
  `per_frame_layout_is_bounded_by_the_window_not_history_size` test; it passes
  standalone and serially.)
- `cargo clippy -p opencode-tui --all-targets`: no new warnings or errors.

## QA Status

- Card is in `qa`.
- Remaining gate: manual check on `lapis` — select transcript text with the
  mouse, scroll the transcript (wheel and keyboard) and confirm the highlight
  remains on the originally selected text, then copy and confirm the copied
  text matches the retained selection.
