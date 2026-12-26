---
id: "PERF-001"
title: "Instrument time-to-interactive-prompt with startup phase timing and a reproducible harness"
priority: "P0"
type: "feature"
area: "PERF"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
created: "2026-12-26"
updated: "2026-12-26"
---

# Instrument time-to-interactive-prompt with startup phase timing and a reproducible harness

## Summary

Add monotonic startup phase timing to the real `ort` launch path and a
repeatable harness that measures **time-to-interactive-prompt** (TTI): launch ->
the prompt input accepts keystrokes and the first submit is accepted. This is
the evidence gate for `BUG-143` and any later startup fix; it is not a latency
fix itself.

Parent program: `BUG-139` (startup TTI umbrella).

## Why this exists

There is no TTI instrumentation today. Verified 2026-12-26:

- `crates/opencode-tui/src/trace.rs` records loop iterations, draws, syncs, key
  counts, and paging counters, but no launch-to-prompt phase timestamps.
- `App::new` has a `BOOTSTRAP_REFRESH_BUDGET` of 4 s
  (`crates/opencode-tui/src/app/app.rs:61`) and the CLI waits for server
  `/health` before starting the TUI
  (`crates/opencode-cli/src/main.rs:1120`, `:1836`), so the slow part is
  invisible without adding timestamps.
- `BUG-090`/`BUG-092` were fixed with ad hoc measurements; there is no standing
  way to detect a TTI regression.

Without this card, `BUG-143` cannot prove a before/after improvement or catch a
regression.

## TTI definition

Record two gates separately:

- `input_ready`: prompt input rendered and accepts keystrokes.
- `send_accepted`: first submitted prompt accepted by the TUI (queued or sent);
  this may be earlier than server readiness once `BUG-143` lands.

TTI for the budget is `input_ready`; `send_accepted` is reported alongside it.

Proposed/accepted target for context (owner accepted the recommendation on
2026-12-26): warm <= 2 s, cold <= 5 s, never slower than vanilla on the same
machine. This card only measures; it does not enforce.

## Scope

1. **In-product startup trace markers.** Emit one bounded startup summary line
   per process with elapsed milliseconds at each phase:
   - CLI: process start, config resolved, orphan reap + port selection done,
     server spawn issued, server `/health` ready, requested session resolved.
   - TUI: TUI start, terminal initialized, `App::new` complete, first draw,
     prompt input ready, first submit accepted.
   - Use a monotonic clock from process start, tag with build/version, host,
     workspace, and whether the server was warm/cold. No prompt text or secrets.
   - Default on (one line per launch is cheap); kill switch
     `OPENCODE_STARTUP_TRACE=0`. Write to the existing TUI trace sink
     (`tui.log`) and the server log, not a new per-frame file.
2. **Server readiness phases (best effort).** Emit a server `STARTUP` line with
   durations for DB open/migrations, provider registry init, plugin host start,
   and listener bind. If a phase cannot be separated without a large refactor,
   record total-to-listener and leave a note; do not fake sub-timings.
3. **Reproducible harness.** Add `scripts/measure-startup-tti.sh`:
   - isolate `HOME`/`XDG_*` like `scripts/qa/ort-qa-lib.sh` so it never touches
     the operator DB/config;
   - run the built binary under a PTY (python3 `pty` or equivalent) so the TUI
     really initializes;
   - wait for the `input_ready` marker in `tui.log`, record wall-clock TTI and
     the phase breakdown;
   - support `--runs N` with p50/p95, `--json`/TSV output, `--workspace DIR`,
     `--continue`, and a `--submit` mode that types/sends a prompt with the
     existing mock provider to measure `send_accepted`;
   - fail loudly when markers are missing (never report a silent zero);
   - require no model/provider network access for the `input_ready` path.
4. **Baseline evidence.** Run the harness on at least one macOS and one Linux
   machine (e.g. `lapis` and `matrillobase1` when available) on the current
   `development` build and record the table on this card (machine, build, warm/
   cold, p50/p95, phase breakdown).

## Files / areas

- `crates/opencode-cli/src/main.rs` — `run_tui`, `prepare_local_tui_server`,
  `wait_for_server_ready`, `resolve_requested_session` timestamps.
- `crates/opencode-tui/src/trace.rs` — startup marker API and bounded emission.
- `crates/opencode-tui/src/app/app.rs` — `App::new`/`run` markers around
  bootstrap, first draw, prompt-ready, submit.
- `crates/opencode-server/src/server.rs` — best-effort init phase durations.
- `scripts/measure-startup-tti.sh` — new harness; reuse `scripts/qa/` helpers
  where possible.
- `scripts/qa/ort-qa-lib.sh` — patterns for isolated HOME/XDG and mock provider
  (do not broaden its contract).

## Non-goals

- Fixing startup latency (that is `BUG-143`).
- Launcher changes in `~/standards` (cross-repo; out of scope here).
- New archive schema fields; if durable TTI telemetry is wanted, follow up with
  `FEAT-102`/`STD-199` rather than blocking this card.
- Adding prompt text, secrets, or per-frame trace lines.

## Acceptance criteria

- [ ] A real `ort` launch emits one startup line with the phase timings above;
      `OPENCODE_STARTUP_TRACE=0` suppresses it.
- [ ] `scripts/measure-startup-tti.sh` runs isolated, detects `input_ready`,
      supports runs/json/p50/p95, and exits nonzero when markers are missing.
- [ ] Baseline TTI table recorded on this card for macOS and Linux (warm and
      cold where practical).
- [ ] No measurable TTI regression from the instrumentation itself (compare
      with tracing disabled).
- [ ] Tests cover marker emission/suppression and harness parsing; existing TUI
      trace tests stay green.
- [ ] `cargo fmt --all --check`, `cargo clippy` on touched crates, and targeted
      `cargo test` pass.

## Verification

- `cargo build -p opencode-cli` then run the harness on the built binary.
- Inspect `tui.log`/server log for the startup lines and confirm the phase sums
  are consistent with the measured wall clock.
- Confirm the harness leaves no operator state behind (isolated HOME/XDG).
- Record before/after numbers; `BUG-143` will compare against this baseline.

## Related items

- `BUG-139` startup TTI umbrella (`refinement`).
- `BUG-143` prompt-first startup fix (`todo`) — consumer of this harness.
- `BUG-090`, `BUG-092` prior startup fixes; their measurement methods are
  historical, not a standing harness.
- `FEAT-102` performance telemetry dimensions (`qa`) — durable telemetry
  substrate; keep TTI out of it unless a follow-up says otherwise.
- `FEAT-069` Flameox CPU profiling (`todo`) — complementary CPU hotspot work.
- `H-037` implementation handoff.

## Disposition

Open — filed 2026-12-26 as the measurement gate for `BUG-143`.
