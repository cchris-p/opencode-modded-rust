---
id: "BUG-112"
title: "Scopemux-core native artifact emits unbounded debug logging (multi-GB stderr, hundreds of thousands of lines) during map build"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "qa"
created: "2026-12-15"
updated: "2026-12-16"
---

# Scopemux-core native artifact floods stderr with debug logging during map build

## Intake

- Source: owner report (2026-12-14) that a ScopeMux-enabled ORT session stalls on
  a C file; found while reproducing `BUG-116`.
- Severity: P2 — no correctness failure by itself, but it multiplies map-build
  time, writes multi-GB logs, and can fill the filesystem. It is a major
  contributor to the perceived stall.
- Product: `opencode-modded-rust` native scopemux provider / release artifact.

## Reproduction

Same as `BUG-116`: a file-part prompt with a `scopemux` profile against a
workspace containing a vendored tree, capturing server stderr. In the repro the
server wrote to `/tmp/ort-repro.log`.

## Evidence (2026-12-14, installed artifact v0.1.19)

- `grep -c "Attempt to free untracked memory"` = **371,509** (and climbing) in a
  single map build; additionally large volumes of `[QUERY_DEBUG]`,
  `[HIERARCHY_DEBUG]`, `[QUERY_PATH_DEBUG]`, `[create_ast_root_node]`,
  `Found docstrings.scm`, `Initialized query manager`, and `Parsing file:` lines.
- Log grew from 190 MB to **~2.5 GB** in a few minutes for one prompt; server RSS
  climbed past 1 GB and CPU stayed pinned. The logs fill up faster than the map
  build progresses.
- Warning source path is the CI-built core:
  `.../third_party/scopemux-core/core/src/parser/ts_query_processor.c:469`
  (`Attempt to free untracked memory ... this may be a library-allocated
  pointer`) and `:1045`.
- The same logging is emitted on the successful small-workspace run, just in
  smaller volume (a ~2 MB log for 7 files), confirming it is unconditional and
  per-file, not tied to the large workspace.
- No runtime log-level control exists in the Rust adapter
  (`crates/opencode-scopemux/src/*.rs` exposes only `SCMU_QUERIES_DIR`; there is
  no scopemux log env/flag).

## Direction (verify the exact flag at the pin, then apply)

- The native core is built through `scripts/package-native-artifacts.sh` →
  `cargo build -p opencode-scopemux --features native` (dev profile) and the
  pinned core default CMake config. Step 1 of implementation is to inspect the
  pinned core (`PINNED_REV=2a642c10534feb62edb1f6d3f5ba72d375499ce4` in
  `scripts/fetch-scopemux-core.sh`) and the CI artifact build to find where the
  verbose `[QUERY_DEBUG]`/`[HIERARCHY_DEBUG]`/`[QUERY_PATH_DEBUG]`/`[INFO]`
  output is enabled, and the level of the `Attempt to free untracked memory`
  warning at `ts_query_processor.c:469` / `:1045`.
- The `Attempt to free untracked memory` line is a core allocator-tracking
  warning; determine (from the core source at the pin) whether it is a benign
  library-owned pointer or a real leak, and record the finding on this card.

## Required changes

1. Build/package the native core with production log level (warning/error), or a
   release profile that omits the per-node `[QUERY_DEBUG]` /
   `[HIERARCHY_DEBUG]` / `[QUERY_PATH_DEBUG]` and per-file `Parsing file` /
   `query manager` INFO output. This must apply to the packaged artifact, not
   only a local build.
2. Expose a default-off, scoped log control from the Rust adapter (env, e.g.
   `OPENCODE_SCOPEMUX_LOG=debug`, or config) and route core logs through
   `tracing` at debug level instead of raw unbounded stderr.
3. If the allocator warning is benign, silence it below warning level; if it is
   a real leak, fix it in the core and bump the pin.
4. Cap/rotate server stderr so a single prompt cannot write multiple GB.

## Done When

- A map build over a vendored workspace emits no debug/INFO spam; stderr volume
  for the repro is bounded to a small diagnostic summary, not hundreds of MB.
- Map-build time is not dominated by logging I/O.
- The "untracked memory" warning is explained on this card (benign, silenced) or
  fixed upstream (pin bumped).
- Release artifact rebuilt with the log-level change; verified from the packaged
  binary, not just `cargo run`.

## Links

- `BUG-116` blocking map build (same repro; this is the log/volume side)
- `INFRA-002` automate-scopemux-core fetch and pin bumps
- `FUTURE-PROOFING-016` package the native provider as an artifact
- `invariants/providers.md`

## Disposition

Open — filed 2026-12-14 from the owner stall investigation; reproduced 2026-12-14.

## Work note — 2026-12-16 (investigation + wrap-up before handoff)

- Implementation not started; no branch, core change, pin bump, artifact
  rebuild, or PR created. Local `development` is at `d7a23cc`.
