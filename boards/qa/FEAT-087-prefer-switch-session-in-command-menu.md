---
id: "FEAT-087"
title: "Prefer the Switch Session command when typing the start of 'session' in the command menu"
priority: "P3"
type: "feature"
area: "FEAT"
spec: ""
status: "qa"
created: "2026-12-06"
updated: "2026-12-06"
---

# Prefer the Switch Session command when typing the start of "session"

## Summary

Typing the first characters of "session" into the command menu does not reliably put
**Switch Session** first. Several commands and the `Session` category match the same
needle, and the fuzzy score ties are broken by command length/alphabetical order, so
the intended action can land below unrelated entries.

This is a preference/polish item, not a defect: nothing is broken, but the common
action should win when the query is an unambiguous prefix of its name.

## Intended behavior

When the command-palette query is a non-empty prefix of `session`, `switch`, or
`switch session` (case-insensitive), **Switch session** ranks first. The same applies
to the slash menu (`/session…` → `/sessions`, which is the Switch Session command).

## Scope

- `crates/opencode-tui/src/components/dialogs/command_palette.rs`
  (`filter_commands`): boost `CommandAction::SwitchSession` to the top when the query
  is a session/switch prefix.
- `crates/opencode-tui/src/components/prompt.rs` (`recompute_suggestions`): give
  `/sessions` the maximum score when the typed slash token is a prefix of
  `session`/`sessions`.
- Non-prefix queries keep the existing fuzzy ordering; only the unambiguous prefix case
  is pinned.

## Verification

- New test `typing_session_prefix_puts_switch_session_first` covers `s`, `se`, `ses`,
  `sess`, `sessi`, `sessio`, `session` and asserts the selected action is
  `SwitchSession`.
- `cargo test -p opencode-tui typing_session_prefix_puts_switch_session_first` passes.
- `cargo test -p opencode-tui` (274 tests) passes; `cargo fmt --all` clean.

## Delivery

- Landed via PR #230 into `development` (rebased cleanly on merged BUG-087).
  Live `ort` confirmation of the ordering is the remaining QA step.

## Release (2026-12-06)

- Shipped in **v0.1.9** (release PR #231, merge `aa30164`).
- Fleet deploy verified at `aa30164` on all active machines (incl. xp-farmer
  after a transient SSH-unreachable retry).
- Remaining gate: live QA on the released build — typing a `session` prefix in
  the slash menu selects Switch Session first.
- Policy (2026-12-06): live/subjective gate on shipped v0.1.9. Per
  `invariants/qa/README.md` (90-day shipped-unverified auto-close), if no defect
  is reported by **2027-03-06**, move to `done` (Fixed) with the ship/deploy
  evidence unless a harness check closes it sooner.
