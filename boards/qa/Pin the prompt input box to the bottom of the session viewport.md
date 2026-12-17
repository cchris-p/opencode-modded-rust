---
id: "FEAT-103"
title: "Pin the prompt input box to the bottom of the session viewport"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "qa"
created: "2026-12-17"
updated: "2026-12-17"
---

# Pin the prompt input box to the bottom of the session viewport

## Summary

Anchor the session prompt input box to the bottom of the session content area during a
conversation, matching vanilla OpenCode's layout: the transcript scrolls in a
`flexGrow={1}` pane and the prompt sits in a fixed `flexShrink={0}` pane at the bottom.
Today ORT's "follow content" layout places the prompt directly below the rendered
transcript, so it can float mid-screen on a short conversation and does not read as a
pinned input surface.

Prompt visibility on the session view is governed by the user's `Ctrl+T`
(`prompt_toggle` / `prompt_hidden`) setting. When the prompt is visible — including after
reappearing via `Ctrl+T` while scrolled up, or while an empty draft is scrolled up — it is
pinned to the bottom of the viewport rather than placed after the last transcript line,
so the user can see what they are typing while reading earlier output. The old implicit
empty-draft/near-bottom auto-hide does not override an explicitly shown prompt.

## Why this exists

Operator request 2026-12-17: "Make the input box stick to the bottom during conversation
(mimics opencode vanilla parity). This is so I can view what I am typing as I scroll up.
The ctrl T setting by the user still applies but when it reappears and I'm scrolled up,
it sticks to the bottom."

Current behavior and evidence:

- Session layout is in `SessionView::render_main`
  (`crates/opencode-tui/src/components/session.rs:287-412`). The visible-prompt branch at
  `session.rs:380-396` is explicitly "Follow content: prompt sits directly below rendered
  messages": it sizes the messages slot to `desired_messages_height` (transcript length
  capped at available height) and leaves a trailing `Constraint::Min(0)` filler, so with
  a short transcript the prompt floats up under the last message instead of at the
  bottom.
- Visibility gating was
  `let show_prompt = !prompt_hidden && (!prompt_empty || near_bottom);`
  (`session.rs:349-350`). `prompt_hidden` is the persisted `Ctrl+T` flag toggled at
  `crates/opencode-tui/src/app/app.rs:977-979` and
  `crates/opencode-tui/src/context/app_context.rs:304-307` (FEAT-064), and auto-hidden
  after submit by `hide_prompt` (`app_context.rs:310-313`, FEAT-074).
- Scroll state is owned by `SessionView` (`scroll_offset`, `follow_suspended`,
  `is_near_bottom` at `session.rs:1381`; `scroll_up` at `session.rs:1281`).
- Vanilla reference (`~/repos/opencode-modded`, pinned `f54ce313`, branch `dev`):
  `packages/tui/src/routes/session/index.tsx:1180-1295` renders the transcript
  `<scrollbox stickyScroll={true} stickyStart="bottom" flexGrow={1}>` and the prompt is
  the last child in a `<box flexShrink={0}>` (`index.tsx:1301-1333`), so the prompt is
  pinned to the bottom of the content column regardless of transcript length or scroll
  position.
- The home/first-screen prompt already uses a bottom-anchored layout
  (`crates/opencode-tui/src/components/home.rs:94-104`); this card is about the session
  conversation view.

## Scope

- In `SessionView::render_main`, when the prompt is visible, reserve the prompt's height
  as the final pinned slot at the bottom of the padded session content area and let the
  messages pane consume all remaining rows above it (`Constraint::Min(0)` instead of
  `Constraint::Length(desired_messages_height)`). Keep the header at the top and the
  subagent footer directly above the prompt.
- Apply the pinned-bottom layout whenever `show_prompt` is true, including:
  - a short transcript that does not fill the viewport;
  - a long transcript while the user is scrolled up (`near_bottom == false`);
  - the prompt reappearing via `Ctrl+T` while scrolled up; and
  - an empty prompt while scrolled up when `prompt_hidden` is false.
- Make session prompt visibility honor the persisted `Ctrl+T` `prompt_hidden` setting
  directly (`show_prompt = !prompt_hidden`), so the old implicit
  `(!prompt_empty || near_bottom)` rule no longer hides an explicitly shown prompt while
  scrolled up. Keep `FEAT-074` post-send auto-hide and `Ctrl+T` dispatch unchanged.
- Preserve the user's scroll position when the prompt appears or disappears: toggling
  `prompt_hidden` or typing while scrolled up must not jump the transcript to the bottom
  or reset `scroll_offset`. The transcript pane simply grows/shrinks by the prompt height.
- Keep the small-terminal fallback (`available_after_header_footer <= prompt_height`)
  working with the same pinned-bottom semantics.
- Keep the prompt's rendered rect (`prompt_area` returned by `render`) accurate so the
  memory-pressure banner (`app.rs` draw banner placement anchored above `prompt_anchor`)
  and slash-menu anchoring continue to sit above the pinned prompt.

