---
id: "REFACTOR-003"
title: "Unify Alt option word skipping across all text input fields"
priority: "P2"
type: "refactor"
area: "REFACTOR"
spec: "invariants/option-selection.md"
status: "qa"
created: "2026-12-13"
updated: "2026-12-13"
---

# Unify Alt option word skipping across all text input fields

## Summary

Make Alt/Option word skipping (`Alt+Left`/`Alt+Right` and the `Alt+b`/`Alt+f` forms) a property of a
single shared text-edit path that every free-text surface uses, and adopt that path everywhere.

Today the main prompt and the rename/export dialogs already skip by word, but the question prompt's
`Type your own answer` field only accepts `Alt+Left`/`Alt+Right` and drops the `Alt+b`/`Alt+f` form,
and every list/filter/search field is still an append-only `String` with no caret at all. The fix is
one reusable edit buffer plus one key-to-edit mapping, wired into every remaining input.

## Why this exists

The same keystroke behaves differently depending on which widget a field happens to use and which
key form the terminal emits. Users expect one editing model in every text box. This also closes the
remaining violation of `invariants/option-selection.md` (every text-entry field must be
caret-editable; append/pop-only editing is a defect) for the list/filter/search fields, which
`BUG-031` explicitly deferred.

## Reported behavior

- `Alt+Left`/`Alt+Right` (and macOS `Option+Left`/`Option+Right`) skip by word in the main prompt.
- In the question prompt `Type your own answer` field, word skipping does not work.
- In list/filter/search fields it does not work and there is no caret; editing is append-only and
  `Backspace` only removes the tail.

## Current state and code evidence

Already compliant (reference behavior; do not change semantics):

- Main prompt maps `Alt+b`/`Alt+f` and `Alt+Left`/`Alt+Right` to word movement:
  `crates/opencode-tui/src/components/prompt.rs:541-555`, `:597-609`.
- `prompt_should_handle_key` forwards exactly those Alt keys to the prompt:
  `crates/opencode-tui/src/app/app.rs:5770-5791`.
- Session rename and sessions-list rename already route `Alt+Left`/`Alt+Right` and `Alt+b`/`Alt+f`:
  `crates/opencode-tui/src/app/app.rs:1694-1704`, `:1728-1740`, `:1999-2010`, `:2038-2046`.
- Session export already routes both forms:
  `crates/opencode-tui/src/app/app.rs:1749-1756`, `:1812-1823`.
- Shared cursor-aware buffer already exists and reuses the prompt boundary helpers:
  `crates/opencode-tui/src/components/dialogs/text_input.rs` (`DialogTextInput`, re-exported at
  `crates/opencode-tui/src/components/dialogs/mod.rs:85`).

Gap 1 — question prompt drops the `Alt+b`/`Alt+f` form:

- `QuestionPrompt::move_word_left`/`move_word_right` delegate to the buffer:
  `crates/opencode-tui/src/components/question.rs:343-353`.
- `Alt+Left`/`Alt+Right` are routed:
  `crates/opencode-tui/src/app/app.rs:572-585`.
- The `Char(c)` branch drops every Alt-modified character, including `Alt+b`/`Alt+f`
  (`crates/opencode-tui/src/app/app.rs:600-606`), so terminals that emit that form (common for
  macOS Option+Arrow) never reach the buffer. The main prompt handles both forms; the question
  prompt does not. That asymmetry is the reported symptom.

Gap 2 — list/filter/search fields are append/pop-only and never receive caret keys:

- Command palette: `crates/opencode-tui/src/components/dialogs/command_palette.rs:278-286`,
  routing `crates/opencode-tui/src/app/app.rs:1929-1951`.
- Model select: `crates/opencode-tui/src/components/dialogs/model_select.rs:119-127`,
  routing `crates/opencode-tui/src/app/app.rs:1953-1972`.
- Theme list: `crates/opencode-tui/src/components/dialogs/theme_list.rs:95-103`,
  routing `crates/opencode-tui/src/app/app.rs:2116-2159`.
- Skill list: `crates/opencode-tui/src/components/dialogs/skill_list.rs:58-66`,
  routing `crates/opencode-tui/src/app/app.rs:1873-1894`.
- Sessions-list filter: `crates/opencode-tui/src/components/dialogs/session_list.rs:114-126`,
  routing `crates/opencode-tui/src/app/app.rs:2057-2112`.
