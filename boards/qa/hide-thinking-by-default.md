---
id: "FEAT-089"
title: "Hide reasoning/thinking blocks by default"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "docs/opencode-tui.md"
status: "qa"
created: "2026-12-06"
updated: "2026-12-06"
---

# Hide reasoning/thinking blocks by default

## Summary

Reasoning/thinking content is currently shown by default. The owner wants it
hidden by default so a fresh install or a machine with no explicit preference
renders the answer and tool activity without the reasoning stream. `/thinking`
and the `tui.thinking` config key should still be able to reveal it.

## Reported behavior

Owner request (2026-12-06):

> thinking should be hidden by default.

## Current behavior and evidence

- The visibility flag is seeded with a hardcoded built-in default of `true`:
  `crates/opencode-tui/src/context/app_context.rs:228-233`
  (`seed_bool(&ui_kv, "thinking_visibility", tui.and_then(|t| t.thinking), true)`).
- Startup precedence is already defined as persisted `kv.json` value >
  `opencode.json` `tui.thinking` > built-in default
  (`docs/opencode-tui.md:41-43`).
- When `show_thinking` is `false`, reasoning parts are omitted entirely; when
  `true`, the reasoning content is rendered and each block can be collapsed to
  the `▶ Thinking (N lines)` header
  (`crates/opencode-tui/src/components/session.rs:1566-1645`,
  `crates/opencode-tui/src/components/session_text.rs:93-120`).
- The config default is documented as `thinking` = `true`
  (`docs/opencode-config.md:32`), and `docs/opencode-tui.md:45` says `/thinking`
  surfaces live reasoning by default.
- The codebase already has a precedent constant for a hidden-by-default toggle:
  `DEFAULT_TIPS_HIDDEN: bool = true`
  (`crates/opencode-tui/src/context/app_context.rs:14`).

## Required change

- Change the built-in thinking-visibility default to hidden, preferably through
  a named constant (for example `DEFAULT_THINKING_VISIBLE: bool = false`) used at
  the `seed_bool` call site, matching the `DEFAULT_TIPS_HIDDEN` pattern.
- Default hidden means the current `show_thinking == false` behavior: reasoning
  parts are not rendered at all. If a one-line collapsed `▶ Thinking (N lines)`
  indicator is wanted while hidden, treat that as a separate follow-up; do not
  silently change the meaning of the off state in this card.
- Preserve the existing precedence so an explicit choice still wins:
  persisted `kv.json` value > `opencode.json` `tui.thinking` > new built-in
  default (`false`).
- Keep `/thinking` and the command-palette/keybind toggles working and
  persisting: turning it on reveals reasoning and stores the override; turning it
  off hides it again.
- Update the docs to match: `docs/opencode-config.md` built-in default table and
  the `/thinking` description in `docs/opencode-tui.md`.

## Non-goals

- Removing the `/thinking` toggle, the `tui.thinking` config key, or the
  persisted kv override (`FEAT-053` owns the configurability surface).
- Changing how reasoning is collapsed once it is shown (`BUG-022` owns collapse
  semantics).
- Changing what the model returns or how reasoning parts are stored.
- Hiding tool calls, tool details, terminal output, or other display toggles.

## Done when

- With no `kv.json` entry and no `tui.thinking` config, a fresh TUI starts with
  reasoning/thinking hidden.
- `/thinking` reveals reasoning for the session, hides it again on the next
  toggle, and the choice persists across restarts.
- Setting `tui.thinking: true` in `opencode.json` still forces reasoning visible
  at startup, and `tui.thinking: false` forces it hidden; a persisted kv value
  still wins over config.
- `docs/opencode-config.md` and `docs/opencode-tui.md` document the new default.
- A unit test asserts the built-in default is hidden and that config/kv
  overrides still take precedence.
- `cargo test -p opencode-tui --lib`, `cargo fmt --all -- --check`, and
  `cargo clippy -p opencode-tui --all-targets` pass.

## Recommended verification

- Run `ort-build`, then `ort` with an isolated HOME/state dir so no prior
  `kv.json` entry exists; confirm no reasoning content appears for a thinking
  model.
- Press the `/thinking` toggle and confirm reasoning appears; restart and confirm
  the stored preference wins.
