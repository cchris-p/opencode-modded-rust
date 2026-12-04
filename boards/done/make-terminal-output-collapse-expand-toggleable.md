---
id: "FEAT-086"
title: "Make terminal output collapse/expansion a toggleable ability"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "done"
created: "2026-12-04"
updated: "2026-12-04"
---

# Make terminal output collapse/expansion a toggleable ability

## Summary

User-reported parity request with opencode vanilla: the terminal (`bash`/`shell`) output
collapse + expansion should be a toggleable display ability. When the toggle is **on**, terminal
blocks allow expansion and render the captured output below the command row and its running/loading
indicator. When the toggle is **off**, the transcript shows only the command row plus the
running/loading indicator (current reduced behavior), with no output body and no expand affordance.

## Why this exists

The TUI already renders bash/shell output beneath the command and lets a user click to expand it
(`FEAT-030`, `FEAT-056`), but that behavior is unconditional. There is no way to opt into the
minimal `command + loading indicator` view for users who want a quieter transcript and only care
that a command ran, not what it printed. opencode vanilla exposes terminal output collapse/expansion
as a toggleable ability; this item brings the same choice to the Rust TUI instead of forcing one
fixed presentation.

## Current behavior and evidence

- Bash/shell rendering is an unconditional terminal block. `render_tool_call`
  (`crates/opencode-tui/src/components/session_tool.rs:376`) dispatches bash/shell to
  `render_bash_block` (`session_tool.rs:431`, `:712`), which always paints the `$ ` command row,
  an inset `│ ` output region, and a running/exit status line.
- Output is shown whenever `show_tool_details` is on. `render_bash_block` gates the output body and
  the `▸ N more lines — click to expand` affordance on `show_tool_details`
  (`session_tool.rs:712-873`; output body and `collapsible` at `:770-868`).
- Expansion is per-call and always available for collapsible output. State lives in
  `expanded_tool_calls` (`crates/opencode-tui/src/components/session.rs:100`), hit regions in
  `ToolToggleHit`/`tool_toggle_hits` (`session.rs:41`, `:101`), collected in the render loop
  (`session.rs:840`, `:901`, `:925`) and toggled by `handle_click` (`session.rs:963-990`).
- A completed call with `show_tool_details` off currently renders an empty block, not the command
  row: `render_tool_call` returns an empty `ToolCallRender` at
  (`session_tool.rs:420-426`) before reaching `render_bash_block`.
- The closest existing control is the global `show_tool_details` display toggle
  (`crates/opencode-tui/src/context/app_context.rs:140`, seeded at `:237`, `toggle_tool_details` at
  `:353`; config `TuiConfig.tool_details` at `crates/opencode-config/src/schema.rs:348` and keybind
  `tool_details` at `schema.rs:224`). It hides all tool detail globally and does not preserve the
  command row for completed calls.
- Display toggles already share a consistent plumbing pattern: `CommandAction` variants
  (`crates/opencode-tui/src/command.rs:77-87`), slash-command registrations
  (`command.rs:396-535`), dispatch (`crates/opencode-tui/src/app/app.rs:2246-2259`), keybind
  matching (`app.rs:786-795`), palette entries + dynamic labels
  (`crates/opencode-tui/src/components/dialogs/command_palette.rs:141`, `:358-370`), and
  `TuiConfig` startup defaults seeded through `AppContext::from_ui_kv`
  (`app_context.rs:174-252`).

## Proposed toggle semantics

- **Toggle ON** (expanded-output mode): render the terminal block as it does today when details are
  visible — `$ ` command row(s), the running/loading indicator while active, an inset output region,
  the exit/failed status line, and the `▸ N more lines — click to expand` / `▾ click to collapse`
  affordance. Clicking expands to full captured output.
- **Toggle OFF** (reduced mode): render only the `$ ` command row plus the running/loading indicator
  (and the exit/failed status once complete). Suppress the output body and the expand affordance,
  and ignore/degrade any per-call expansion state cleanly.
- The toggle is a display setting sibling to `/thinking`, `/tool-calls`, and `tool_details`, and
  persists like them (config startup default with persisted `kv.json` override).

## Scope

