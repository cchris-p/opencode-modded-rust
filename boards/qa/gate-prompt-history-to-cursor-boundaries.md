---
id: "FEAT-037"
title: "Gate prompt history navigation to cursor boundaries"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "qa"
created: "2026-09-21"
updated: "2026-12-22"
---

# Gate prompt history navigation to cursor boundaries

## Summary

The prompt input box uses bare `Up`/`Down` to page through previously sent messages, but it does so
unconditionally. `Up`/`Down` should only walk history when the cursor is at the boundary of the
draft — at the very start for `Up` (previous message) and at the very end for `Down` (next message,
when one exists). Everywhere else, the arrows must stay in the editor and move the cursor, mirroring
how vanilla opencode handles it.

This card narrows and makes actionable one specific behavior of the broader prompt-history work in
`FEAT-036`.

## Evaluation of current behavior

History recall already exists and is persisted; it is the *trigger condition* that is wrong.

- Bare `Up`/`Down` are consumed in the prompt key handler and always call history navigation, with no
  cursor check: `crates/opencode-tui/src/components/prompt.rs:531-536`.
- `history_previous` / `history_next` blindly walk the in-memory list and set the cursor to the end of
  the loaded entry: `crates/opencode-tui/src/components/prompt.rs:706-745`.
- The same navigation is also reachable through `Alt+Up` / `Alt+Down`
  (`crates/opencode-tui/src/context/keybind.rs:168-169`) and dispatched at
  `crates/opencode-tui/src/app/app.rs:512-518`. That explicit keybind is the correct "always recall"
  escape hatch; the bare arrows should be the gated ones.
- Consequence in a multi-line draft: the input supports embedded newlines
  (`input_newline` / `input_newline_alt` insert `\n` at
  `crates/opencode-tui/src/app/app.rs:582-590`), but a bare arrow still pages history instead of
  moving the cursor between lines, so editing a multi-line prompt is effectively broken.
- History only contains submitted messages (`take_input` calls `push_history`, then persists to
  `prompt-history.json`: `crates/opencode-tui/src/components/prompt.rs:567-589`,
  `prompt.rs:100-103`). `Ctrl+C`/clear resets the recall cursor but does not add anything
  (`prompt.rs:591-600`). That storage gap is `FEAT-036`'s concern, not this card's.

## Reference behavior (vanilla opencode)

Vanilla opencode's prompt binds history navigation with a cursor guard
(`packages/tui/src/component/prompt/index.tsx`, `prompt.history.previous` / `prompt.history.next` in
the frozen TS reference line):

- Previous: if `input.cursorOffset !== 0`, it first moves the cursor toward the top of the buffer and
  does **not** touch history; only at offset `0` does it load the previous history item.
- Next: if `input.cursorOffset !== plainText.length`, it first moves the cursor toward the bottom and
  does **not** touch history; only at the end does it load the next item.
- After loading an item, the cursor is placed at the corresponding boundary (start for previous, end
  for next).

The Rust fork has no vertical/line cursor movement yet, so the immediate analog is the boundary gate
plus a "send the cursor to the boundary first" step.

## Expected behavior

- `Up`:
  - Cursor at offset `0` (start of draft) → load the previous history entry, cursor lands at start.
  - Cursor anywhere else → do not change history; move the cursor upward within the draft.
- `Down`:
  - Cursor at end of draft (`input.len()`) → load the next history entry if one exists, cursor lands
    at end.
  - Cursor anywhere else → do not change history; move the cursor downward within the draft.
- A single-line draft therefore behaves as: first `Up`/`Down` press snaps the cursor to the
  start/end but does not recall; the next press recalls. This matches vanilla's two-step feel.
- `Alt+Up` / `Alt+Down` remain an unconditional history recall regardless of cursor position.

## Scope

- Add a cursor-boundary gate around bare `Up`/`Down` history navigation in the prompt key handler.
- Implement (or minimally stub) vertical cursor movement so a non-boundary `Up`/`Down` keeps the
  arrows useful inside multi-line drafts rather than doing nothing.
- Keep `Alt+Up` / `Alt+Down` (and the `HistoryPrevious` / `HistoryNext` command actions) as the
  ungated recall path.
