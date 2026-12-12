---
id: "TUI-004"
title: "Attachment and @-mention autocomplete parity (popup + attachment chip)"
priority: "P2"
type: "feature"
area: "TUI"
spec: "wiki/harness-substrate.md"
predecessors: "TUI-003, FEAT-049"
created: "2026-12-11"
updated: "2026-12-11"
status: "qa"
---

# Attachment and @-mention autocomplete parity (popup + attachment chip)

## Summary

Vanilla OpenCode shows a bordered `@` autocomplete popup above the prompt while
the user types a mention: files, subagents, MCP resources, and reference aliases
are listed, `Up`/`Down` move the highlight, `Tab`/`Enter` select, and `Tab` on a
directory expands it. Selecting a file inserts a real `file` part and styles the
inserted token.

ORT already computes `@` file/agent suggestions
(`crates/opencode-tui/src/components/prompt.rs::recompute_suggestions`) and
styles inserted `@` tokens (`TUI-003`), but the suggestions are **inline-only**:
`Tab`/`Shift+Tab` immediately rewrite the token and there is **no popup**. Plain
`Up`/`Down` drive prompt history/cursor movement instead of the candidate list.
The result is that typing `@` feels like raw text, not a selectable attachment.

## Intake

- Source: owner report (2026-12-11).
- Severity: `P2` (missing parity feature; no data loss).
- Product: `opencode-modded-rust` (TUI prompt input).
- Related: `TUI-002` (paste summary), `TUI-003` (`@file` token styling),
  `FEAT-049` (`@agent` mention routing), `GATE-004` (subagent parity).

## Vanilla reference

`packages/tui/src/component/prompt/autocomplete.tsx` (dev):

- `show("@")` triggers on an `@` mention; the popup is an absolutely positioned,
  bordered scrollbox anchored above the prompt.
- Options: files (`fs.find`), non-primary agents (`@name`), MCP resources, and
  reference aliases. Selected row uses `theme.primary` background.
- Bindings: `prompt.autocomplete.prev`/`next` (arrows), `select` (`Enter`),
  `complete` (`Tab`, expands a directory instead of selecting it), `hide` (`Esc`).
- `insertPart` writes `@text ` and creates an extmark styled `extmark.file`
  (warning, bold) or `extmark.agent` (secondary, bold), plus a real file part.

## Current state (ORT)

- `Prompt::suggestions` / `suggestion_index` are maintained on every edit.
- `@` candidates = agents + fuzzy file index (files get a `+1024` boost).
- `Tab`/`Shift+Tab` call `apply_autocomplete_next/previous`, which move the index
  **and** rewrite the input token in one step.
- No popup widget; `Up`/`Down` reach `Prompt::handle_key` and move the cursor or
  history.

## Scope / deliverables

- Add an `@` autocomplete popup rendered above the prompt (files + agents;
  MCP resources/reference aliases may follow in a separate card).
- `Up`/`Down` move the highlighted candidate without rewriting the input.
- `Enter`/`Tab` accept the highlighted candidate (insert `@value ` and style it).
  `Tab` on a directory appends `/` and keeps the popup open.
- `Esc` dismisses the popup without clearing the prompt; typing re-opens it.
- Popup only shows for the `@` trigger in Home/Session routes while focused.
- Keep `/` behavior and the existing slash popup unchanged.
- Preserve the `@file` attachment token styling and server-side file-part
  resolution.

## Acceptance criteria

- Typing `@` (or `@exp`, `@src/`) shows a popup above the prompt with matching
  candidates and a highlighted first row.
- `Up`/`Down` change the highlighted row and do **not** insert text.
- `Enter`/`Tab` insert the selected `@token ` and the token renders with the
  attachment style; the popup closes.
- `Esc` hides the popup while leaving the draft intact; the next keystroke
  re-evaluates candidates.
- Small/no-match input shows no popup and does not block normal typing.
- `cargo test -p opencode-tui` passes with popup state/render tests.

## Verification

- Unit tests: visibility gating, move-only navigation, accept insertion, dismiss,
  and a `TestBackend` render asserting the popup border/candidate appears above
  the prompt.
- `cargo fmt --all`; `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui`.
- Manual `ort-build` + `ort`: type `@`, arrow through files, `Tab`/`Enter` to
  attach, confirm the token and transcript attachment chip.