- Slash-command popup query: `crates/opencode-tui/src/components/slash_command.rs:116-126`,
  routing `crates/opencode-tui/src/app/app.rs:1896-1928`.
- Prompt-stash search: `crates/opencode-tui/src/components/dialogs/prompt_stash.rs:57-65`,
  routing `crates/opencode-tui/src/app/app.rs:1833-1872`.
- Settings API-key/OAuth/base-URL entry: `crates/opencode-tui/src/components/settings.rs:175-181`,
  routing `crates/opencode-tui/src/app/app.rs:3907-3985`.

Adjacent defect that blocks a real text field (in scope, see Locked Decisions):

- Prompt-stash binds bare `d` to "delete selected" before the guarded text arm
  (`crates/opencode-tui/src/app/app.rs:1846-1862`), so the search field can never contain `d`.
  A free-text field must not capture a printable character (`invariants/option-selection.md`).

Out of scope (not a reachable text field):

- `ProviderDialog.api_key_input` (`crates/opencode-tui/src/components/dialogs/provider.rs:31-32`) is
  dead UI: `provider_dialog.open()` is never called anywhere. It has no typing route. Do not migrate
  it; leave it or remove it in a separate cleanup.

## Target surface matrix

| Surface | File | Today | Target |
| --- | --- | --- | --- |
| Main prompt | `components/prompt.rs` | full (both Alt forms) | reference, unchanged behavior |
| Question custom answer | `components/question.rs` | `Alt+Arrows` only | both Alt forms via buffer |
| Session rename | `dialogs/session_rename.rs` | full | unchanged |
| Sessions-list rename | `dialogs/session_list.rs` | full | unchanged |
| Export filename | `dialogs/session_export.rs` | full | unchanged |
| Command palette search | `dialogs/command_palette.rs` | append/pop | buffer + caret + word move |
| Model select search | `dialogs/model_select.rs` | append/pop | buffer + caret + word move |
| Theme list search | `dialogs/theme_list.rs` | append/pop | buffer + caret + word move |
| Skill list search | `dialogs/skill_list.rs` | append/pop | buffer + caret + word move |
| Sessions-list filter | `dialogs/session_list.rs` | append/pop | buffer + caret + word move |
| Slash-command popup | `components/slash_command.rs` | append/pop | buffer + caret + word move |
| Prompt-stash search | `dialogs/prompt_stash.rs` | append/pop, `d` captured | buffer + caret + word move; `d` types |
| Settings API key / OAuth code / Ollama URL | `components/settings.rs` | append/pop | buffer + caret + word move (masked caret for API key) |
| Provider dialog API key | `dialogs/provider.rs` | dead | untouched |

## Locked decisions

- **One buffer, one key map.** Reuse `DialogTextInput` as the single buffer. Add a shared
  `TextEdit` enum + `TextEdit::from_key(KeyEvent) -> Option<TextEdit>` in
  `components/dialogs/text_input.rs`, and `DialogTextInput::apply(TextEdit) -> bool` returning
  whether the text changed. Do not add per-field key handling or a second buffer.
- **Key mapping (single source of truth).** `TextEdit::from_key` maps:
  - `Alt+Left` and `Alt+b` (case-insensitive) → `WordLeft`
  - `Alt+Right` and `Alt+f` (case-insensitive) → `WordRight`
  - `Left`/`Right` → char move, `Home`/`End` → boundary, `Delete`/`Backspace` → delete
  - plain `Char(c)` (no Control/Alt) → `Insert(c)`
  - anything with `Control`, and `Enter`/`Esc`/`Tab`/`BackTab`/`Up`/`Down`, → `None`
  - Alt + any other char → `None` (never inserted)
- **Word semantics stay the prompt's.** Reuse `prev_word_boundary`/`next_word_boundary`/
  `is_word_char`; never reimplement word rules.
- **Filters re-filter only on content change.** Call `filter()`/`refresh_filter()` when `apply`
  reports a change; pure caret moves do not reset selection or re-filter.
- **Prompt-stash delete moves off bare `d`.** Bind delete to `Ctrl+D` (the dialog consumes keys, so
  it will not reach the global exit binding) and update the footer hint; plain `d` types into the
  search. Keep `Enter` load and `Esc` close.
