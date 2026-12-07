---
id: "BUG-089"
title: "Ctrl+C in the prompt copies a stale click selection instead of clearing the prompt"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-07"
updated: "2026-12-07"
---

# Ctrl+C in the prompt does not clear when nothing is really selected

## Intake

- Source: owner report
- Severity: P2 — Ctrl+C fails to clear the prompt when a zero-length click
  selection exists; workaround is to clear the prompt manually.
- Product: `opencode-modded-rust` (ORT)

## Summary

In the TUI, `Ctrl+C` in the prompt is meant to clear the prompt input field when
nothing is selected. A plain left click anywhere (including in the prompt box)
calls `Selection::start`, which sets the anchor and cursor to the same cell, so
`Selection::is_active()` returns `true` even though zero cells were actually
dragged.

The `Ctrl+C` handler gated the copy on `self.selection.is_active()`. With a stale
one-cell click selection present, it entered the copy path (`copy_selection`)
instead of clearing the prompt. Because `write_selection_to_clipboard` bails on
empty text, the result was: nothing copied **and** the prompt not cleared. If the
click landed on a non-space glyph, a single stray character was copied instead.

Expected: if nothing is selected, do not copy — just clear the prompt box.

## Reproduction

1. Open a session TUI, type text into the prompt.
2. Single left-click somewhere in the prompt box (no drag).
3. Press `Ctrl+C`.

Pre-fix: the prompt is not cleared (and a single cell may be copied) because the
zero-length click selection is treated as active.

## Root cause

The `Ctrl+C` branch in `crates/opencode-tui/src/app/app.rs` keyed off
`Selection::is_active()`, which reflects "a click happened", not "there is
copyable content". There was no check that the selection actually spans text.

## Fix

- Add `App::selection_text()` that returns `Option<String>`: the selection text
  when the selection exists and is non-whitespace, otherwise `None`.
- Refactor `copy_selection` to use it.
- `Ctrl+C` now copies only when `selection_text()` yields content; otherwise it
  clears the prompt as intended.

## Done when

- `Ctrl+C` with no real selection clears the prompt and copies nothing.
- `Ctrl+C` with a real (dragged or transcript) selection still copies it.
- `cargo check -p opencode-tui`, `cargo fmt`, and `cargo clippy -p opencode-tui`
  pass.

## Evidence

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/234
- Merge: `fb4af8ddd4c4e380b5206b78d7c11a2c7006fa3d` (merged into `development`)
- Branch: `fix/BUG-089-ctrl-c-prompt-clear`
- `cargo check -p opencode-tui` — pass
- `cargo fmt -p opencode-tui` — pass
- `cargo clippy -p opencode-tui --all-targets` — pass (only pre-existing warnings)
- `cargo test -p opencode-tui selection` — 15 passed
- Manual QA pending: confirm Ctrl+C clears prompt after a plain click with no
  drag, and still copies a real dragged/transcript selection.