- Keep `history_index` / `history_draft` reset semantics correct when the user edits after a recall.
- Add focused tests for the gate: at-start vs mid-draft for `Up`, at-end vs mid-draft for `Down`,
  and single-line snap-then-recall.

## Non-goals

- Changing what is stored, where history is persisted, or how `Ctrl+C`-cleared drafts are captured
  (owned by `FEAT-036`).
- Redesigning the history list, adding a history picker, or changing the frecency/suggestion system.
- Changing `Alt+Up` / `Alt+Down` bindings or the command actions.
- Full multi-line editor work beyond the vertical movement needed for this gate.

## Open questions

- Should a single non-boundary `Up`/`Down` move the cursor by visual wrapped line, logical newline
  line, or just to the buffer boundary? Vanilla moves by visual line; the fork currently renders
  wrapped lines from `wrap_prompt_input`.
- When invoking `Up`/`Down` from a non-boundary position, should the cursor merely snap to the
  boundary (vanilla) or should a second press happen without an intermediate frame? Confirm with a
  real TUI test.
- Does the recall cursor belong at the start (previous) and end (next), matching vanilla, when the
  loaded entry is multi-line?

## Done when

- Bare `Up` only recalls history when the cursor is at offset `0`; bare `Down` only recalls when the
  cursor is at the end of the draft (`input.len()`), including for wrapped input.
- `Up`/`Down` at a non-boundary position never mutate history and keep the draft intact.
- In a wrapped (no-`\n`) draft, a single `Up`/`Down` moves the caret exactly one visual row and never
  changes the input.
- Multi-line drafts can be navigated with the arrows without losing the draft to a history load.
- `Alt+Up`/`Alt+Down` still recall unconditionally.
- Unit tests cover the gate and the snap-then-recall sequence.
- `cargo test -p opencode-tui` passes for the new tests (existing unrelated failures excepted).

## Recommended verification

- `ort-build`, then `ort`; type a prompt and confirm `Up` at the start recalls the previous message
  while `Up` mid-draft does not.
- Type a multi-line draft (`Ctrl+J` newlines) and confirm arrows move within it instead of paging
  history.
- Confirm `Down` at the end returns to the draft that was being edited before recall.
- Confirm `Alt+Up`/`Alt+Down` still page history from any cursor position.
- `cargo test -p opencode-tui --lib prompt -- --test-threads=1`.

## Related Items

- `FEAT-036` Persist and recall typed input-box messages after send or clear - the parent
  "historical message" feature; this card is the actionable slice that fixes the recall trigger
  condition (and its open question "up/down arrow history").
- `FEAT-006` Make Ctrl+D exit the TUI and Ctrl+C clear the prompt - same prompt-input key handling
  and history-on-clear intersection.
- `BUG-018` Prompt input cursor renders out of place - same prompt cursor/geometry surface; keep the
  vertical-movement implementation consistent with `wrap_prompt_input`.
- `BUG-013` Cursor on the input field needs to always be visible - cursor behavior in the prompt.
- `FEAT-004` Add in-session send-to-fork commands - reuses prompt-box contents and history.
- `PHASE-001` V1 daily-driver hardening.

## Notes

- Current behavior summary: bare arrows page history at any cursor position
  (`crates/opencode-tui/src/components/prompt.rs:531-536`); `Alt+Up`/`Alt+Down` are the registered
  history keybinds (`crates/opencode-tui/src/context/keybind.rs:168-169`).
- Vanilla reference: `packages/tui/src/component/prompt/index.tsx`, `prompt.history.previous` /
  `prompt.history.next` commands guard on `cursorOffset === 0` / `cursorOffset === plainText.length`
  in the frozen TS reference line.
- Keep the first implementation small: gate the bare arrows, preserve `Alt+*` recall, and add the
  minimum vertical movement needed so non-boundary arrows are not dead keys.

## Completion

- 2026-09-21: Implementation shipped in commit `05f1c1e` and merged into `development` via PR #70
  (merge commit `e0a059f69fee9ebdcc27fbf4d12c0f8a89fdb1b7`). The card had remained in `todo` after the
  merge; this closeout moves it to `done`.
- Delivered: bare `Up`/`Down` are gated on cursor boundaries, `move_cursor_vertical` navigates
  multi-line drafts, `Alt+Up`/`Alt+Down` remain the ungated recall path, and unit tests cover the gate
  and the snap-then-recall sequence.