- **Settings API-key stays masked but caret-aware.** Render `*` per character before the caret,
  the `▏` caret, then `*` after, using `split_at_cursor()` char counts. OAuth-code and Ollama-URL
  fields render the plain value with the caret at the offset.
- **Keep `DialogTextInput` name and module.** It is already re-exported; renaming ripples without
  value. `settings.rs`/`slash_command.rs` import it via `super::dialogs::DialogTextInput`.
- **Main prompt routing may adopt the shared key map but not the shared buffer.** Replace the
  inline Alt match with `TextEdit::from_key` only if it is a mechanical, behavior-preserving swap;
  the prompt's multi-line buffer and history stay untouched.

## Implementation plan

1. **Extend the shared buffer** — `crates/opencode-tui/src/components/dialogs/text_input.rs`:
   - Add `pub enum TextEdit { Insert(char), Backspace, Delete, MoveLeft, MoveRight, WordLeft,
     WordRight, Home, End }`.
   - Add `impl TextEdit { pub fn from_key(key: KeyEvent) -> Option<TextEdit> }` implementing the
     locked key mapping.
   - Add `impl DialogTextInput { pub fn apply(&mut self, edit: TextEdit) -> bool }` that performs
     the edit and returns `true` only when the value changed (`Insert`, effective `Backspace`/
     `Delete`); caret moves return `false`.
   - Add `pub fn chars_before_cursor(&self) -> usize` for masked rendering.
   - Unit-test `from_key` for all forms and `apply` change-reporting.

2. **Convert each filter/search field to the buffer.** For each of `command_palette`,
   `model_select`, `theme_list`, `skill_list`, `session_list` (filter), `prompt_stash`,
   `slash_command`:
   - Replace `query: String` with `query: DialogTextInput`.
   - Replace `handle_input`/`handle_backspace` internals with `apply(TextEdit::Insert(_))` /
     `apply(TextEdit::Backspace)`; keep/replace `query()` to return `self.query.value()`.
   - Add `pub fn apply_edit(&mut self, edit: TextEdit) -> bool` that applies to the buffer and
     re-filters when changed; route it from the app.
   - Update `filter()`/`refresh_filter()` to read `self.query.value()`.
   - Update the render query line to split at the caret:
     `before | ▏ | after` from `split_at_cursor()`.
   - Slash popup: preserve "backspace closes when empty" — if the buffer was empty and `Backspace`
     is pressed, return `false` so the caller closes.

3. **Settings input** — `crates/opencode-tui/src/components/settings.rs`:
   - Replace `input_value: String` with a buffer (or add a parallel caret); update
     `input_value()` to `value().trim().to_string()`.
   - Add `apply_edit(TextEdit)` and route caret keys in `App::handle_settings_key`
     (`crates/opencode-tui/src/app/app.rs:3907-3985`) for `Some(mode)`.
   - Render caret-aware plain value for OAuth/Ollama and masked caret for API key as decided.

4. **Question prompt** — `crates/opencode-tui/src/app/app.rs` question block (`:561-610`):
   - Add a specific `KeyCode::Char(c)` arm before the existing one:
     if `ALT` and `c` is `b/B`/`f/F`, call `question_prompt.move_word_left()/move_word_right()`.
   - Keep non-Alt char routing to `type_char` so digit/letter option mnemonics still work when the
     text field is inactive.

5. **App routing** — for each converted dialog block, replace the `Char(c)`/`Backspace` arms with a
   single `if let Some(edit) = TextEdit::from_key(*key) { dialog.apply_edit(edit); return Ok(true) }`
   before the existing `Esc`/`Enter`/`Up`/`Down`/`Tab` match. In prompt-stash, add
   `KeyCode::Char('d') if CONTROL` for delete and remove the bare `d` arm.

6. **Hints** — update the prompt-stash footer to `Enter load  Ctrl+D delete  Esc close`.
   No other hint changes are required (search fields advertise no option mnemonics).

## Scope

- Add `TextEdit` + `apply`/`chars_before_cursor` to `DialogTextInput` and tests.
- Adopt the buffer and caret rendering in: command palette, model select, theme list, skill list,
  sessions-list filter, slash-command popup, prompt-stash search, settings API-key/OAuth/Ollama
  entry.
- Fix the question prompt to accept `Alt+b`/`Alt+f` in addition to `Alt+Left`/`Alt+Right`.
- Move prompt-stash delete to `Ctrl+D` so plain `d` types.
- Centralize Alt/Option word-nav mapping in `TextEdit::from_key`; use it in every converted field
  and optionally in the main prompt's routing.

