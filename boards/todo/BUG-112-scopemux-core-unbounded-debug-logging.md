---
id: "BUG-112"
title: "Scopemux-core native artifact emits unbounded debug logging (multi-GB stderr, hundreds of thousands of lines) during map build"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "todo"
created: "2026-12-15"
---

# Scopemux-core native artifact floods stderr with debug logging during map build

## Intake

- Source: owner report (2026-12-14) that a ScopeMux-enabled ORT session stalls on
  a C file; found while reproducing `BUG-111`.
- Severity: P2 — no correctness failure by itself, but it multiplies map-build
  time, writes multi-GB logs, and can fill the filesystem. It is a major
  contributor to the perceived stall.
- Product: `opencode-modded-rust` native scopemux provider / release artifact.

## Reproduction

Same as `BUG-111`: a file-part prompt with a `scopemux` profile against a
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

- `BUG-111` blocking map build (same repro; this is the log/volume side)
- `INFRA-002` automate-scopemux-core fetch and pin bumps
- `FUTURE-PROOFING-016` package the native provider as an artifact
- `invariants/providers.md`

## Disposition

Open — filed 2026-12-14 from the owner stall investigation; reproduced 2026-12-14.
