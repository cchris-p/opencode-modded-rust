---
id: "FEAT-090"
title: "Add two-level memory pressure warnings and a graceful server-crash resume prompt"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "invariants/future-proofing.md"
status: "done"
created: "2026-12-07"
updated: "2026-12-27"
---

# Add two-level memory pressure warnings and a graceful server-crash resume prompt

## Summary

Make memory pressure visible before it kills an ORT session, and make an actual
server loss recoverable with an exact, copy-pasteable resume command instead of
the less reliable `--continue` heuristic.

- New `opencode-tui` memory monitor samples system memory (Linux `/proc/meminfo`,
  macOS best effort) at a bounded interval and exposes a two-level state:
  `Warning` and `Critical`.
- A persistent, non-blocking banner appears above the prompt while pressure is
  `Warning` (yellow) or `Critical` (red). The banner states free memory and tells
  the user to wrap up / finish now, matching the "fuel light" model: there is
  headroom between the warning and true exhaustion.
- Thresholds are memory-bound (defaults: warn at 2 GiB available, critical at
  512 MiB) and overridable with `OPENCODE_MEMORY_WARNING_MB` /
  `OPENCODE_MEMORY_CRITICAL_MB`; `OPENCODE_MEMORY_WATCH=0` disables it.
- The TUI event listener now detects a server that has stopped answering and
  exits gracefully with `TuiExit::ServerLost`, printing the exact
  `ort --session <id>` command (falling back to `--continue` only when no session
  id is known).
- The active session id is recorded for the whole run, so a crash path can still
  name the session even when the user had navigated back to Home.

## Intake

- Source: owner request (2026-12-07).
- Severity: `P2` (reliability; a lost session is recoverable from disk but the
  `--continue` path does not always land on the same session).
- Product: `opencode-modded-rust` (TUI client + local server lifecycle).

## Reproduction

1. Run `ort` in a workspace and start a long turn.
2. Drive host memory low (another GPU/transcription job, a big build, etc.).
3. Before: no warning appears; the local server is OOM-killed and the TUI sits on
   a dead server, then must be exited manually with no reliable resume hint.
4. After: a yellow banner appears while there is still headroom, then a red
   banner when the session is at risk; if the server dies, the TUI restores the
   terminal and prints `ort --session <id>`.

## Acceptance

- [x] `Warning` banner appears while available memory is below the warning bound
      and disappears once it recovers (with hysteresis, no flapping/spam).
- [x] `Critical` banner appears below the critical bound and is visually distinct.
- [x] Server loss after a successful connection is detected within a few seconds
      and the TUI exits gracefully rather than appearing frozen.
- [x] The exit message prints the exact `ort --session <id>` (or
      `opencode-modded-rust --session <id>`) command.
- [x] Monitor is disabled cleanly on unsupported platforms or by env opt-out.
- [x] Unit tests cover `/proc/meminfo` parsing and threshold classification.

## Notes

- Memory thresholds are advisory only; the monitor never kills a session.

## Implementation

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/236
- `crates/opencode-tui/src/memory.rs` — sampling (`/proc/meminfo` on Linux,
  best-effort `vm_stat` on macOS), threshold classification with hysteresis, env
  overrides, unit tests.
- `crates/opencode-tui/src/components/memory_banner.rs` — persistent
  warning/critical banner rendered above the prompt.
- `crates/opencode-tui/src/app/app.rs` — monitor sampled on tick; banner drawn in
  `draw`; `CustomEvent::ServerLost` exits via `TuiExit::ServerLost`; last active
  session id retained for crash paths.
- `crates/opencode-cli/src/main.rs` — `ServerLost` arm stops a hung child and
  prints the exact resume command; resume hint also printed on TUI error/panic;
  `--session <id>` is preferred over `--continue`.
- `README.md`, `docs/opencode-tui.md` — documented the banner, env vars, and
  recovery behavior.

## Verification

- `cargo fmt --all --check` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui -p opencode-cli` —
  clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui` — 285 passed, including
  new memory parse/classify/hysteresis and banner tests.

## Merge

- PR #236 merged into `development` as `973157b` (2026-12-07).
- Remaining gate: owner QA of the warning/critical banner and the server-loss
  resume message; not promoted to `done`.

## Related follow-up — 2026-12-16

- `FEAT-101` (`Paginate long-session transcript loading with bounded server and
  TUI history memory`) is the permanent working-set reduction for long
  sessions; this card remains the advisory pressure-warning and server-lost
  resume surface, which `FEAT-101` (done) preserves and reduces the need to hit.
- Hard per-session memory cap and host-OOM containment remain `BUG-103` (done;
  systemd scope + RLIMIT_AS fallback, standards `OPS-007` bound wiring landed).

## Owner QA — 2026-12-27

- Owner confirmed the low-memory warning works well on a live run, satisfying
  the remaining owner-QA gate; moved `qa` → `done`.
- Follow-up filed as `BUG-145`: on a WSL host the whole WSL VM/OS shut down when
  the memory limit was reached instead of only the ORT session terminating. The
  advisory monitor here never terminates or limits a session; containment and
  host-level attribution are recorded on `BUG-145`.