## Non-goals

- Word deletion (`Alt+Backspace`/`Alt+Delete`), text selection, undo/redo, or a full
  readline/emacs/vi editing layer.
- Changing filter matching semantics, list ordering, or dialog workflows.
- Changing plain `Left`/`Right` behavior where arrows also move option focus (e.g. question option
  rows when the custom text field is inactive).
- Migrating or deleting the unreachable `ProviderDialog` API-key field.
- Making keybindings user-configurable.
- Re-litigating `BUG-014` (prompt word skipping) or `BUG-031` (dialog caret/export digits).
- Fixing terminal-level Option-key character emission that never reaches crossterm as an Alt event;
  this card achieves prompt parity, not terminal-configuration parity.

## Acceptance criteria

- In the question prompt `Type your own answer` field, `Alt+Left`/`Alt+Right` **and**
  `Alt+b`/`Alt+f` both skip by word and keep the caret visible.
- Every surface in the matrix is caret-editable: `Left`/`Right` move by character, `Home`/`End`
  jump to the boundaries, typing inserts at the caret, `Backspace`/`Delete` delete around the
  caret, and the `▏` caret is drawn at the caret offset.
- `Alt+Left`/`Alt+Right` and `Alt+b`/`Alt+f` skip by word in every converted field, with word
  boundaries identical to the main prompt (punctuation and multibyte safe).
- Filtering still works after caret edits: the filtered list reflects the full query value, and
  `Enter`/`Esc`/`Up`/`Down`/`Tab` behavior is unchanged.
- Prompt-stash accepts `d` in the search string and `Ctrl+D` deletes the selected entry; the footer
  states the real key.
- Settings API-key input stays masked, and the caret is positioned within the masked display; OAuth
  code and Ollama URL show and edit their real value with a caret.
- `cargo fmt --check -p opencode-tui`, `cargo check -p opencode-tui`, `cargo clippy -p
  opencode-tui --all-targets`, and `cargo test -p opencode-tui` pass, including new tests.

## Done when

- All acceptance criteria are met.
- No reachable free-text surface stores an append/pop-only `query`/`input` `String`; every one uses
  `DialogTextInput`.
- `TextEdit::from_key` is the only place Alt/Option word-nav is decoded, and it is unit-tested.
- `cargo test -p opencode-tui` passes.

## Test plan

- `text_input.rs` unit tests:
  - `from_key` maps `Alt+Left`/`Alt+b`/`Alt+B` → `WordLeft`; `Alt+Right`/`Alt+f`/`Alt+F` →
    `WordRight`.
  - `from_key` maps plain arrows/Home/End/Delete/Backspace/printable char; returns `None` for
    Control-modified keys, `Alt+<other>`, `Enter`, `Esc`, `Tab`, `Up`, `Down`.
  - `apply` reports change only for content-changing edits, and `chars_before_cursor` is correct
    across multibyte text.
- Per-component tests (using `apply_edit` directly, no key harness needed):
  - Command palette and sessions filter: insert in the middle, delete forward/backward, word-skip,
    and confirm the filter result matches the edited query.
  - Prompt-stash: `d` inserts into the query; `Ctrl+D` (change-report path) deletes the selection.
  - Settings: masked API-key caret split counts characters, not bytes; OAuth plain caret split.
- Existing `DialogTextInput` word/multibyte tests must keep passing unchanged.

## Recommended verification

- `cargo fmt --check -p opencode-tui`, `cargo check -p opencode-tui`,
  `cargo clippy -p opencode-tui --all-targets`, `cargo test -p opencode-tui`.
- `ort-build`, then `ort` in a real terminal.
- Trigger a tool question with a custom-answer option; type a multi-word answer and verify both
  `Alt+Left`/`Alt+Right` and `Alt+b`/`Alt+f` (or macOS `Option+Left`/`Option+Right`) skip by word.
- For each filter/search surface: edit mid-string, insert/delete at the caret, `Home`/`End`,
  word-skip both directions, and confirm filtering and selection still behave.
- Prompt stash: type `d` into the search, then `Ctrl+D` to delete, and confirm the footer hint.
- Settings: enter an API key and confirm masking plus caret; enter an Ollama URL and OAuth code and
  confirm plain caret editing.

## Related Items