- Add a persisted terminal-output display flag on `AppContext` (mirror `show_tool_details`:
  `app_context.rs:140`, `:237`, `:353`), with a proposed ui key `terminal_output_visibility` and
  config key `TuiConfig.terminal_output` (`crates/opencode-config/src/schema.rs:348`).
- Register a slash command and command-palette entry (proposed `/terminal-output`, aliases
  `/output`, `/toggle-output`; category `Display`/`View`), with a dynamic "Show/Hide terminal
  output" title, following `command.rs:396-535` and `command_palette.rs:141`, `:358-370`.
- Add an optional `terminal_output` keybind in the keybind schema and wire it in the key handler
  (`app.rs:786-795`), unbound by default.
- Thread the flag into `render_tool_call`/`render_bash_block` (`session_tool.rs:376`, `:712`) so the
  OFF mode paints the command row + status only, and ON mode paints output + `collapsible`.
- Ensure completed bash blocks still render the command row in OFF mode (do not reuse the
  `Completed && !show_tool_details → empty` early return at `session_tool.rs:420-426` for this
  flag; the reduced mode keeps the command row).
- Keep `show_tool_details` and `FEAT-028` tool-run compaction independent; document the interaction
  between `terminal_output`, `show_tool_details`, and per-call expansion.
- Keep `FEAT-030`/`FEAT-056` behavior intact when the new toggle is ON.

## Non-goals

- PTY allocation, live output streaming, ANSI/SGR parsing, or a real scrollable terminal.
- Changing how bash commands are executed, sandboxed, or permissioned.
- Replacing `show_tool_details`, `FEAT-028` run compaction, or the per-call expansion state model.
- Changing non-bash tool rendering or the message/part model.
- Server-side/storage changes; this is render-time + config/state.

## Done when

- A `terminal-output` display toggle exists in the slash commands, command palette, and optional
  keybind, and persists across TUI restarts.
- With it ON, bash/shell blocks show the command row, running/loading indicator, output body, exit
  status, and a working click-to-expand/collapse affordance (full output on expand).
- With it OFF, bash/shell blocks show only the command row plus the running/loading indicator (and
  the exit/failed status once complete); no output body or expand affordance is rendered, including
  for completed calls.
- Toggling OFF while a call is expanded degrades cleanly (no stale hit region toggling the wrong
  block) and toggling back ON restores the expandable view.
- `terminal_output` does not break `show_tool_details` or `FEAT-028` run compaction, and vice versa.
- `cargo check -p opencode-tui -p opencode-config` and `cargo test -p opencode-tui -p opencode-config`
  pass, with tests covering ON vs OFF rendering and the persisted/config precedence.

## Recommended verification

- `ort-build`, then `ort`; run a command that produces more than 10 lines of output.
- Toggle ON: confirm output + expand affordance render and clicking expands to full output.
- Toggle OFF: confirm only the `$ command` row and loading/exit status render; confirm a completed
  call still shows the command row and no output/affordance.
- Toggle OFF while a call is expanded, then back ON, and confirm the block and hit regions are
  consistent.
- Repeat with `show_tool_details` on and off, and with `FEAT-028` run compaction on and off, to
  confirm the three controls are independent.
- Restart the TUI and confirm the toggle state persisted; set the config default in a clean
  `opencode.json` with no kv entry and confirm startup honors it.

## Product decisions / open questions

- **Default value.** The request phrases the OFF state as "current behavior", but the shipped
  `FEAT-030`/`FEAT-056` behavior currently renders a preview plus expand affordance. Confirm whether
  the new toggle should default ON (preserve shipped behavior) or OFF (reduced `command + indicator`
  by default, which would change current output visibility). Recommendation: default ON to avoid
  silently hiding output the current build already shows, unless the owner explicitly wants OFF.
- **Name/keys.** Proposed `/terminal-output` + ui key `terminal_output_visibility` + config
  `tui.terminal_output`; settle during refinement.
- **Relationship to `show_tool_details`.** Keep them independent: `terminal_output` controls the
  bash/shell output body + expansion specifically; `show_tool_details` remains the global tool-detail
  switch. Document the effective combination (e.g. `terminal_output` ON but `show_tool_details` OFF
  should still fall back to the reduced/current behavior).

## Related Items

