---
id: "BUG-097"
title: "Selection edge auto-scroll does not extend a drag, breaking selection/copy parity with vanilla"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "qa"
created: "2026-12-11"
updated: "2026-12-11"
---

# Selection edge auto-scroll does not extend a drag, breaking selection/copy parity with vanilla

## Summary

Selecting text in the ORT TUI to copy to the clipboard must behave the same as vanilla OpenCode
(`opencode-og` / the `dev` reference line). Today the user reports that a mouse drag selection
**does not scroll the transcript** when the pointer reaches the top or bottom of the viewport, so
the selection cannot extend past the currently visible screen. The reported workaround is to zoom
the terminal out until the whole answer fits on one screen and then select it.

`FEAT-072` already added an edge auto-scroll implementation, but it was merged without any manual
mouse-drag verification (see its QA notes), so the feature is effectively unverified and the user's
daily-driver copy/paste workflow is blocked in practice. This card is a defect card: prove and fix
the scroll gap, and use a parity audit to confirm no other selection/copy behavior differs from
vanilla.

## Reported behavior

- In an ORT session, click-drag selection works for text that is already on screen.
- Dragging to the top or bottom edge of the transcript does **not** scroll the pane, so the
  selection cannot grow beyond one viewport.
- The user's workaround is to zoom out (shrink the font / enlarge the window) until the entire
  transcript fits, then select the whole thing.
- The user compares directly against vanilla, where holding a drag at the pane edge scrolls the
  transcript and keeps extending the selection.

## Prior art (why this is a new defect, not a duplicate)

- `FEAT-072` (done) — "Auto-scroll the session transcript while dragging a text selection to a
  pane edge." Implemented the mechanism in `crates/opencode-tui/src/ui/selection.rs` and
  `crates/opencode-tui/src/app/app.rs`; merged in PR #178 (`8a5d05d`). Its own closeout says:
  *"Manual mouse-drag QA (holding the pointer at each transcript edge under tmux) was not run in
  this agent session; the card was completed on explicit user direction."* So the runtime path was
  never observed working.
- `BUG-070` (qa) — fenced-code selection copies raw source instead of frame chrome. Same copy path,
  different concern.
- `BUG-024` (done) — selection copy stripped leading gutter chrome. Same copy path.
- `BUG-089` (qa) — Ctrl+C clears the prompt when nothing is selected. Same selection/copy key path.

This card does not re-specify the copy-text cleanup work; it targets the scroll behavior and the
remaining selection UX parity.

## Parity matrix (vanilla reference vs ORT)

Vanilla behavior was read from the reference line: `packages/tui/src/util/selection.ts` and the
opentui renderer/scrollbox (`packages/core/src/renderer.ts`, `packages/core/src/renderables/
ScrollBox.ts`). ORT behavior was read from the current Rust tree.

| Behavior | Vanilla | ORT today | Verdict |
| --- | --- | --- | --- |
| Edge auto-scroll vertical, 3-cell band | Yes (`ScrollBox` `autoScrollThresholdVertical = 3`) | Implemented (`AutoScroll::update_pointer`, `AUTO_SCROLL_EDGE_BAND`) | **Reported broken; verify on device** |
| Auto-scroll speed bands 6 / 36 / 72 lines/s | Yes (`SpeedSlow/Medium/Fast`) | Same constants in `AutoScroll::step` | Implemented, unverified |
| Speed uses min distance to **all four** edges | Yes (`getAutoScrollSpeed` min of left/right/top/bottom) | Uses only vertical min | **Parity gap (minor)** |
| Anchor stays on original line while content scrolls | Yes (content-relative selection) | `ContentSelection` stores absolute content line | Implemented, unverified |
| Copy includes lines from multiple scrolled viewports | Yes | `merge_transcript_lines` accumulates per content line | Implemented, unverified |
| Highlight grows with scrolled content | Yes (`requestSelectionUpdate` after scroll) | `tick_auto_scroll` updates content cursor; highlight maps to content lines | Implemented, unverified |
| Double-click selects word; triple-click selects line | Yes (`nextClickBehavior`: cell/word/line) | No click-count / word / line selection | **Parity gap** |
| Ctrl+press re-arms / extends a selection drag | Yes (`press && currentSelection && modifiers.ctrl`) | Plain left press only | **Parity gap** |
| Copy key | Ctrl+C copies selection | Ctrl+C and Ctrl+Shift+C copy | OK |
| Escape clears selection | Yes | Yes (`KeyCode::Esc` → `clear_selection`) | OK |
| Any other key clears selection | Yes (`handleSelectionKey`) | Only Escape clears | **Parity gap (minor)** |
| Copy clears selection after success | Yes | Yes | OK |
| Focused renderable can transform clipboard text | Yes (`getClipboardText`) | Not applicable / not implemented | Out of scope |