## Related Items

- `TUI-003` Style @file references in the prompt input.
- `FEAT-049` Agent-role and `@agent-name` mention parity (subagent candidates).
- `TUI-002` Paste summary in the prompt.
- `GATE-004` Subagent feature parity.

## Implementation

- `crates/opencode-tui/src/components/prompt.rs`:
  - `Prompt::autocomplete_visible` — popup is shown for an `@` token at the
    cursor in Home/Session routes while focused and not dismissed.
  - `Prompt::autocomplete_move` — `Up`/`Down`/`BackTab` move the highlighted
    candidate without rewriting the draft (wraps at both ends).
  - `Prompt::autocomplete_accept` — `Enter`/`Tab` insert the highlighted
    candidate; `apply_selected_suggestion` now always appends the trailing space
    vanilla adds (including at the end of the draft).
  - `Prompt::autocomplete_dismiss` — `Esc` hides the popup without clearing the
    draft; the next edit re-opens it.
  - `Prompt::autocomplete_accept_directory` — `Tab` descends into a directory
    candidate (`@dir/`) instead of selecting it.
  - `Prompt::render_autocomplete` — bordered list above the prompt, primary
    background on the selected row, warning-colored `@` title; skips rendering
    when there is no room above so it never covers the input.
  - `recompute_suggestions` clears the dismissed flag on every edit.
- `crates/opencode-tui/src/app/app.rs`:
  - `Enter` first tries `autocomplete_accept` before submitting the prompt.
  - `Esc` dismisses a visible `@` popup before it can arm a session interrupt.

## Verification

- `cargo fmt --all` applied.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-cli` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib` — 295 passed,
  0 failed (popup visibility/move/accept/dismiss + TestBackend render,
  attachment-metadata/instruction hiding).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session --lib
  create_user_message` — 8 passed (attachment parts marked synthetic, file badge
  retained).
- Full `opencode-session` lib run: 195 passed, 2 failed in
  `instruction::tests::test_find_up_*` — pre-existing macOS-only failures
  (`/var` → `/private/var` canonicalization vs the test's un-normalized
  `TempDir` path), unrelated to this change.
- `cargo clippy -p opencode-tui --lib --tests` — no new warnings from this
  change.
- Manual `ort-build` + `ort` visual smoke on `development` is the remaining gate.

## Attachment chip

The inserted `@file` token is the input attachment chip: `TUI-003` styles it
warning + bold, and the transcript renders a `file` part badge from the
server-side resolution (`session_message.rs::mime_badge`). The popup now inserts
`@path ` so the token is created the same way as a typed mention.

## Attachment-message display (owner report 2026-12-11)

Attaching a file also injects synthetic parts into the user message
(`opencode-session` `add_file_url_part`): a `Called the Read tool with the
following input: ...` header, the file body, and a `<system-reminder>` block with
the applicable `AGENTS.md`. The transcript painted all of them white, so the
metadata looked like typed prompt text and the instruction file body was shown.

- `opencode-session`: those attachment-context parts are now added with
  `add_synthetic_text` (`synthetic: Some(true)`). They still reach the provider
  (`parts_to_content` reads every text part) but are dropped from the transcript
  by the TUI's `map_api_message_part`, which already filters synthetic parts.
  The visible result is the typed prompt text plus the file badge only.
- `render_user_message_with_code` (`components/session_message.rs`) drops the
  read-tool header and instruction `<system-reminder>` block entirely (no muted
  indicator) for messages stored before the synthetic flag existed.
- The model still receives the full attachment body and instruction block in
  context. This matches vanilla: injected, not displayed.
- Follow-up (not in scope): deduplicate instruction injection across messages in
  the prompt loop (currently once per message, not per session).

## PR Link

- PR #255 (https://github.com/cchris-p/opencode-modded-rust/pull/255) —
  `feature/TUI-004-attachment-autocomplete-parity` → `development`.
- Merged into `development` as `39e0fde` (owner-directed "merge/clean").
- Remote and local feature branches deleted; temporary worktree removed; main
  checkout fast-forwarded to the merge commit.
- Remaining gate: post-merge visual `ort-build` + `ort` smoke on `development`
  (agent-driven `TestBackend`/unit QA already passed on the branch).

