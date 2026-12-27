---
id: "TUI-005"
title: "Pasted [Pasted ~N lines] placeholder must delete as one unit"
priority: "P1"
type: "bug"
area: "TUI"
spec: "wiki/harness-substrate.md"
status: "done"
predecessors: "TUI-002, BUG-059"
created: "2026-12-26"
updated: "2026-12-26"
---

# Pasted [Pasted ~N lines] placeholder must delete as one unit

## Summary

When a large paste collapses to a `[Pasted ~N lines]` placeholder (`TUI-002`),
pressing **Backspace** (or **Delete**) removes a single character from the visible
placeholder and silently drops the hidden snippet. The user is left with a corrupt
token such as `[Pasted ~3 lines` and the original pasted text is gone.

Vanilla OpenCode treats the placeholder as one atomic virtual-text unit: a single
delete keystroke removes the entire `[Pasted ~N lines]` token, and with it the
hidden pasted text. ORT must match that.

Reported by the operator 2026-12-26:

> "Pasted lines where `[Pasted ~N lines]` appear should be deleted as one
> character (one delete button press should delete that entire string, which
> deletes the snippet). Just like opencode vanilla behavior."

## Reproduction

1. `ort-build`, then `ort` on a current `development` checkout.
2. Paste >= 3 lines in the prompt so it collapses to `[Pasted ~N lines]`.
3. With the cursor immediately after the placeholder, press **Backspace** once.
4. Observe: input becomes `[Pasted ~3 lines` (last char removed) and submitting
   sends the truncated literal, or the hidden snippet is lost.

Expected: one keypress removes the whole placeholder; the draft is empty (or the
surrounding typed text only), and the hidden pasted text is discarded together
with the placeholder.

The same defect exists for **Delete** with the cursor immediately before the
placeholder, and when the cursor sits inside the placeholder and either key is
pressed.

## Root cause

All paths in `crates/opencode-tui/src/components/prompt.rs`.

1. `handle_key` Backspace (`:636-648`) and Delete (`:649-660`) compute a
   single-character removal range (`prev_char_boundary` / `next_char_boundary`)
   and call `shift_pasted_segments(range_start, removed_len, 0)`.
2. `shift_pasted_segments` (`:1160-1177`) treats an edit that overlaps a
   placeholder as "invalidate the segment": it returns `false`, dropping the
   hidden content, but it does **not** expand the edit range. The input still
   only loses one character, so the visible placeholder text is left partially
   deleted while the snippet is thrown away.
3. The existing regression test `deleting_into_paste_placeholder_drops_its_content`
   (`:3569-3577`) asserts the buggy behavior:
   - `prompt.get_input() == "[Pasted ~3 lines"` and
   - `prompt.take_input() == "[Pasted ~3 lines"`.

## Fix direction

- Add a helper that, for a deletion at `[start, end)` (or at the cursor for
  backspace/delete), expands the range to the full `segment.start..segment.end`
  of any `PastedSegment` that:
  - ends at the backspace cursor (`cursor == segment.end`), or
  - starts at the delete cursor (`cursor == segment.start`), or
  - contains the cursor.
- Apply the expansion in `Backspace`, `Delete`, and `delete_to_line_start`
  (`:1014-1023`), so any deletion that overlaps a placeholder removes the whole
  placeholder in one edit.
- After removal, shift later placeholders by the actual removed length (reuse or
  extend `shift_pasted_segments`), and set `cursor_position` to the start of the
  removed placeholder for backspace (or leave it put for delete).
- Replace `deleting_into_paste_placeholder_drops_its_content` with a test that
  asserts the whole placeholder disappears and `take_input()` no longer contains
  `[Pasted`. Add cases for Delete-from-left and cursor-inside deletion.

## Scope

- Atomic deletion of an existing `[Pasted ~N lines]` placeholder (Backspace,
  Delete, and any overlapping range delete).
- A regression test covering both directions plus cursor-inside.

## Non-goals

- Paste threshold, placeholder styling, or expansion-on-submit behavior
  (`TUI-002` / `BUG-059` stay as-is).
- Atomic Left/Right cursor movement over the placeholder (possible follow-up).
- Reworking `PastedSegment` into a general extmark system.

## Done when