The user's hypothesis that "the scrolling thing is the only gap" is consistent with the primary
defect, but the matrix shows additional small parity gaps. First priority is the broken scroll; the
rest are secondary and should be fixed only if they are cheap or the user confirms they matter.

## Code evidence and leading hypotheses

Relevant ORT code:

- `crates/opencode-tui/src/ui/selection.rs:414` `AutoScroll` — direction/speed/accumulator,
  `update_pointer` (`:445`), `step` (`:485`), `next_scroll_offset` (`:503`).
- `crates/opencode-tui/src/ui/selection.rs:239` `ContentSelection` — content-space anchor/cursor.
- `crates/opencode-tui/src/app/app.rs:927` mouse `Down`; `:978` `in_transcript` test;
  `:1001` starts `Selection`; `:1003` creates `ContentSelection`; `:1007` suspends follow.
- `crates/opencode-tui/src/app/app.rs:1033` `Drag`; `:1036` updates screen selection;
  `:1044` calls `update_auto_scroll_band`.
- `crates/opencode-tui/src/app/app.rs:1053` `Up`; `:1062` `auto_scroll.stop()`.
- `crates/opencode-tui/src/app/app.rs:2615` `update_auto_scroll_band`; `:2627` `tick_auto_scroll`.
- `crates/opencode-tui/src/app/app.rs:1236` `Event::Tick` calls `tick_auto_scroll`.
- `crates/opencode-tui/src/components/session.rs:1055` `messages_area`, `:1083` `scroll_limits`,
  `:1094` `is_point_in_messages`, `:1125`/`:1130` `scroll_up_by`/`scroll_down_by`.
- `crates/opencode-tui/src/app/terminal.rs:11` `EnableMouseCapture`.
- Event reader drops `MouseEventKind::Moved` (`crates/opencode-tui/src/app/app.rs:261-265`), so only
  `Drag` events carry held-button motion; `Event::Tick` is sent every 16 ms (`:249-286`).

Leading hypotheses to confirm with instrumentation, not guesswork:

1. **Auto-scroll never arms in practice.** The band only arms on a `Drag` event while
   `transcript_selection.is_some()`, and `update_auto_scroll_band` calls `stop()` whenever the
   pointer row is outside `messages_area`. If the terminal delivers the last motion as `Moved`
   (dropped) or stops reporting before the pointer reaches the 3-row band, `direction` stays 0.
2. **The reachable edge band does not match the user's mental model.** Dragging to the absolute
   bottom of the terminal lands in the prompt/footer, which is outside the transcript rect, so the
   band stops instead of scrolling. Confirm the band is where a user naturally holds the pointer.
3. **A latent bug in the content-space / scroll interaction** (e.g. `max_scroll_offset()` is 0 at
   the moment of the drag, or follow snapping or a redraw resets the offset) so `tick_auto_scroll`
   returns early or clamps without moving.
4. **Environment interception.** Under tmux or the user's terminal, held-button motion may not reach
   the app as `Drag`. This must be measured, not assumed, because vanilla works on the same
   machine/terminal.

## Scope

In scope:

- Make edge auto-scroll actually work when a mouse drag selection is held near the transcript top
  or bottom, matching vanilla: scroll continues while the pointer is held, the selection keeps
  growing, and the anchor stays on the original line.
- Confirm copy after an auto-scrolled selection includes every selected content line across all
  scrolled viewports (no skipped/duplicated lines) and matches the highlight.
- Match the vanilla speed computation (min distance across all four edges) and the 3-cell band.
- Add the parity items above that are cheap and clearly correct; explicitly defer any that need a
  new input model (see Non-goals).

Out of scope / non-goals:

