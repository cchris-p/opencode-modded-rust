---
id: "FEAT-009"
title: "Clone sidebar visibility handling from OpenCode to replace the hardcoded default"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "todo"
created: "2026-09-09"
---

# Clone sidebar visibility handling from OpenCode to replace the hardcoded default

## Summary

Follow-up to the hardcoded sidebar default-off change (`FEAT-008`): clone the sidebar-visibility behavior from OpenCode so sidebar state is configurable and driven the way OpenCode does it, instead of a hardcoded startup value.

## Why this exists

`FEAT-008` hardcodes the sidebar off to satisfy the narrow daily-driver default. A hardcode is not the durable mechanism: OpenCode already defines a sidebar-visibility model (config/state-driven modes plus a toggle) that this product should mirror so behavior and config shape stay aligned with OpenCode rather than diverging.

## Scope

- Use the reference OpenCode implementation as the behavioral source for comparison and cloning, following the frozen reference line in `$HOME/repos/opencode-modded`.
- Port/align the reference sidebar-visibility semantics into this Rust TUI, including:
  - a default-off or user-controllable sidebar state consistent with `FEAT-008`'s intent and with OpenCode's model;
  - the explicit show/hide modes this codebase already sketches (`SidebarMode` Auto/Show/Hide);
  - the session toggle (`sidebar_toggle` keybind) behaving like the reference toggle;
  - persistence of the user's chosen sidebar state across sessions using the existing `ui_kv` path used by `show_header`/`show_scrollbar`.
- Wire the existing `tui.sidebar` config option (or the reference-shaped equivalent) to the runtime sidebar state so the config surface is real rather than dead.
- Document the cloned behavior in this repo's own docs/invariants where the written contract is incomplete.

## Non-goals

- Rebuilding the whole layout for sidebar content.
- General broad OpenCode parity beyond sidebar visibility (deferred by `START-008`).

## Done when

- The sidebar default and toggle behavior match the reference OpenCode semantics while preserving the `FEAT-008` default-off goal.
- Sidebar visibility state selected by the user survives across sessions through the existing persistence path.
- `tui.sidebar` (or the cloned config shape) actually controls the startup sidebar state.
- Evidence (tests or focused verification) covers default startup state, toggling, and persistence.

## Recommended verification

- `cargo test -p opencode-tui` and `cargo check -p opencode-tui`.
- Launch via `ort-build`/`ort`: confirm startup state, Ctrl+S toggle, and that a chosen state persists into a new session.
- Diff the resulting Rust behavior against the reference OpenCode sidebar-visibility code path named in this card.

## Related Items

- `FEAT-008` Disable the TUI sidebar by default
- `START-008` Full parity deferred

## Notes

- This card should not start until `FEAT-008` ships; it exists to convert the interim hardcode into the OpenCode-cloned mechanism.
- If the "vanilla" OpenCode semantics differ from the frozen reference line, resolve in favor of the frozen reference line for this repo unless a board item explicitly updates it.