- One Backspace at the end of a placeholder removes the entire placeholder.
- One Delete before a placeholder removes the entire placeholder.
- Deleting from inside a placeholder removes the entire placeholder.
- No partial `[Pasted ~...` token can be left in the input by a delete.
- `take_input()` after removing the placeholder does not re-expand stale hidden
  text.
- `cargo test -p opencode-tui --lib` passes with the updated/added tests.

## Recommended verification

- `env -u OPENSSL_DIR SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib`
- `cargo fmt --all`, `cargo clippy -p opencode-tui --lib --tests`
- `ort-build` + `ort`: paste >= 3 lines, press Backspace once -> placeholder gone;
  repeat with cursor at start + Delete; type before/after and confirm a single
  press removes only the placeholder, not adjacent typed text.

## Evidence

- `crates/opencode-tui/src/components/prompt.rs:636-660` single-char delete path.
- `crates/opencode-tui/src/components/prompt.rs:1160-1177` overlap drops segment
  without expanding the edit.
- `crates/opencode-tui/src/components/prompt.rs:3569-3577` test asserts the
  broken output.
- Vanilla reference: `packages/tui/src/component/prompt/index.tsx` `pasteText`
  creates the placeholder as a virtual extmark; `packages/tui/src/prompt/part.ts`
  tracks/expands it. The virtual extmark is the atomic-delete unit.

## Related Items

- `TUI-002` Show a paste summary with line count in the prompt - introduced the
  placeholder, `PastedSegment`, and expansion-on-submit.
- `BUG-059` Pasted text bounded within the prompt input - paste normalization.
- `TUI-004` Attachment/mention autocomplete parity - same prompt editor.

## Dev Notes

Implemented on `bug/TUI-005-paste-placeholder-atomic-delete` off `development`.

- Added `Prompt::expand_pasted_delete_span` (`crates/opencode-tui/src/components/prompt.rs`),
  which expands a deletion range to the full byte range of every
  `PastedSegment` it touches (adjacent at the end for Backspace, at the start
  for Delete, or containing the cursor).
- Routed `Backspace`, `Delete`, and `delete_to_line_start` through it, so any
  overlapping delete removes the whole placeholder and the hidden snippet in one
  edit; later placeholders shift by the actual removed length.
- Replaced `deleting_into_paste_placeholder_drops_its_content` (which asserted
  the broken `[Pasted ~3 lines` output) with:
  `backspace_removes_entire_paste_placeholder_as_one_unit`,
  `delete_removes_entire_paste_placeholder_as_one_unit`,
  `deleting_inside_paste_placeholder_removes_entire_placeholder`, and
  `deleting_paste_placeholder_preserves_typed_neighbors`.

## Verification

- `env -u OPENSSL_DIR SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib`
  - 368 passed, 0 failed.
- `cargo clippy -p opencode-tui --lib --tests` - no new warnings from this
  change; remaining warnings are pre-existing in other files.
- `cargo fmt --all` applied.
- PR #331 CI: fmt, check, clippy, test, and native (ubuntu-22.04) all pass.

## PR / Merge Closeout

- PR #331 (https://github.com/cchris-p/opencode-modded-rust/pull/331) ->
  `development`, merge commit `dbe4638`.
- Card moved to `qa` after merge; not promoted to `done`.
- Remaining gate: owner visual QA on merged `development` (`ort-build` + `ort`:
  paste >= 3 lines, Backspace at end, Delete at start, cursor-inside delete,
  typed neighbors survive).

## QA Report

Agent-driven integrated QA on merged `development` (binary built from `2d397e3`).

- Method: real TUI in a tmux pty attached to an isolated server + deterministic
  mock provider (`scripts/qa/ort-qa-lib.sh`); isolated HOME/DB, no operator
  state.
- Signal: sent a bracketed paste (`\e[200~alpha\nbeta\ngamma\e[201~`); the pane
  rendered `[Pasted ~3 lines]`. Sent one `BSpace`; the pane then contained no
  `[Pasted` text at all (not even the old partial `[Pasted ~3 lines`).
- Result: PASS.
- Caveat: `ort` on this host resolves the installed artifact under
  `~/.local/share/ort/bin/current`, so it picks up the fix only after a dev
  build (`ort-build`) or a deployed release.