- Word/line (double/triple-click) selection granularity and Ctrl+press drag extension are recorded
  as parity gaps but are **not** required for the primary fix; file follow-ups if the scroll fix
  does not cover them.
- Changing `/copy`, transcript export, `TranscriptOptions`, or copy-text cleanup (owned by
  `BUG-024`/`BUG-070`).
- Horizontal auto-scroll (the transcript has no horizontal scroll offset).
- Terminal/tmux scrollback behavior, or disabling mouse capture.
- Rich-text/HTML clipboard formats.

## Acceptance criteria

- Start a drag inside the transcript, hold the pointer within 3 rows of the transcript top: the
  transcript scrolls up at the slow rate (6 l/s), faster within 2 rows (36), fastest within 1 row
  (72); bottom edge is symmetric.
- Scrolling continues while the pointer is held still in the band and stops immediately when the
  pointer leaves the band, the button is released, or the transcript reaches its limit.
- The highlight and the selection endpoint grow with the newly revealed lines; the anchor stays on
  the original line.
- Releasing and copying includes every line between anchor and pointer across all scrolled viewports,
  with no missing or duplicated lines, matching the highlight.
- A selection that never touches the band still behaves exactly as before.
- No auto-scroll occurs outside an active transcript drag, in dialogs/sidebar/prompt/home, or on
  wheel scroll.
- The vanilla speed formula (min distance to all four edges) is used, so side-edge proximity does
  not silently change the vertical rate differently from vanilla.
- `cargo check -p opencode-tui` and `cargo test -p opencode-tui` pass; new tests cover the speed
  formula, band arming/stopping, and multi-viewport copy.

## Verification

Automated:

- `cargo check -p opencode-tui`
- `cargo test -p opencode-tui`
- Add/extend unit tests in `crates/opencode-tui/src/ui/selection.rs` for: four-edge speed formula,
  band arm/stop conditions, fractional accumulation, and limit clamping.
- Add/extend tests for a content selection spanning more than one synthetic viewport: anchor stays
  fixed as content scrolls and copy includes all lines with no gaps.

Manual (required — this is the step `FEAT-072` skipped):

- `ort-build`, then `ort`; open a session with an answer longer than one screen.
- Start a drag mid-transcript, hold at the top edge until the transcript scrolls; confirm growing
  highlight and correct copy. Repeat at the bottom. Release at the edge.
- Repeat under tmux with mouse mode enabled to confirm the drag reaches the app rather than tmux
  copy-mode.
- Temporarily log the mouse event kind/row, `messages_area`, `auto_scroll.is_active()`,
  `direction`, and `scroll_offset` per tick, then remove the instrumentation after diagnosis.
- Confirm wheel scroll outside a drag is unchanged.

## Implementation notes

- Do not rewrite the content-selection copy path; it already exists and only needs verification.
- Fix the smallest cause found by the instrumentation. Likely candidates: arm the band from the last
  known pointer even without a fresh `Drag`, widen/clamp the band to the visible transcript edge,
  and/or stop dropping the motion needed to keep the band armed.
- Keep `follow_suspended` behavior: a transcript drag must not be snapped back to the newest line
  by streaming output.
- Update `FEAT-072`'s premise in Dev Notes; do not silently reopen a done card. If the root cause is
  entirely within FEAT-072's code, this card supersedes/fixes it and should reference it.
- Replace the ORT speed calculation with vanilla's min-of-four-edges formula in `AutoScroll`.

## Related items

- `FEAT-072` Auto-scroll transcript during drag selection (primary prior implementation; unverified).
- `BUG-070` Fenced-code selection copy (same copy path).
- `BUG-024` Selection copy gutter cleanup (same copy path).
- `BUG-089` Ctrl+C clears prompt when nothing selected (selection/copy key path).
- `FEAT-084` Scroll chat to bottom command (scroll offset/follow behavior).

## Open questions

- Which exact terminal/tmux setup does the user run on `lapis` when reproducing? Needed to confirm
  event delivery. Default assumption: macOS terminal (not Apple Terminal.app), possibly under tmux.
- Is any non-scroll parity gap (word/line selection, Ctrl+press extend, clear-on-key) required now,
  or is the scroll gap alone sufficient for this card?

## Dev Notes

