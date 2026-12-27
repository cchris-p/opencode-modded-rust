---
id: "CLI-022"
title: "CLI task view prints appended file contents instead of a filename indicator"
priority: "P1"
type: "bug"
area: "CLI"
spec: ""
status: "todo"
created: "2026-12-26"
updated: "2026-12-26"
---

# CLI task view prints appended file contents instead of a filename indicator

## Summary

Attaching a file to a CLI task (`opencode task new|send -f <path>`, `CLI-012`)
injects synthetic context into the user message: a `Called the Read tool with the
following input: ...` header, the full file body, and a `<system-reminder>` block
with applicable `AGENTS.md` instructions. `opencode task view` (and the transcript
`task send` prints when it reaches idle) concatenates **every text part**, so all
of that injected content is printed to the terminal alongside the typed prompt.

The TUI was already fixed (`TUI-004`): it filters synthetic parts and renders a
compact `[MIME] filename` badge. The CLI still shows the raw file contents.

Reported by the operator 2026-12-26:

> "Appended files contents display with the input prompt. Nothing should display,
> only the filename and a nice little indicator ... the whole file contents are
> still included. It still exists in CLI, I thought we fixed it."

## Reproduction

1. `opencode task new -f ./README.md --server <local-url> "Summarize this file"`
   (or `task send -f ...`).
2. `opencode task view --session <id>` (or watch the follow-up transcript after
   `task send`).
3. Observe a `USER:` block containing the typed prompt, then the
   `Called the Read tool ...` header, the entire file body, and the instruction
   `<system-reminder>` text.

Expected: `USER:` shows the typed prompt plus a single filename/MIME indicator
(e.g. `[TEXT] README.md` / `[file: README.md]`) and nothing else. The file body
must still reach the model (it already does) but must not be printed.

## Root cause

All paths in `crates/opencode-cli/src/main.rs`.

- `RemoteMessagePart` (`:2204-2211`) only deserializes `type`, `text`, and
  `tool_call`; it has no `synthetic`, `ignored`, or `file` fields.
- `task_message_text` (`:3920-3927`) joins `part.text` for **all** parts, so the
  synthetic `Called the Read tool ...` header, file body, and instruction
  `<system-reminder>` are included.
- `print_task_messages` (`:3929-3943`) prints that joined text as the `USER:`
  block; `follow_task_until_idle` (`:3982-3984`) calls it after `task send`.
- File parts (`PartType::File` -> JSON `{ "type": "file", "file": { url,
  filename, mime } }`, serialized server-side in
  `crates/opencode-server/src/routes.rs:1065-1087,1128-1186`) are silently
  ignored because the CLI struct has no `file` field.

The server API already exposes `synthetic` and `ignored` on text parts
(`routes.rs:1074-1077`) and the TUI filters them (`app.rs:7362-7387`) and renders
the file badge (`session_message.rs:66-75,505-516`). The CLI lags.

## Fix direction

- Extend `RemoteMessagePart` with:
  - `#[serde(default)] synthetic: Option<bool>`
  - `#[serde(default)] ignored: Option<bool>`
  - `#[serde(default)] file: Option<RemoteFileInfo>` where `RemoteFileInfo` has
    `filename: String` and `mime: String`.
- Rewrite `task_message_text` to:
  - skip text parts where `synthetic == Some(true)` or `ignored == Some(true)`;
  - keep ordinary (non-synthetic) text parts (the typed prompt);
  - append one indicator per `file` part, e.g. `format!("[{}] {}", mime_badge,
    filename)` or `[file: filename]`, matching the TUI's badge shape.
  - never emit the read-tool header, file body, or instruction reminder.
- Keep `--json` behavior unchanged: `task view --json` still serializes the
  fetched messages verbatim; only the human-readable printer filters.
- Optional hardening: have `print_remote_replies` skip synthetic assistant text
  too (it already prints only assistant `text` parts, `:2357-2393`).

## Scope

- Human-readable CLI transcript rendering for `task view` and the `task send`
  follow-up print.
- Unit tests for `task_message_text` with synthetic text + a file part.

## Non-goals

- Changing what is sent to or stored on the server (synthetic parts still reach
  the provider).
- `--json` output shape (must stay the raw API payload).
- The TUI transcript (already fixed under `TUI-004`).
- Reworking file attachment delivery (`CLI-012`, `START-036`).

## Done when

- `opencode task view` on a message with a `-f` attachment prints the typed
  prompt plus a filename/MIME indicator only.
- No `Called the Read tool`, file body, or `Instructions from:` /
  `<system-reminder>` text appears in the human-readable CLI output.
- `task send`'s post-idle transcript obeys the same rule.
- `task view --json` is unchanged.
- `cargo test -p opencode-cli` passes with new `task_message_text` tests.

## Recommended verification

- `cargo fmt --all`; `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-cli`.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-cli`.
- Manual: `opencode task new -f ./README.md --server <local-url> "Summarize this
  file"` then `opencode task view --session <id>`; confirm prompt + indicator
  only and that `--json` still contains the full parts.

## Evidence

- `crates/opencode-cli/src/main.rs:2204-2211` `RemoteMessagePart` lacks
  synthetic/file/ignored.
- `crates/opencode-cli/src/main.rs:3920-3943` `task_message_text` /
  `print_task_messages` join all text.
- `crates/opencode-session/src/prompt.rs:889-1009` attachment injection:
  `add_synthetic_text("Called the Read tool ...")`, file body, and
  `inject_instruction_prompt`.
- `crates/opencode-server/src/routes.rs:1074-1077,1128-1186` API already carries
  `synthetic`, `ignored`, and `file`.
- `crates/opencode-tui/src/app/app.rs:7362-7387` TUI filters synthetic/ignored.
- `crates/opencode-tui/src/components/session_message.rs:66-75,505-516` TUI file
  badge.

## Related Items

- `CLI-012` Add file attachments to CLI task commands - created the `-f` path.
- `TUI-004` Attachment/mention autocomplete parity - fixed the TUI transcript
  (synthetic filtering + file badge); this is the CLI counterpart.
- `START-036` Image/file attachments dropped in the prompt loop - attachment
  delivery to the provider.