- Inspected the pinned core (`2a642c10534feb62edb1f6d3f5ba72d375499ce4`):
  - `core/src/common/logging.c` defaults to `LOG_INFO` and writes each line
    directly to stderr (or an optional log file) with `fflush`. `log_set_level`
    and `log_init` are exported symbols in `libparser_core.a`.
  - The `[QUERY_DEBUG]` / `[HIERARCHY_DEBUG]` / `[SIGNATURE_DEBUG]` /
    `[CONTROL_FLOW_DEBUG]` lines in `core/src/parser/ts_query_processor.c` use
    `log_info`, not `log_debug`, so the default `LOG_INFO` emits them and the
    parser context `log_level` does not gate them. Per-file/query-manager lines
    are also INFO. `build.rs` already configures CMake `Release`; the flood is
    unconditional runtime logging, not the cargo dev profile.
  - `Attempt to free untracked memory ... library-allocated pointer` comes from
    `core/src/utils/memory_debug.c:477` (`memory_debug_free`), called from
    `ts_query_processor.c:469` (`text_preview`) and `:1045` (`sig_copy`). Cause:
    memory debugging is initialized only by the Python binding
    (`core/src/bindings/module.c`), never by the Rust native path. The static
    flags start `tracking_enabled=true`/`bounds_check_enabled=true` with
    `initialized=false`, so `memory_debug_malloc` adds canary padding but
    `memory_debug_track` returns early; every pointer is untracked and
    `memory_debug_free` warns before freeing it anyway. This is benign
    accounting noise (not a leak), but it is a real core-state bug; fix in core
    (respect uninitialized/disabled tracking and/or initialize/disable from the
    adapter) rather than only relying on log filtering.
- Rust adapter currently has no scoped ScopeMux log control; no FFI wrapper for
  `log_set_level`/`log_init`/`memory_debug_*` exists yet. For tracing routing,
  core logging needs a callback/handler (or equivalent) upstream, with a pin
  bump in `scripts/fetch-scopemux-core.sh`.
- Server stderr/log: `crates/opencode-cli/src/main.rs` routes the server's
  stdout/stderr to `dirs::data_local_dir()/opencode/traces/server.log` via
  `File::create` in `configure_server_command`; there is no size cap/rotation.
  `tracing_subscriber::fmt::init()` is at `main.rs:707`.
- Packaging: `scripts/package-native-artifacts.sh` stages `libparser_core.a` +
  grammars; `.github/workflows/native-artifacts.yml` refreshes the rolling
  `native-artifacts` release on `development`.
- Next implementer: PR 1 per `H-032`: production default log level, default-off
  `OPENCODE_SCOPEMUX_LOG=debug` routed through `tracing`, core fix for the
  untracked-memory state (or verified benign suppression) with pin bump if
  needed, bounded server stderr, rebuild packaged artifact and verify from the
  packaged binary.
- Repo note: the main checkout was in use by another session on
  `feature/FEAT-099-explicit-tui-launch`; use a separate worktree on
  `development` for ScopeMux PR flows (AGENTS.md).

## QA evidence — 2026-12-16 (merged development `dc162fe`)

- Merged as PR #282 (`38fc29d`); packaged artifact verified from merged build.
- Core changes (upstream `cchris-p/scopemux-core` PRs #38, #39, #40; pin bumped
  to `b116e1e876088958128b07d23f3822ae7a8b1f5c` in `scripts/fetch-scopemux-core.sh`):
  - `logging.c` defaults to `LOG_WARNING`; added `log_set_handler` host callback,
    `LOG_NONE`, and routed direct debug `fprintf(stderr)` sites in
    `query_manager.c`, `ts_query_processor.c`, `ts_init.c`, and
    `node_type_mapping_loader.c` through the gated logging API.
  - `memory_debug.c`: uninitialized tracking no longer adds canary padding or
    emits `Attempt to free untracked memory`; that message is now debug level.
    Finding recorded: the 371k warnings were benign accounting noise from
    `initialized=false` on the Rust native path, not a leak.
  - `c_ast_compliance.c`: C schema compliance callback now returns 0 on
    success (was `true`/1), removing the per-node warning flood on C files.
- Adapter: `crates/opencode-scopemux/src/logging.rs` installs the core handler
  and maps `OPENCODE_SCOPEMUX_LOG=debug|info|warning|error|off` (default
  warning) into `tracing` target `scopemux_core`; no raw stderr output.
- Server stderr sink: `configure_server_command` pipes stdout/stderr through a
  bounded rotating writer (8 MiB default, `OPENCODE_SERVER_LOG_MAX_BYTES`,
  default backup `server.log.1`); panic hook appends use the bounded writer.
  `cargo test -p opencode-cli server_log` 3 passed (path override/disable,
  max-bytes resolution, rotation + oversized chunk cap).
- Packaged verification: native bundle built with isolated target
  `opencode-native-macos-aarch64-b116e1e87608` (manifest pin `b116e1e...`);
  release binary linked from that bundle via `SCOPEMUX_PREBUILT_DIR`; no old
  `DEBUG: Using environment queries` symbols in `libparser_core.a`/binary.
- QA capture on port 4098 (`/tmp/h032-qa-server2.log`): workspace prompt +
  QA check log was 5,125 bytes; `spam_count=0` for QUERY_DEBUG,
  HIERARCHY_DEBUG, SIGNATURE_DEBUG, CONTROL_FLOW_DEBUG, QUERY_PATH_DEBUG,
  DIRECT DEBUG, SINGPLUR_DEBUG, FUNCTIONS_DEBUG, `Attempt to free untracked
  memory`, and `schema compliance callback`. Forced-fallback run port 4100
  (`/tmp/h032-qa-fallback-fresh.log`) 4,804 bytes, `spam_count=0`.
- `cargo fmt --all --check`, `cargo check --workspace`, and PR CI required
  checks passed; `cargo test -p opencode-types` 14 passed. Native crate tests
  had 2 pre-existing macOS failures reproduced on base development (see BUG-116).
- No `main` deployment; card remains in `qa` pending verification on `development`.