- `FEAT-030` Make terminal tool output expandable on click in the session transcript (implemented the
  per-call expand/collapse this toggle will gate).
- `FEAT-056` Bash command display: render a terminal block with text wrap (implemented
  `render_bash_block`).
- `FEAT-055` Unify and improve tool / script display in the session transcript (unified render path).
- `FEAT-028` Add a hide-tool-calls toggle that compacts runs to a tool-call count (must stay
  independent).
- `FEAT-053` Make TUI display-toggle defaults configurable from opencode.json (the config/precedence
  pattern to reuse).

## Notes

- Relevant files: `crates/opencode-tui/src/components/session_tool.rs`,
  `crates/opencode-tui/src/components/session.rs`,
  `crates/opencode-tui/src/context/app_context.rs`,
  `crates/opencode-tui/src/command.rs`,
  `crates/opencode-tui/src/app/app.rs`,
  `crates/opencode-tui/src/components/dialogs/command_palette.rs`,
  `crates/opencode-config/src/schema.rs`.
- Precedence to follow (per `FEAT-053`): persisted `kv.json` override > config startup default >
  built-in default, seeded in `AppContext::from_ui_kv` (`app_context.rs:174-252`).
- The reduced/OFF mode should reuse the existing `bash_status` running/exit line
  (`session_tool.rs:875-918`) so the loading indicator and exit state are unchanged.
- Do not conflate this with `show_tool_details`: that switch removes all tool detail globally and
  renders completed calls empty; this toggle keeps the command row and only gates the terminal
  output body + expansion.

## Dev Notes - 2026-12-04

- Decisions resolved: default ON (preserves shipped output); name `/terminal-output`
  (+ `/output`, `/toggle-output`), config `tui.terminal_output`, ui key
  `terminal_output_visibility`, optional keybind `terminal_output`.
- Added `terminal_output` to `TuiConfig` and `KeybindsConfig` plus the keybind deep-merge
  (`crates/opencode-config/src/schema.rs`).
- Added `AppContext::show_terminal_output`, seeded with FEAT-053 precedence (kv override > config >
  built-in `true`), and `toggle_terminal_output`.
- Registered `/terminal-output` (Display), a palette entry with dynamic Hide/Show label, and
  keybind dispatch.
- Threaded the flag through `RenderContext` (also hashed into the layout-cache globals) ->
  `render_tool_call_part` -> `render_tool_call` -> `render_bash_block`; the block computes
  `show_body = show_tool_details && show_terminal_output`, so OFF suppresses the output body and
  expand affordance while keeping the `$` command row and the `bash_status` running/exit line.
- `show_tool_details`, FEAT-028 run compaction, and per-call expansion stay independent; the
  existing `Completed && !show_tool_details -> empty` behavior is unchanged.
- Docs: `docs/opencode-config.md` (`terminal_output` row) and `docs/opencode-tui.md` (toggle list +
  reduced-mode note).
- Tests: `terminal_output_off_shows_only_command_and_status`,
  `terminal_output_on_keeps_output_and_expand_affordance`,
  `terminal_output_off_still_shows_running_and_failed_status`,
  `terminal_output_precedence_kv_over_config_over_default`.
- Branch `feature/FEAT-086-terminal-output-toggle`.

## QA - 2026-12-04

- `cargo fmt --all --check` clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace --all-targets` clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-tui -p opencode-config --all-targets`: no
  new warnings (pre-existing workspace warnings only).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui -p opencode-config`: 261 opencode-tui
  tests plus config tests pass, including the four new tests.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test --workspace --exclude opencode-cli -- --test-threads=1`:
  pass.
- CI on PR #219: fmt, check, clippy, test, and native (ubuntu-22.04) all pass.
- Residual: interactive `ort` TUI verification was not performed in this pass; ON/OFF rendering and
  status behavior are covered by unit tests.

### Merge Closeout - 2026-12-04

- PR #219 merged into `development` via merge commit `af831f5fe84ff45da915e8484e8066901e7f4728`.
- Remote feature branch `feature/FEAT-086-terminal-output-toggle` deleted by
  `gh pr merge --delete-branch`; local checkout returned to `development` (up to date with origin).
- Automated QA green; card moved `todo -> done`.