- Verification: `cargo test -p opencode-tui --lib` (68 pass), including
  `bare_up_recalls_history_only_at_cursor_start`,
  `bare_down_recalls_history_only_at_cursor_end`,
  `bare_arrows_navigate_multiline_draft_without_recall`, and
  `explicit_history_navigation_is_ungated`. The `Alt+Up`/`Alt+Down` path is unchanged.
- The BUG-030 history-next fix (`ac394d8`) coexists in `prompt.rs` after the merge; verified both
  behaviors are present. Live TUI acceptance was not independently run; behavior is covered by the
  unit tests above.

## Reopened

- 2026-09-23: Reopened from `done` (`done` -> `qa` -> `doing`). Reported regression: in a multi-line
  or wrapped prompt box, pressing `Up`/`Down` to move between lines switches to the previous/next
  sent message instead of moving the caret, losing the draft. This is bad UX for multi-line prompts.
- Strong invariant restated: bare `Up`/`Down` may load a history entry **only** when the caret is on
  the very first character (`Up`) or the very last character (`Down`) of the whole input. Everywhere
  else the arrows move the caret one *visual* line inside the prompt and must not touch history.
- Root cause / gap: the shipped implementation gates on the logical first/last byte
  (`crates/opencode-tui/src/components/prompt.rs:609-622`) and moves the caret with
  `move_cursor_vertical` (`prompt.rs:845-869`), which only understands `\n` logical lines. The prompt
  actually renders wrapped visual rows via `wrap_prompt_input` (`prompt.rs:1387`) /
  `WrappedPromptInput::cursor_visual_position` (`prompt.rs:1320`). On a wrapped (no-`\n`) draft,
  non-boundary `Up`/`Down` collapses the caret to offset `0` / `len` in one press, so the *next*
  press immediately traverses history - the reported "switches message when moving a line".
- Fix direction: drive vertical movement off the same wrapped visual-row model used for rendering
  (preserve the visual column across rows), and keep history traversal gated strictly on the true
  buffer first/last character. `Alt+Up`/`Alt+Down` remain the ungated recall path.
- The original open question ("visual wrapped line vs logical newline line") is resolved: visual.

### Fix implemented (2026-09-23)

- `Prompt` now records the current prompt input width each render in `last_input_width: AtomicU16`
  (`crates/opencode-tui/src/components/prompt.rs`), set in `Prompt::render` from
  `prompt_input_width(area.width)`.
- `move_cursor_vertical` now wraps the draft with the same `wrap_prompt_input` used by rendering,
  resolves the caret's visual `(row, col)` via `WrappedPromptInput::cursor_visual_position`, and moves
  to the adjacent visual row preserving the visual column through the new
  `offset_at_visual_position` helper. It clamps to offset `0` / `input.len()` at the true top/bottom.
- Removed the logical-`\n`-only `line_bounds` / `byte_offset_for_column` helpers.
- The history gate is unchanged: bare `Up`/`Down` only call `history_previous` / `history_next` at
  offset `0` / `input.len()`; `Alt+Up`/`Alt+Down` stay ungated.
- New tests: `bare_arrows_move_by_wrapped_visual_row_without_recall`,
  `bare_down_moves_by_wrapped_visual_row_without_recall`. Existing
  `bare_arrows_navigate_multiline_draft_without_recall`,
  `bare_up_recalls_history_only_at_cursor_start`,
  `bare_down_recalls_history_only_at_cursor_end`, and
  `explicit_history_navigation_is_ungated` still pass.

### Verification (2026-09-23)

- `cargo fmt --all --check` - OK.
- `cargo test -p opencode-tui --lib prompt -- --test-threads=1` - 32 passed / 0 failed when skipping
  `tab_autocomplete_uses_first_candidate`. That test is a pre-existing environment-dependent flake:
  it fails identically at the baseline (changes stashed) and is unrelated to this card, as already
  recorded under BUG-030.
- `cargo test -p opencode-tui --lib -- --test-threads=1` - 125 passed / 0 failed with the same skip.
- Live TUI acceptance (`ort-build` + `ort`) is still pending human verification.

## PR

- https://github.com/cchris-p/opencode-modded-rust/pull/95

## Merge Closeout