## Non-goals

- Changing `Ctrl+T`, `/prompt`, `/prompt.toggle`, the command-palette entry, or the
  persisted `prompt_hidden` default.
- Changing post-send auto-hide (`FEAT-074`) or making typing auto-show a hidden prompt;
  revealing remains the `Ctrl+T` display setting.
- Changing prompt height calculation (`Prompt::desired_height` / `.max(3)`), prompt
  editing, cursor placement, history, paste, or submit behavior.
- Changing the home/first-screen prompt layout.
- Changing scroll-to-bottom behavior/commands (`FEAT-084`), follow suspension, mouse
  wheel scrolling, or transcript pagination (`FEAT-101`) semantics.
- Restyling the prompt or transcript.

## Implementation plan

1. **Sticky layout** — `crates/opencode-tui/src/components/session.rs`,
   `render_main` (`session.rs:357-397`):
   - Replace the visible-prompt "Follow content" branch with a bottom-pinned layout:
     `[Length(header_height), Min(0) /* messages */, Length(session_footer_height), Length(prompt_height), Length(0)]`
     and drop the `desired_messages_height` calculation. Keep the `!show_prompt` branch
     and the small-terminal fallback (which should also leave the prompt at the bottom
     of the available area rather than floating).
   - Keep `show_prompt`, `prompt_height`, `header_height`, and `session_footer_height`
     computation unchanged.
   - Update the BUG-054 comment/measure flow as needed: measurement still happens before
     sizing, but the messages slot is now the remaining height rather than transcript
     height.
2. **Scroll stability** — verify `render_messages` (`session.rs:698-1060`) sees the new
   messages-pane height. Its viewport height and `max_scroll_offset` will change by
   `prompt_height` when the prompt toggles; make sure a scrolled-up user is not snapped to
   the bottom when the prompt becomes visible or hidden. Clamp only if the offset exceeds
   the new max, and do not reset `follow_suspended` or call `scroll_to_bottom` from the
   layout/toggle path.
3. **Tests** — `crates/opencode-tui/src/components/session.rs` tests (use the
   `ratatui::TestBackend` pattern at `session.rs:3250-3290`):
   - Assert the prompt rect's bottom edge is pinned to the bottom of the padded session
     content area for a short transcript (where the old layout floated it directly below
     the last message) and for a long transcript.
   - Assert that with `prompt_hidden = false` and a non-empty draft while scrolled up
     (`scroll_offset > 0`, `follow_suspended`), the prompt is still at the bottom and the
     scroll offset is unchanged across frames.
   - Assert toggling `prompt_hidden` from false to true and back while scrolled up keeps
     the prompt pinned at the bottom when visible and does not jump the transcript to the
     bottom.
   - Keep the existing `hidden_prompt_reserves_zero_rows_with_a_non_empty_draft` and
     `visible_prompt_reserves_rows_with_a_non_empty_draft` tests passing; adjust any test
     that assumed the prompt followed directly below short content.
4. **Verification** — `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui`,
   `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib`, then `ort-build` and
   `ort` for the visual check.

## Acceptance criteria

- With the prompt visible on a short session, the input box sits at the bottom of the
  session content area, not immediately below the last message.
- With a long session, scrolling up keeps the input box pinned at the bottom of the
  viewport while transcript content scrolls above it.
- Pressing `Ctrl+T` to hide the prompt still collapses it to zero rows and expands the
  transcript; pressing `Ctrl+T` again while scrolled up brings it back pinned to the
  bottom without jumping the transcript to the newest message.
- Typing while scrolled up makes the prompt appear pinned to the bottom so the user can
  see what they are typing, and does not reset the scroll position.
- With `prompt_hidden = false`, an empty prompt stays visible and pinned to the bottom
  while scrolled up; pressing `Ctrl+T` hides it (zero rows) and pressing `Ctrl+T` again
  restores it pinned to the bottom.
- The prompt rect returned by `render` is the pinned bottom rect, so the memory banner
  and slash menu remain anchored above it.
- Covered by `TestBackend` layout tests for short/long transcripts and the scrolled-up
  toggle/typing cases.

## Constraints

- Do not alter `prompt_hidden` persistence, `Ctrl+T` dispatch, auto-hide-after-send, or
  input handling; only the session-view visibility gate becomes `!prompt_hidden`.
- Do not consume extra vertical rows when the prompt is hidden; the transcript must keep
  the reclaimed space.
- Keep the prompt rendered only when `show_prompt && layout[3].height > 0` so
  `Prompt::render`/`set_cursor` behavior (FEAT-064, BUG-013) is preserved.
- Preserve the flat `boards/<lane>/` convention and existing frontmatter shape.

