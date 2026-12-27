---
id: "H-039"
title: "Prompt paste-delete and CLI attachment-display fixes - Handoff"
status: "complete"
created: "2026-12-26"
updated: "2026-12-26"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["TUI-005", "CLI-022"]
---

# Prompt paste-delete and CLI attachment-display fixes - Handoff

## Objective

Fix two operator-reported defects:

1. `TUI-005` - a `[Pasted ~N lines]` placeholder must be deleted as one unit.
   One Backspace/Delete removes the whole placeholder (and its hidden snippet),
   matching vanilla's virtual-text behavior. Today it leaves `[Pasted ~3 lines`.
2. `CLI-022` - `opencode task view` (and the `task send` follow-up transcript)
   must not print appended file contents. It must show only the typed prompt plus
   a compact filename/MIME indicator; the file body must still reach the model.

Both are independent, single-card fixes. Neither is a redesign.

## Owner intent (2026-12-26)

- Bug 1: "one delete button press should delete that entire string, which
  deletes the snippet. Just like opencode vanilla behavior."
- Bug 2: "Nothing should display, only the filename and a nice little
  indicator ... the whole file contents are still included." Reportedly still
  present in the CLI despite the TUI fix (`TUI-004`).
- Land both soon; the operator is actively hitting them.

## Execution order

They touch different crates and can be done in either order. Recommended:

1. **TUI-005** - `crates/opencode-tui/src/components/prompt.rs`.
2. **CLI-022** - `crates/opencode-cli/src/main.rs`.

One card = one branch = one PR into `development`, merged as soon as locally
verified. QA runs on the merged `development` build, never on a PR branch. Never
merge to `main` in this handoff.

## Card TUI-005 - paste placeholder atomic delete

### Root cause

- `prompt.rs:636-660`: Backspace/Delete compute a one-character range and call
  `shift_pasted_segments(range_start, removed_len, 0)`.
- `prompt.rs:1160-1177`: `shift_pasted_segments` drops a placeholder whose range
  is overlapped, but does not expand the edit. The visible placeholder text
  loses only the single character, so a partial `[Pasted ~...` token remains and
  the hidden snippet is lost.
- `prompt.rs:3569-3577`: `deleting_into_paste_placeholder_drops_its_content`
  asserts the broken output and must be replaced.

### Implementation map

- `crates/opencode-tui/src/components/prompt.rs`
  - Add a helper that expands a deletion range to the full `start..end` of any
    `PastedSegment` that is adjacent to or contains the cursor:
    - Backspace when `cursor == segment.end`
    - Delete when `cursor == segment.start`
    - either key when `segment.start < cursor < segment.end`
  - Use it in `Backspace`, `Delete`, and `delete_to_line_start`.
  - Remove the matched segment and shift later segments by the actual removed
    length; put the cursor at the placeholder start for Backspace and keep it
    for Delete.
  - Replace the regression test with:
    - Backspace at end removes the whole placeholder, `take_input()` is empty;
    - Delete at start removes the whole placeholder;
    - delete while the cursor is inside removes the whole placeholder;
    - typed text before/after the placeholder survives a single delete.
- Keep `expand_pasted_segments`, `paste_text`, `take_input`, history/stash, and
  the placeholder render untouched.

### Constraints

- No partial placeholder may survive any delete.
- Do not change paste thresholds, styling, or expansion-on-submit (`TUI-002`).
- Do not regress `BUG-059` normalization or `TUI-004` popup/attachment styling.
- Atomic Left/Right cursor movement is a possible follow-up, not in scope.

## Card CLI-022 - CLI attachment display

### Root cause

- `main.rs:2204-2211`: `RemoteMessagePart` has only `type`, `text`,
  `tool_call`; it lacks `synthetic`, `ignored`, and `file`.
- `main.rs:3920-3943`: `task_message_text` joins every `part.text`, including
  the synthetic `Called the Read tool ...` header, the file body, and the
  instruction `<system-reminder>`; `print_task_messages` prints it as `USER:`.
- `main.rs:3982-3984`: `task send` follows idle -> `print_task_messages`, same
  defect.
- The server already exposes `synthetic`/`ignored`/`file`
  (`routes.rs:1065-1087,1128-1186`); the TUI filters/renders correctly
  (`app.rs:7362-7387`, `session_message.rs:66-75,505-516`).

### Implementation map