- 2026-09-23: PR #95 merged into `development` at
  `69d92bdd72baa3c895e8b506430aa7724ff01047` (fix commit `976d78c`
  `fix(tui): move prompt caret by wrapped visual row (FEAT-037)`).
- Remote branch `feature/FEAT-037-gate-prompt-history-cursor-boundaries` was deleted after merge;
  local branch deleted with `git branch -d`. No handoff doc covers this card, so none was updated or
  archived.
- Card remains in `qa` until a QA report is recorded or a human explicitly marks it complete. Live
  TUI acceptance (`ort-build` + `ort`) has not been run.

## Reopened (2026-12-22) - Ctrl+C draft retention and cross-session recall parity

### Intake

- Source: owner report.
- Severity: P2 - prompt-history parity gap (degraded; workaround is retyping or recalling from the
  transcript).
- Product: `opencode-modded-rust` (ORT TUI prompt input).
- Reopened from `qa` -> `doing` (the card had been closed as done on 2026-09-21 and was in `qa`
  awaiting QA). Reusing this card instead of filing a new one.

### Reported behavior / reproduction

1. Type a prompt (at least 20 characters) into the prompt box and press `Ctrl+C` to clear it.
2. The box clears, but pressing `Up` to navigate to the previous prompt does not show the prompt
   just cleared; only earlier *sent* prompts are available.
3. Expected: `Ctrl+C` saves the cleared draft so one `Up` at cursor offset `0` recalls it
   immediately (one press because `Ctrl+C` leaves the cursor at offset `0`).
4. Expected: the saved draft survives leaving the session and starting the following session in
   the same terminal (new TUI process), so history recall returns it later.
5. The report referred to "Ctrl+Up". Vanilla's default history bindings are bare `Up`/`Down`
   (`history_previous`/`history_next`, gated on the cursor boundary); vanilla does not bind
   `Ctrl+Up`. ORT has the same gated bare `Up`/`Down` plus additional ungated
   `Alt+Up`/`Alt+Down` bindings; neither product currently binds `Ctrl+Up`.

### Vanilla reference findings (deep investigation)

Reference checkout: `/Users/cchrisleepyles/repos/opencode-modded` (vanilla 1.19.0 installed at
`~/.opencode/bin/opencode`). Its state directory contains
`~/.local/state/opencode/prompt-history.jsonl` with 50 lines.

1. **Clearing stores drafts.** `clearPrompt()` appends the current prompt before clearing when
   `store.prompt.input.trim().length >= DRAFT_RETENTION_MIN_CHARS` (20) or
   `store.prompt.parts.length > 0`
   (`packages/tui/src/component/prompt/index.tsx:104,1272-1284`). `input_clear` is bound to
   `ctrl+c` (`packages/tui/src/config/keybind.ts:161,364`), mapped to the `prompt.clear` command
   (`index.tsx:339-344`), which calls `clearPrompt()`. Submitted prompts are also appended
   (`index.tsx:1122-1125`) for normal, shell, and slash-command submissions.
2. **Global durable persistence.** History lives at
   `path.join(paths.state, "prompt-history.jsonl")`
   (`packages/tui/src/prompt/history.tsx:53`), where `paths.state` is
   `xdgState/opencode` (`packages/core/src/global.ts`), e.g.
   `~/.local/state/opencode/prompt-history.jsonl` on macOS/Linux. It is shared across sessions and
   workspaces.
3. **Format and bounds.** JSONL entries are `PromptInfo { input, mode?, parts }`; on mount vanilla
   parses lines, skips corrupt JSON, keeps the newest `MAX_HISTORY_ENTRIES = 50`, and rewrites the
   file to self-heal/trim (`history.tsx:27-41,60-64`). Append clones the entry, ignores only an
   exact consecutive duplicate (JSON equality including `mode`/`parts`), resets index to `0`, and
   either appends one line or rewrites the retained 50 entries (`history.tsx:85-110`).
4. **Cursor-gated Up/Down navigation.** Default `history_previous`/`history_next` are bare `up` and
   `down` (`packages/tui/src/config/keybind.ts:199-200,402-403`). The commands
   (`index.tsx:870-928`) only load history at the true boundary: previous requires
   `cursorOffset === 0`; if not at `0` it snaps to `0` only when already on the top visual row and
   otherwise lets the editor move the cursor up. Next requires
   `cursorOffset === input.plainText.length`; if not at the end it snaps to the end only when
   already on the bottom visual row and otherwise lets the editor move down. Loaded entries put
   the cursor at start (previous) or end (next) and restore `mode`/`parts`.