## Recommended verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib` — pass, including the
  new layout tests. (Note: `prompt.rs` tests `tab_autocomplete_uses_first_candidate` and
  `utf8_backspace_delete_and_cursor_are_char_safe` have been flaky on rerun; unrelated.)
- `ort-build` then `ort`: open a short session and confirm the input box is at the bottom;
  open a long session, scroll up, and confirm the box stays at the bottom; press `Ctrl+T`
  twice while scrolled up and confirm it returns at the bottom without snapping the
  transcript to the end; type while scrolled up and confirm the box appears at the bottom
  and the draft is visible; confirm `Enter` still submits and the `FEAT-074` post-send hide
  still applies.

## Dev Notes

Implemented and committed on `development` (2026-12-17).

- `crates/opencode-tui/src/components/session.rs` (`SessionView::render_main`): replaced
  the "Follow content" branch (`Constraint::Length(desired_messages_height)` plus a
  trailing `Constraint::Min(0)`) with the vanilla-parity layout
  `[header, Min(0) /* messages */, session_footer, prompt_height, Length(0)]`, so a
  visible prompt is pinned to the bottom of the padded session content area and the
  transcript fills the rows above it. The `!show_prompt` and small-terminal fallback
  branches, `Ctrl+T` dispatch, and `FEAT-074` auto-hide are unchanged.
- Changed session prompt visibility from
  `!prompt_hidden && (!prompt_empty || near_bottom)` to `!prompt_hidden`, so the user's
  `Ctrl+T`/persisted setting fully controls visibility on the session view and an empty
  prompt no longer disappears when scrolled up. This was the missing behavior in the
  first implementation: for long transcripts the old layout was already bottom-anchored,
  so only the implicit empty-draft hide made scrolling up look unchanged.
- Removed the now-unused measure-only pre-pass, `measured_line_count` field, and
  `measure_only` parameter from `render_messages`; pane height no longer depends on the
  transcript line total. Follow/scroll clamping logic in `render_messages` is unchanged,
  so a scrolled-up offset is preserved when the prompt appears, disappears, or is
  toggled.
- Added `TestBackend` tests:
  `visible_prompt_is_pinned_to_the_bottom_for_a_short_transcript`,
  `prompt_stays_pinned_when_scrolled_up_and_toggled`, and
  `prompt_stays_pinned_while_scrolled_up_for_empty_hidden_and_typed_states`. They assert
  the prompt rect's bottom edge equals the padded content bottom, an empty prompt stays
  pinned while scrolled up when `prompt_hidden = false`, `Ctrl+T` hide/show collapses and
  restores it pinned, and scroll offset does not jump on reveal/toggle/typing.

Verification run:

- `cargo fmt --all` — applied.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib` — 340 passed, 0 failed.
- `cargo build -p opencode-cli` — clean; refreshed `target/debug/opencode-modded-rust`.

QA pending: interactive visual check on a short and a long (scrolled-up) session using a fresh
`OPENCODE_RUST_USE_CHECKOUT=1 ort` launch. The currently open chat session process predates this
change and must be restarted to pick it up.

## Next Agent Instructions

**Current state:** FEAT-103 implemented and committed on `development`; card in `qa`.
**Start here:** `git -C ~/apps/opencode-modded-rust log -1 --stat` and
`boards/qa/Pin the prompt input box to the bottom of the session viewport.md`.
**Verify:** open a fresh `OPENCODE_RUST_USE_CHECKOUT=1 ort`; on a long session scroll up with
`Ctrl+T` shown (empty or typed draft), confirm the box stays pinned to the bottom and the
transcript does not jump; toggle `Ctrl+T` hidden/shown while scrolled up; confirm short sessions
also place the box at the bottom.
**Known issues:** the session currently running this work is the old artifact binary; launch a
new checkout TUI to observe the change. `prompt.rs` autocomplete/utf8 cursor tests have been
flaky on rerun and are unrelated.
**Gates:** operator interactive QA on the rebuilt checkout; then promote FEAT-103 to `done`.
**Do not:** touch `main`, change `FEAT-074` auto-hide or `Ctrl+T` persistence, or re-add the
implicit empty-draft/near-bottom hide rule on the session view.
**References:** FEAT-064, FEAT-074, BUG-013, FEAT-101.

## Related Items

- `FEAT-064` Hide the prompt input box with a Ctrl+T display toggle while keeping input
  active — owns `prompt_hidden`, `Ctrl+T`, and the render gate this layout must preserve.
- `FEAT-074` Auto-hide the prompt input box after every sent message — owns the post-send
  hide transition; out of scope to change.
- `FEAT-084` Add a command to scroll the chat to the bottom — adjacent scroll behavior that
  must keep working with the bottom-pinned prompt.
- `BUG-013` Cursor on the input field needs to always be visible — cursor placement in the
  prompt rect must remain correct.
- `FEAT-101` Paginate long-session transcript loading — the scroll viewport height feeding
  paging/scroll calculations changes with the pinned prompt layout.
