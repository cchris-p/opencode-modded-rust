---
id: "CLI-019"
title: "Hide unused inherited CLI subcommands from top-level help"
priority: "P4"
type: "chore"
area: "CLI"
spec: ""
status: "qa"
created: "2026-12-25"
---

# Hide unused inherited CLI subcommands from top-level help

## Summary

Hide the inherited `serve`, `web`, `acp`, and `github` top-level CLI subcommands from `--help` output while retaining their runtime behavior and dispatch. Keep the ORT-native `task` command visible.

## Why this exists

These four subcommands are not used in the owner's workflow and add noise to the top-level CLI surface. They predate the fork (inherited from the vanilla OpenCode reference line), so hiding them is preferred over removal. `task` is ORT-native and is the wanted Cline-style headless workflow, so it is explicitly out of scope (`CLI-020`).

## Scope

- Mark `serve`, `web`, `acp`, and `github` as hidden from Clap help in `crates/opencode-cli/src/main.rs` (retain parsing/dispatch/handlers).
- Keep `task` visible and unchanged.
- Keep command functionality intact (no behavior removal).
- Update user-facing CLI docs to distinguish visible commands from hidden-but-supported commands (`README.md`, `docs/opencode-cli.md`), and note the hidden status in the internal CLI surface doc (`wiki/cli-surface.md`).

## Non-goals

- Removing `serve`/`web`/`acp`/`github` implementation code.
- Hiding or changing `task`.
- Changing server/task/session runtime behavior.
- Changing `pr` or other commands.

## Done when

- `opencode-modded-rust --help` no longer lists `serve`, `web`, `acp`, or `github`.
- `task` remains listed in `--help`.
- The four hidden commands still parse and execute their existing handlers.
- Docs reflect the visible/hidden split.

## Verification (2026-12-25)

- `cargo build -p opencode-cli --bin opencode-modded-rust` — passed.
- `opencode-modded-rust --help` — `task` and `pr` visible; `serve`, `web`, `acp`, `github` absent.
- `opencode-modded-rust {serve,web,acp,github} --help` — all exit 0, confirming the hidden commands still parse.
- `cargo test -p opencode-cli` — 60 passed, 0 failed (includes the new help-visibility regression test).
- `cargo fmt --all -- --check` — passed.
- `cargo clippy -p opencode-cli --all-targets` — passed with pre-existing warnings (18), none introduced by this change.

## Implementation evidence

- `crates/opencode-cli/src/main.rs:147,166,179,264` add `hide = true` to `Serve`, `Web`, `Acp`, and `Github`; `Task` at `:142` is unchanged.
- `crates/opencode-cli/src/main.rs` adds `hidden_inherited_commands_are_absent_from_top_level_help`, asserting the four are absent from rendered help and `task` remains present.
- `README.md` visible-command list plus a "Hidden but supported" subsection.
- `docs/opencode-cli.md` visible-command list plus a "Hidden top-level subcommands" subsection; `serve` section marked hidden.
- `wiki/cli-surface.md` notes `serve`/`web`/`acp`/`github` are hidden from `--help` but supported.

## Notes

- Fork-relative provenance (upstream `$HOME/repos/opencode-modded`, Rust root `^e937c3c` "publish", 2026-02-27):
  - `serve` and `web`: introduced upstream 2025-06-24 (`4b26b4385`, "added opencode serve command"); present upstream at the fork date and present in the Rust root commit.
  - `github`: introduced upstream 2025-07-25 (`3a7a2a838`, "wip: github actions"); present at fork date and in the Rust root commit.
  - `acp`: introduced upstream 2025-10-20 (`f3f21194a`, "feat: Add ACP (Agent Client Protocol) support (#2947)"); present at fork date and in the Rust root commit.
  - `task`: no upstream CLI `task` command exists in the upstream history; added here 2026-09-16 by `c11addbb` ("feat(cli): add task target selection"). Kept visible.
- Upstream check at the fork date used commit `f347194e3` (2026-02-28, latest at/just before 2026-02-27).

## Related Items

- `CLI-020` Investigate the ORT-native task command before hiding it (decision: keep `task` visible)
- `CLI-001` Copy Cline-style CLI task send conventions (done)
- `CLI-006` Task status surface (done)
- `CLI-007` Task target selection (done)
- `CLI-012` CLI task file attachments (done)

## Decision

- Owner (2026-12-25): hide `serve`, `web`, `acp`, and `github`; keep `task` visible because it is the wanted Cline-style headless workflow.