5. **`move` details.** `history.move(direction, input)` (`history.tsx:69-83`) uses index `0` as the
   blank-draft sentinel, negative indexes for entries counting from newest (`-1` newest), refuses
   `next > 0` / out-of-range, and returns `{ input: "", parts: [] }` at index `0`. It also refuses
   to move when the current history entry's text differs from the visible input and the visible
   input is non-empty (`current.input !== input && input.length`). ORT intentionally preserves a
   non-empty draft while browsing and parks on the newest entry instead of blanking (BUG-030), so
   those draft-preservation differences should stay unless strict bug-for-bug parity is requested.
6. **Cross-session behavior confirmed by code.** The JSONL file is loaded once when the prompt
   history provider mounts; a new TUI process/session loads the persisted entries from the durable
   state path, so a `Ctrl+C`-saved draft (or sent prompt) is recallable in the next session.

### ORT gaps / root cause

1. **`Ctrl+C` drops the draft instead of saving it.** ORT's `Ctrl+C` path calls
   `self.prompt.clear()` (`crates/opencode-tui/src/app/app.rs:771-784`), and `Prompt::clear`
   (`crates/opencode-tui/src/components/prompt.rs:922-931`) only empties input/pasted/cursor and
   resets the recall cursor. It never calls `push_history` or `store_history`. The same plain
   `clear()` is used by `input_clear` (`app.rs:1005-1007`), `CommandAction::ClearPrompt`
   (`app.rs:2503`), cut (`app.rs:2751`), and slash-command submission (`app.rs:3731`).
   `Prompt::take_input` (`prompt.rs:896-919`) is the only path that pushes and persists history
   (on submit), so there is no cleared-draft entry for `history_previous`/Up to find.
2. **History state path is not durable on macOS and does not match vanilla.**
   `prompt_state_dir()` (`prompt.rs:3349-3357`) resolves `OPENCODE_STATE_DIR` else
   `dirs::state_dir()/opencode` else `std::env::temp_dir()/opencode`, then appends `tui`, and the
   file is `prompt-history.json`. On macOS `dirs::state_dir()` is `None`, so the actual file was
   observed at `/var/folders/.../T/opencode/tui/prompt-history.json` (a temp directory that can be
   cleaned/rebooted). `ui_kv_path()` already falls back to
   `~/.local/state/opencode` (`crates/opencode-tui/src/context/app_context.rs:643-654`), and
   vanilla uses `~/.local/state/opencode/prompt-history.jsonl`; ORT history is therefore neither
   durable parity nor in the vanilla state location.
3. **Storage format / limits diverge.** ORT stores a JSON object
   `HistoryStore { entries: Vec<String> }` in `prompt-history.json` (`prompt.rs:68-70,202,3359-3400`)
   with `MAX_HISTORY_ENTRIES = 200` (`prompt.rs:25`), text only, no `mode`/`parts`, and rewrites the
   whole file on each push. Vanilla uses JSONL `PromptInfo` entries, max 50, with `mode`/`parts`.
4. **Navigation gating itself matches vanilla** for bare `Up`/`Down` at true boundaries and visual
   row movement (implemented in the 2026-09-23 fix) and `Alt+Up`/`Alt+Down` remain the ungated
   explicit bindings (`keybind.rs:173-174`, `app.rs:922-927`). Slash commands are not stored in
   ORT history even though vanilla appends all submissions. Home/help hints advertise
   `Alt+Up`/`Alt+Down` (`components/home.rs:45`, `components/dialogs/help.rs:81`), not bare
   `Up`/`Down`.

### Proposed fix (not implemented yet; awaiting owner confirmation)

1. Add a prompt clear-with-retention method mirroring vanilla `clearPrompt`: before clearing,
   when the trimmed draft has at least 20 characters (match vanilla
   `DRAFT_RETENTION_MIN_CHARS`, using character count) or there are pasted/attachment segments,
   push the expanded entry and persist it; then clear input, pasted segments, cursor, mode, and
   recall state. Wire the `Ctrl+C`/`CommandAction::ClearPrompt` path to this method (decide
   `Ctrl+U`/legacy `input_clear` separately). Keep plain `clear()` for programmatic resets and
   decide whether slash-command submissions should append to history like vanilla.