- `BUG-014` Enable Alt key word skipping in prompt input — established prompt word skipping and the
  `Alt+b`/`Alt+f` handling this card generalizes.
- `BUG-031` Dialog text inputs lack cursor navigation and the export option toggles capture digits —
  introduced `DialogTextInput` and explicitly deferred the list/filter fields to a follow-up; this
  card is that follow-up plus the question-prompt gap.
- `invariants/option-selection.md` — caret-editability rule and the text-entry/focus-selection rules
  this card enforces.
- `TUI-004` — attachment/@-mention autocomplete, another input-adjacent surface to keep consistent.

## Notes

- `BUG-031`'s locked decision was one shared cursor-aware struct, not per-field copies; this card
  extends that struct rather than adding a second editing model.
- macOS terminals commonly deliver `Option+Left`/`Option+Right` as `Alt+b`/`Alt+f`; handling only
  `Alt+Left`/`Alt+Right` leaves macOS users broken even when the code looks correct.
- The prompt-stash bare-`d` capture is the only pre-existing printable-key collision in these
  search dialogs; all other single-letter actions in them are modifier-gated
  (`session_rename`/`session_delete` use Ctrl, verified in `context/keybind.rs:194-199`).
- Keep the `▏` glyph and theme colors already used by these renderers; this is caret positioning,
  not a visual redesign.
- If `cargo clippy` surfaces pre-existing warnings, do not expand scope to fix unrelated lints.

## Implementation Notes

- Added `TextEdit` (`Insert`, `Backspace`, `Delete`, `MoveLeft`, `MoveRight`, `WordLeft`,
  `WordRight`, `Home`, `End`) with `TextEdit::from_key`, a single decoder for both Alt/Option word
  forms (`Alt+Left`/`Alt+Right` and `Alt+b`/`Alt+f`). Re-exported from `components::dialogs` and
  `components`.
- Added `DialogTextInput::apply(TextEdit) -> bool` (true only on content change) and
  `chars_before_cursor()` for masked rendering; reused the prompt boundary helpers unchanged.
- Converted every reachable filter/search/settings field to `DialogTextInput`:
  command palette, model select, theme list, skill list, sessions-list filter, slash-command popup,
  prompt-stash search, and settings API-key/OAuth/Ollama entry. Each renders the `▏` caret at the
  caret offset and routes the caret keys through `TextEdit`; filters re-filter only on content
  change.
- Fixed the question prompt to accept `Alt+b`/`Alt+f` in addition to `Alt+Left`/`Alt+Right`
  (`app.rs` question block), matching the main prompt.
- Moved prompt-stash delete from bare `d` to `Ctrl+D` so `d` types into the search; footer now reads
  `Enter load  Ctrl+D delete  Esc close`.
- Settings API-key display stays masked and draws the caret at the character offset via
  `chars_before_cursor`; OAuth code and Ollama URL render plain caret-aware lines.
- Out of scope and untouched: the unreachable `ProviderDialog` API-key field (dead UI; never
  opened), and word-deletion/selection/undo.

## Verification

- `cargo fmt -p opencode-tui -- --check` — passes.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace` — passes (only pre-existing warnings).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-tui --all-targets` — no new hard errors;
  only pre-existing workspace/dialog lints.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui -- --test-threads=1` — 319 passed,
  0 failed. New tests cover `TextEdit::from_key` (both Alt forms, rejected commands/control),
  `apply` change reporting, masked character offsets, command-palette mid-query editing/word skip,
  sessions-list filter caret editing, and prompt-stash search accepting `d`.
- Manual TUI verification (`ort-build` + `ort`) is left to the owner on the committed branch per the
  branch-handoff workflow; the branch is not yet built into a running TUI in this session.

## Branch

- `refactor/REFACTOR-003-alt-word-skipping`
- Worktree: `/Users/cchrisleepyles/worktrees/opencode-modded-rust/refactor-003`

## Completion

- Merged into `development` via merge commit `371c4bd` (branch `refactor/REFACTOR-003-alt-word-skipping`).
- Verification on the branch: `cargo fmt --check`, workspace `cargo check`, `cargo clippy` (no new hard errors), and `cargo test -p opencode-tui` (319 passed).
- Remaining gate: owner manual TUI QA on `development` (Alt/Option word skip in the question custom answer, all filter/search fields, and settings inputs). Card stays in `qa` until that is recorded.