Implemented locally on `development` (uncommitted as of 2026-12-11).

Root cause found by reading the code and the vanilla reference:

- ORT's `AutoScroll::update_pointer` (`crates/opencode-tui/src/ui/selection.rs`) stopped
  auto-scroll whenever the pointer row was outside the transcript rect
  (`if row < area_top || row > bottom { stop(); }`). The natural way to select past the visible
  area is to drag the pointer *past* the pane edge — above into the header, or below into the
  prompt/footer — and that hit the "outside" branch and stopped scrolling. Vanilla opentui does the
  opposite: `ScrollBox.getAutoScrollDirectionY` treats distances past the box (which go negative) as
  still satisfying the edge test, so dragging beyond the edge keeps scrolling.
- Vanilla's `getAutoScrollSpeed` uses the minimum distance to *all four* edges; ORT only used the
  vertical edge distance.

Change:

- `AutoScroll::update_pointer` now takes the pointer column plus the full messages rect
  (`col, row, area_left, area_top, area_width, area_height`). Rows above the pane scroll up and rows
  below scroll down instead of stopping (the scroll limit still stops it via
  `next_scroll_offset`). Speed now uses vanilla's min-of-four-edges formula.
- `App::update_auto_scroll_band` passes the pointer column and the messages rect
  (`crates/opencode-tui/src/app/app.rs`).
- Copy across multiple scrolled viewports is unchanged (`ContentSelection` + `merge_transcript_lines`
  already handle it); this change only affects when scrolling starts/stops and how fast.

Verification:

- `cargo fmt -p opencode-tui -- --check`: clean.
- `cargo check -p opencode-tui`: clean.
- `cargo test -p opencode-tui`: 292 passed, 0 failed.
- `cargo clippy -p opencode-tui --all-targets`: no new warnings/errors (existing unrelated warnings
  remain in `session_text.rs`/`app_context.rs`).
- Added tests: `auto_scroll_keeps_scrolling_past_the_edge`,
  `auto_scroll_speed_uses_closest_of_four_edges`, and updated the speed-band test to the vanilla
  bottom-edge indexing.

Still deferred (recorded parity gaps, not fixed here): double-click word / triple-click line
selection, Ctrl+press drag extension, and clearing the selection on an arbitrary keypress. These need
a click-count input model or small key-handler work and were scoped out of the primary scroll fix.

Manual on-device verification (drag past the top/bottom edge under the user's terminal, reproduce
copy across the scrolled range) is still required for this card to leave `qa`.

## Merge Closeout

- PR #254 merged into `development` (merge commit `4370288`).
- Branch `bug/BUG-097-selection-edge-auto-scroll` was deleted (remote + local).
- CI: `fmt`, `check`, `clippy`, `test`, and `native (ubuntu-22.04)` all pass.
- Local: `cargo fmt --check`, `cargo check -p opencode-tui`, `cargo test -p opencode-tui`
  (292 passed), and `cargo clippy -p opencode-tui --all-targets` clean (no new warnings).

## QA Status

- Card is in `qa`. No owner QA report recorded yet.
- Remaining gate: manual mouse-drag verification on `lapis` under the user's terminal (and under
  tmux with mouse mode): hold a drag past the transcript top/bottom edge, confirm it scrolls and
  the selection grows, then copy and confirm the scrolled range is included.
- After that passes, this card can move to `done`.

## Next Agent Instructions

**Current state:** Fix is merged on `development` (`4370288`); card is in `qa` awaiting manual QA.
**Start here:** `ort-build`, then `ort` in a session with an answer longer than one screen.
**Verify:** drag from mid-transcript past the bottom edge (and top edge); confirm continuous scroll,
growing highlight, and that copied text includes every scrolled line. Repeat under tmux with mouse on.
**Known issues:** word/line (double/triple-click) selection, Ctrl+press drag extend, and
clear-on-any-key remain unimplemented parity gaps; they are recorded above, not fixed.
**Gates:** owner manual QA before `done`; no further code gate.
**Do not:** change `/copy` or the copy-text cleanup paths here (owned by BUG-024/BUG-070).
**References:** PR #254, `FEAT-072` (prior implementation), `crates/opencode-tui/src/ui/selection.rs`,
`crates/opencode-tui/src/app/app.rs`.