2. Make prompt state durable and vanilla-parity: resolve the state base like `ui_kv_path`/vanilla
   (`OPENCODE_STATE_DIR`, then `dirs::state_dir()/opencode`, then
   `~/.local/state/opencode`, temp only as last resort) and store prompt history at
   `.../opencode/prompt-history.jsonl` in vanilla-compatible JSONL
   (`{input, mode, parts}`), max 50 entries, skipping corrupt lines, deduping exact consecutive
   entries, appending one line normally and rewriting only when trimming/mount-healing. Read or
   migrate the existing ORT `tui/prompt-history.json` once if needed; decide whether to share the
   exact vanilla file (START-035 notes state paths are currently intentionally shared) or keep
   ORT-specific files in the same durable state directory.
3. Keep bare `Up`/`Down` cursor gating and `Alt+Up`/`Alt+Down` unchanged; optionally add a
   `Ctrl+Up`/`Ctrl+Down` alias only if the owner wants the literal chord, since vanilla has no
   `Ctrl+Up` default.
4. Add focused tests: `Ctrl+C` on an eligible draft -> one `Up` recalls it immediately (cursor at
   `0`); short drafts follow vanilla's 20-char threshold; pasted/parts entries retained; history
   persists to disk and a fresh `Prompt::new` (new session/process) loads and recalls it; JSONL
   corrupt-line/50-entry/dedupe behavior; existing cursor-gate, multiline, BUG-030, and
   `Alt+Up`/`Alt+Down` tests stay green. Manual verification via `ort-build` + `ort`: type a
   >=20-char prompt, `Ctrl+C`, `Up` once; `Ctrl+D`, rerun `ort` in the same terminal, `Up` again;
   confirm sent prompts and multiline arrow navigation unchanged.

### Open questions / owner decisions

- Match vanilla's 20-character/pasted-parts retention threshold exactly (recommended for parity), or
  save every non-empty cleared draft?
- Share vanilla's exact `~/.local/state/opencode/prompt-history.jsonl` file (recommended for
  parity; entries are compatible) or use an ORT-specific filename in the same durable state dir?
- Is a literal `Ctrl+Up` binding wanted, or is vanilla's bare `Up`/`Down` (plus existing
  `Alt+Up`/`Alt+Down`) sufficient?
- Should slash-command submissions also be recorded in history and should ORT's legacy `Ctrl+U`
  clear keep its current role?

### Done when (this reopen)

- `Ctrl+C` on an eligible draft records it in history; a single `Up` at offset `0` recalls it.
- Cleared drafts and sent prompts persist across TUI/session/process restarts from a durable state
  path matching vanilla (with graceful handling of old/corrupt data).
- Bare `Up`/`Down` cursor-boundary gating, visual-row multiline movement, BUG-030 behavior, and
  `Alt+Up`/`Alt+Down` remain intact; focused tests and manual TUI verification are recorded.


### Owner decisions (2026-12-22)

- Match vanilla's 20-character/pasted-parts retention threshold exactly.
- Share vanilla's `~/.local/state/opencode/prompt-history.jsonl` path and compatible JSONL entries.
- Vanilla keybinding alignment: bare cursor-gated `Up`/`Down` (no new `Ctrl+Up` alias); keep existing
  `Alt+Up`/`Alt+Down` as the extra ungated path.
- Match vanilla for slash commands (record submissions in history) and `Ctrl+U` (delete to line
  start, not clear prompt).

### Implementation (2026-12-22)

