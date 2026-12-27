---
id: "PERF-001"
title: "Instrument time-to-interactive-prompt with startup phase timing and a reproducible harness"
priority: "P0"
type: "feature"
area: "PERF"
spec: "invariants/runtime-lifecycle.md"
status: "qa"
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

- [x] A real `ort` launch emits one startup line with the phase timings above;
      `OPENCODE_STARTUP_TRACE=0` suppresses it.
- [x] `scripts/measure-startup-tti.sh` runs isolated, detects `input_ready`,
      supports runs/json/p50/p95, and exits nonzero when markers are missing.
- [x] Baseline TTI table recorded on this card for macOS and Linux (warm and
      cold where practical).
- [x] No measurable TTI regression from the instrumentation itself (compare
      with tracing disabled).
- [x] Tests cover marker emission/suppression and harness parsing; existing TUI
      trace tests stay green.
- [x] `cargo fmt --all --check`, `cargo clippy` on touched crates, and targeted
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

## Baseline evidence (2026-12-26)

Measured with the `PERF-001` instrumentation build (`0.1.29`, debug,
`cargo build -p opencode-cli`, branch `perf/PERF-001-startup-tti-instrumentation`,
PR #326, pre-fix `/health` + synchronous bootstrap path still active). The
startup line reports `commit=unknown` because no build-time commit env is set;
the measured source commit is `84a2855`.

### Time-to-interactive-prompt (`scripts/measure-startup-tti.sh`, 5 runs)

| Machine | OS | Mode | input_ready p50 | input_ready p95 | wall p50 | wall p95 | server total p50 | server total p95 |
|---|---|---|---|---|---:|---:|---:|---:|
| OIZG-REM-034 | macOS 26.7.3 arm64 | warm | 741.5 ms | 1077.2 ms | 768.9 ms | 1091.1 ms | 341.1 ms | 483.1 ms |
| OIZG-REM-034 | macOS 26.7.3 arm64 | cold | 1115.7 ms | 1157.5 ms | 1135.3 ms | 1184.8 ms | 463.7 ms | 523.7 ms |
| matrillobase1 | Linux 5.15 x86_64 | warm | 2715.9 ms | 3510.9 ms | 2738.1 ms | 3548.7 ms | 1117.0 ms | 1853.8 ms |
| matrillobase1 | Linux 5.15 x86_64 | cold | 2867.3 ms | 2983.4 ms | 2904.5 ms | 3025.3 ms | 330.2 ms | 358.9 ms |

Warm/cold = harness mode (warm reuses one isolated HOME/DB; cold provisions a
fresh isolated HOME/DB per run). Every launch still spawns a fresh local
server, so "cold/warm" reflects the isolated store and OS cache, not server
reuse.

`--submit` dry run (macOS OIZG-REM-034, cold, 1 run, mock provider):
`input_ready=1259.4 ms`, `send_wall=1294.2 ms`, `send_accepted=1274.8 ms`.

### Phase breakdown p50 (ms)

| Machine | Mode | reap | port | spawn | health_ready | tui_terminal | app_new | first_draw/input_ready |
|---|---|---|---:|---:|---:|---:|---:|---:|
| OIZG-REM-034 | warm | 80.2 | 80.3 | 80.9 | 517.4 | 531.8 | 735.4 | 741.5 |
| OIZG-REM-034 | cold | 80.2 | 80.4 | 80.9 | 638.2 | 652.6 | 1108.7 | 1115.7 |
| matrillobase1 | warm | 173.1 | 173.3 | 175.2 | 1351.4 | 1374.6 | 2686.8 | 2715.8 |
| matrillobase1 | cold | 164.7 | 165.0 | 166.7 | 567.4 | 596.6 | 2852.3 | 2867.3 |

Server phases p50 (ms):

| Machine | Mode | auth | plugins | registry | db | sessions | setup | listener |
|---|---|---|---:|---:|---:|---:|---:|---:|
| OIZG-REM-034 | warm | 0.1 | 65.6 | 254.6 | 4.7 | 0.3 | 5.0 | 0.1 |
| OIZG-REM-034 | cold | 0.1 | 443.5 | 4.5 | 9.5 | 0.3 | 3.8 | 0.1 |
| matrillobase1 | warm | 0.9 | 132.8 | 974.7 | 18.4 | 2.3 | 12.0 | 0.1 |
| matrillobase1 | cold | 0.9 | 116.9 | 142.7 | 47.6 | 2.5 | 22.1 | 0.1 |

Key reading for `BUG-143`: `/health` gating (`cli_spawn` -> `cli_health_ready`)
and synchronous TUI `App::new` bootstrap (`tui_terminal` -> `tui_app_new`, up to
~2.3 s on Linux) dominate TTI; the launcher is not measurable in this harness.
`OPENCODE_STARTUP_TRACE=0` emitted no `STARTUP`/`STARTUP_SERVER` markers while
`tui.log` and `server.log` were still written. Harness `--self-test` passed.

## Dev Notes (2026-12-26)

- Branch: `perf/PERF-001-startup-tti-instrumentation`; PR #326; merged to
  `development` in `d624969` (2026-12-26).
- `opencode-tui/src/trace.rs`: monotonic shared startup clock, first-write
  `startup_phase`, bounded `STARTUP event=input_ready|send_accepted` summary
  with build/commit/host/workspace/server mode and phase list; kill switch
  `OPENCODE_STARTUP_TRACE=0` (also false/off/empty); no prompt text/secrets.
- CLI markers: `cli_entry`, `cli_config`, `cli_reap`, `cli_port`, `cli_spawn`,
  `cli_health_ready`, `session_resolved`. TUI markers: `tui_start`,
  `tui_config`, `tui_terminal`, `tui_app_new`, `first_draw`, `input_ready`,
  `send_accepted`.
- `opencode-server/src/server.rs`: best-effort `STARTUP_SERVER event=listener`
  line to stderr (captured by `server.log`) with `auth`, `plugins`, `registry`,
  `db`, `sessions`, `setup`, `listener` durations and `total_to_listener_ms`;
  refused to subdivide phases it cannot separate.
- `scripts/measure-startup-tti.sh`: isolated HOME/XDG, provisioned empty
  canonical DB, scrubbed launch env, PTY 120x40, marker-file polling with wall
  clock + parsed phases, `--runs` p50/p95, TSV/`--json`, `--workspace`,
  `--continue`, `--submit` (mock provider), `--mode warm|cold`, `--timeout`,
  `--keep`, `--self-test`; fails nonzero on missing `input_ready`,
  `send_accepted` (with `--submit`) or `STARTUP_SERVER` markers.
- Tests: trace unit tests cover kill-switch parsing, bounded line format and
  suppression; harness `--self-test` covers marker/phase parsing and summary.
  `cargo fmt --all --check`; `cargo clippy -p opencode-cli -p opencode-tui -p
  opencode-server --all-targets`; `cargo test -p opencode-tui trace::` (8
  passed); `cargo test -p opencode-cli wait_for_server_ready` (passed).
- Awaiting QA on merged `development` (PR #326, merge `d624969`).


## Disposition

Open — filed 2026-12-26 as the measurement gate for `BUG-143`.
