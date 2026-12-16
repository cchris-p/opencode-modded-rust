---
id: "BUG-106"
title: "Transcript click maps to the wrong line on scrolled sessions, so Message Actions never opens on long/old chats"
priority: "P0"
type: "bug"
area: "BUG"
spec: "wiki/v1.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# Transcript click maps to the wrong line on scrolled sessions, so Message Actions never opens on long/old chats

## Summary

Clicking a past message does not open the Message Actions menu on a long or old
session (one that is scrolled down). It works on a fresh/new chat. This is a
windowed-render indexing bug: `line_to_message` is built relative to the render
window, but `SessionView::handle_click` indexes it with an absolute transcript
line number.

This is a rework of part of `FEAT-095`; that card is in `qa` with parity marked
failed.

## Why this exists (user report)

> "when I click on a past message ... no dialog fork/copy/etc pops up. I am
> clicking every fucking where and nothing is popping up. the first time I made
> it work was for a new chat ... I am now on a very old chat and click
> everyfucking where doesnt do shit."

## Root cause (grounded)

- `render_messages` renders only a bounded window:
  `window_start = scroll_offset - overscan`, `window_end = scroll_offset +
  viewport + overscan`
  (`crates/opencode-tui/src/components/session.rs:852-858`).
- It pushes one `line_to_message` entry **per rendered window line only**, in
  window order, starting at `window_start_line`; the Vec is not padded to
  absolute coordinates
  (`session.rs:863`, `append_message_lines` at `session.rs:2091-2105`,
  assignment at `session.rs:953`).
- `handle_click` computes an **absolute** line:
  `line_index = self.scroll_offset + (row - area.y)`
  (`session.rs:1011`) and then does
  `self.line_to_message.get(line_index)` (`session.rs:1047-1050`).
- When `window_start_line > 0` (any scroll beyond overscan) the two coordinate
  spaces differ by `window_start_line`. Result: the lookup usually misses
  (`None`) or, worse, returns a *different* message's id.
- Tool/thinking hit maps already use absolute indices (`base = window_start_line
  + lines.len()`, `session.rs:920-933`), which is why tool/thinking blocks still
  toggle on old chats while plain message clicks do nothing.

## Impact

- Message Actions is unreachable by mouse on any long/old session — the primary
  case the feature exists for.
- Silent wrong-message action is possible when the offset happens to land inside
  the window (Revert/Fork on the wrong message).
- FEAT-095 QA was not run at runtime after merge; this passed unit tests because
  the tests set `scroll_offset = 0` (fresh-chat case only).

## Fix direction

- Store `line_to_message` in absolute coordinates, or store `window_start_line`
  and index with `line_index - window_start_line` (bounds-check first), exactly
  like `copy_rows` (`session.rs:960-962`) and the tool/thinking hits already do.
- Add unit tests that set a non-zero `scroll_offset` and assert the clicked row
  resolves to the correct message id, including the first/last visible rows.
- Consider removing the second coordinate space entirely to prevent recurrence.

## Done when

- A plain click on any visible message row in a scrolled, long session opens
  Message Actions for that exact message.
- The first and last visible rows are clickable and map correctly.
- A scrolled click never opens actions for a different message.
- New regression test(s) cover `scroll_offset > 0`.

## Related items

- `FEAT-095` (source feature, parity failed)
- `BUG-107` (dialogs not mouse-operable)
- `FEAT-096` (hover/selection affordance)

## Work log (2026-12-13)

- Fixed: `SessionView` now stores `window_start_line` and `handle_click` indexes
  `line_to_message` with absolute `line_index - window_start_line` (bounds
  checked), matching `copy_rows` and the tool/thinking hit maps.
- Added regression test `scrolled_click_maps_to_the_correct_message`
  (200-message session, `scroll_offset > 0`, clicks a visible earlier message and
  the first/last visible rows).
- Local QA: `scripts/qa/ort-qa.sh tui-mouse` FAILED on the pre-fix
  `development` binary at "Message Actions did not open on a scrolled message
  click" and PASSES with the fix.

## Closeout (2026-12-13)

- Merged in PR #272 (merge commit `8cdd36f`, feature commit `5860b2a`).
- Local QA: `scripts/qa/ort-qa.sh tui-mouse` FAILED on the pre-fix binary and PASSES on the merged code; `cargo test -p opencode-tui --lib` green. Card done.