- `crates/opencode-cli/src/main.rs`
  - Extend `RemoteMessagePart` with `#[serde(default)] synthetic`,
    `ignored`, and `file` (new `RemoteFileInfo { filename, mime }`).
  - `task_message_text`: skip synthetic/ignored text; keep ordinary text; append
    one compact indicator per file part (e.g. `[TEXT] README.md` / `[file:
    README.md]`), never the body.
  - Leave `task view --json` untouched (raw payload).
  - Optionally make `print_remote_replies` skip synthetic assistant text.
  - Add unit tests for `task_message_text`: synthetic header/body/reminder
    dropped; typed text kept; file part rendered as an indicator.
- References: `crates/opencode-session/src/prompt.rs:889-1009` (what is
  injected), `CLI-012` (`-f` path), `TUI-004` (TUI parity).

### Constraints

- The model must still receive the file contents; only the human printer
  filters.
- `--json` output shape is unchanged.
- No change to attachment delivery or target resolution.

## Verification and evidence

For each card:

- `cargo fmt --all`; targeted `cargo check`, `cargo clippy` (`--lib --tests`),
  and targeted `cargo test` per the card.
- TUI-005: `env -u OPENSSL_DIR SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p
  opencode-tui --lib`.
- CLI-022: `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-cli`.
- Manual QA on merged `development`:
  - `ort-build` + `ort`: paste >= 3 lines; Backspace once removes the whole
    placeholder; Delete from the left and cursor-inside also remove it; typed
    neighbors survive.
  - `opencode task new -f ./README.md ...` then `opencode task view`: prompt +
    filename indicator only; `--json` unchanged.
- Record the PR link, merge commit, commands, and observed output on each card;
  move each to `qa` after merge (awaiting owner testing) unless a QA report is
  recorded.

## Board and git workflow

- Confirm the current default branch (`development`) before branching.
- Branch per card from `development`; PR into `development`; merge when local
  verification passes; delete the branch; return to synced `development`.
- Update each card with Dev Notes, PR link, merge commit, and evidence before
  moving it to `qa`.
- Keep `TUI-002`, `BUG-059`, `TUI-004`, `CLI-012`, and `START-036` as related
  references; do not reopen them.

## Stop conditions

- If the CLI defect turns out to be in the TUI/server instead of
  `task_message_text`, stop and re-scope the card with evidence rather than
  guess-fixing.
- If atomic deletion requires reworking the `PastedSegment` model across the
  prompt editor, stop, keep the minimal expand-range fix, and file a follow-up
  for the larger model.
- Do not change `--json` output or server-side attachment injection.

## Related

- `TUI-005` Paste placeholder atomic delete (`todo`)
- `CLI-022` CLI task view attachment display (`todo`)
- `TUI-002` Paste summary / placeholder introduction
- `BUG-059` Paste normalization
- `TUI-004` Attachment/mention parity and TUI synthetic filtering
- `CLI-012` CLI task file attachments
- `START-036` File/image attachment delivery to the provider

## Completion (2026-12-26)

Both implementation cards are merged to `development` and moved to `qa`.

- `TUI-005` - PR #331, merge commit `dbe4638`.
  `Prompt::expand_pasted_delete_span` expands Backspace/Delete/line-delete over
  a `[Pasted ~N lines]` placeholder; tests cover both directions, cursor-inside,
  and typed neighbors. `cargo test -p opencode-tui --lib` 368 passed; CI green.
- `CLI-022` - PR #330, merge commit `c187d0e`.
  `RemoteMessagePart` now carries `synthetic`/`ignored`/`file`; the human
  transcript prints the typed prompt plus `[MIME] filename`, never the file
  body. `cargo test -p opencode-cli` 62 passed; CI green.
- `H-039` status set to `complete`; no code work remains from this handoff.
- Agent-driven integrated QA passed on the merged build (`2d397e3`):
  - TUI-005: bracketed paste rendered `[Pasted ~3 lines]`; one `BSpace` removed
    the whole placeholder in a real tmux pty.
  - CLI-022: `task view` on a message with a `file` part printed the prompt +
    `[PLAIN] README.md` only; `--json` retained the raw synthetic parts.
- Both cards moved to `done`. Permanent harness coverage is filed as `QA-006`.
- Operational note: `ort` on this host resolves the installed artifact under
  `~/.local/share/ort/bin/current`; it picks up the fix only after a dev build
  (`ort-build`) or a deployed release.