- In a clean workspace, set `tui.thinking: true` and `tui.thinking: false` in
  `opencode.json` on separate runs and confirm each is honored.
- Confirm the existing display-toggle tests still pass after the default change.

## Related Items

- `FEAT-053` Make TUI display-toggle defaults configurable from opencode.json -
  defines the `tui.thinking` key and precedence this card changes the fallback
  for.
- `FEAT-052` Default home screen tips to hidden - the precedent for changing a
  built-in display default to hidden.
- `FEAT-008` Disable the TUI sidebar by default - another default-hidden surface
  decision.
- `BUG-022` `/thinking` toggle shows a line count instead of the actual reasoning
  in real time - owns how a shown reasoning block collapses.
## Dev Notes - 2026-12-06

- Added `DEFAULT_THINKING_VISIBLE: bool = false` in
  `crates/opencode-tui/src/context/app_context.rs`, next to the existing
  `DEFAULT_TIPS_HIDDEN` constant, and used it as the built-in fallback for the
  `thinking_visibility` seed. Persisted `kv.json` and `tui.thinking` config still
  take precedence.
- Added `thinking_defaults_to_hidden_when_unset` and asserted the hidden default
  in `builtin_defaults_apply_when_kv_and_config_are_absent`.
- Updated `docs/opencode-config.md` (built-in `thinking` default now `false`) and
  `docs/opencode-tui.md` (reasoning hidden by default; `/thinking` reveals it).
- Verification: `cargo test -p opencode-tui --lib -- --test-threads=1` -> 277
  passed; `cargo fmt --all -- --check` clean; `cargo clippy -p opencode-tui
  --all-targets` adds no new warning (the remaining constant-assert warning is
  the pre-existing `DEFAULT_TIPS_HIDDEN` assertion).
- Default hidden uses the existing `show_thinking == false` behavior: reasoning
  parts are not rendered. A collapsed `▶ Thinking (N lines)` indicator while
  hidden is left as a separate follow-up per the card.

## QA Report - 2026-12-06 (agent-run)

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/233 (base
  `development`, branch `feat/FEAT-089-hide-thinking-default`, implementation
  commit `b4dad68`).
- Built `target/debug/opencode-modded-rust` from the branch (with
  `SCOPEMUX_CORE_DIR=/Users/cchrisleepyles/apps/scopemux-core`).
- Added `scripts/qa/ort-qa-tui-thinking.sh` and registered
  `scripts/qa/ort-qa.sh tui-thinking-hidden`. It drives the real TUI in tmux on
  an isolated HOME/DB against the deterministic `reasoning_stream` mock and
  asserts: no reasoning text on a fresh launch, no `thinking_visibility=true` in
  the isolated kv, and `/thinking` persists `thinking_visibility=true`.
- `scripts/qa/ort-qa.sh all` -> **ALL CHECKS PASSED**, including the new
  `tui-thinking-hidden` check and the existing interrupt/pause/settings checks.
- Fixed a QA-harness portability gap found while running on macOS:
  `scripts/qa/ort-qa-lib.sh` now mirrors the isolated global config into
  `~/Library/Application Support/opencode` because `dirs::config_dir()` ignores
  `XDG_CONFIG_HOME` on macOS. Without this the mock provider was never loaded and
  every check returned 502.
- Unit/static: `cargo test -p opencode-tui --lib -- --test-threads=1` -> 277
  passed; `cargo fmt --all -- --check` clean; `cargo clippy -p opencode-tui
  --all-targets` adds no new warning.
- Residual: the mock reasoning stream does not currently drive a renderable
  reasoning part through the live TUI, so the integrated check proves the hidden
  default plus the persisted `/thinking` toggle rather than rendering the
  reasoning body. The seeded value and `/thinking` persistence are deterministic;
  the body rendering remains covered by the TUI unit tests and `BUG-022`.

## Merge - 2026-12-06

- PR https://github.com/cchris-p/opencode-modded-rust/pull/233 merged into
  `development` as `54f933b` (`Merge pull request #233`).
- Remote and local `feat/FEAT-089-hide-thinking-default` branches deleted; the
  main checkout is back on a synced `development`.
- Card remains in `qa` per the repo convention for merged items awaiting owner
  confirmation; the agent-run QA report above is recorded.