- `crates/opencode-tui/src/components/prompt.rs`
  - Replaced the ORT `HistoryStore { entries: Vec<String> }` JSON file with vanilla-compatible JSONL
    `HistoryEntry { input, parts, mode }`, max 50 entries, corrupt-line skipping, exact consecutive
    dedupe (including mode/parts), append-on-push (rewrite only on trim/self-heal), and self-healing
    parse on load.
  - History now resolves through the durable state base (`OPENCODE_STATE_DIR` -> `dirs::state_dir()/
    opencode` -> `~/.local/state/opencode` fallback -> temp last resort) and writes
    `prompt-history.jsonl` at the vanilla path. Legacy ORT `tui/prompt-history.json` entries are
    migrated on first load; frecency/stash stay under the `tui/` subdir.
  - Added `Prompt::clear_with_retention()` implementing vanilla `clearPrompt` retention (trimmed
    char count >= 20 or pasted segments present), before clearing editor state.
  - Added `Prompt::delete_to_line_start()` for vanilla `Ctrl+U` behavior.
  - History entries store pasted text as vanilla `parts` (`type: "text"`, `text`, `source.text`
    start/end/value) and restore ORT `PastedSegment`s when recalled so placeholders expand on resend;
    vanilla entries in the shared file load and expand correctly. Recalling entries restores
    `normal`/`shell` mode and cursor boundary (start for previous, end for next).
- `crates/opencode-tui/src/app/app.rs`
  - `Ctrl+C` and `CommandAction::ClearPrompt` now call `Prompt::clear_with_retention()`.
  - Local slash-command submission (`input_command_action`, e.g. `/update`) now goes through
    `take_input()` so it is recorded in history like vanilla; plain `clear()` remains for programmatic
    resets (cut/stash).
  - `Ctrl+U` now calls `Prompt::delete_to_line_start()` via the renamed
    `input_delete_to_line_start` keybind.
- `crates/opencode-tui/src/context/keybind.rs`: replaced `input_clear` (Ctrl+U) with
  `input_delete_to_line_start` (Ctrl+U).
- `crates/opencode-tui/src/components/dialogs/help.rs`,
  `crates/opencode-tui/src/components/dialogs/command_palette.rs`,
  `crates/opencode-tui/src/components/home.rs`: updated Clear prompt (`Ctrl+C`), `Ctrl+U` delete to
  line start, and prompt-history hints to mention `Up`/`Down` plus `Alt+Up`/`Alt+Down`.

### Tests added

- `clear_with_retention_records_long_draft_and_up_recalls_once`
- `clear_with_retention_drops_short_draft_like_vanilla_threshold`
- `clear_with_retention_keeps_short_pasted_draft`
- `clear_retains_draft_across_new_prompt_instances` (verifies JSONL file at vanilla path and fresh
  `Prompt::new` recall)
- `vanilla_history_entry_parts_restore_pasted_expansion`
- `history_jsonl_parses_last_50_and_skips_corrupt_lines`
- `legacy_ort_history_migrates_to_vanilla_jsonl`
- `history_dedupes_consecutive_entries_by_full_entry`
- `delete_to_line_start_removes_current_line_prefix_and_keeps_history`
- `input_delete_to_line_start_defaults_to_ctrl_u`

### Verification (2026-12-22)

- `cargo fmt --all --check` - pass.
- `cargo check -p opencode-tui` - pass.
- `cargo test -p opencode-tui --lib -- --test-threads=1` - 354 passed, 0 failed.
- `cargo test -p opencode-tui --lib prompt -- --test-threads=1` - included in the above; all prompt
  history/gating/multiline tests pass.
- `cargo clippy -p opencode-tui --all-targets` - completed; only pre-existing warnings outside the
  new code (no new warnings from the changed files).
- Live TUI acceptance (`ort-build` + `ort`: type >=20-char prompt, Ctrl+C, Up once; Ctrl+D, restart in
  same terminal, Up again) remains for QA on merged `development`.
## PR (2026-12-22)

- https://github.com/cchris-p/opencode-modded-rust/pull/310

## Merge Closeout (2026-12-22)

- PR #310 merged into `development` at `c137868`
  (`feat(FEAT-037): persist prompt history and retain cleared drafts`, commit `7318282`).
- Remote and local branch `feature/FEAT-037-prompt-history-parity` deleted after merge; checkout
  returned to synced `development`; card moved `doing` -> `qa`.
- Live TUI acceptance remains pending on merged `development`: run `ort-build` then `ort`, type a
  >=20-character prompt, press `Ctrl+C`, press `Up` once to recall it; `Ctrl+D` and rerun in the
  same terminal, press `Up` again; verify short (<20 chars) drafts are not retained, pasted-draft
  placeholders restore/expand, `Ctrl+U` deletes to line start, and multiline bare
  `Up`/`Down` plus `Alt+Up`/`Alt+Down` still behave as before.
