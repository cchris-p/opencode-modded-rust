---
id: "INFRA-019"
title: "SCOPEMUX_SKIP_NATIVE_BUILD test builds fail to link (undefined project_context_* symbols)"
priority: "P2"
type: "chore"
area: "INFRA"
spec: "AGENTS.md"
status: "done"
created: "2026-12-12"
updated: "2026-12-15"
---

# SCOPEMUX_SKIP_NATIVE_BUILD test builds fail to link

## Summary

`SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test ...` is the documented verification
command in many board cards (including `FEAT-094`/`QA-004`) and in
`AGENTS.md`-adjacent guidance, but it cannot produce runnable test binaries.
The skip path only makes sense for `cargo check`/`clippy`, which do not link.
`cargo test` links, and with `SCOPEMUX_SKIP_NATIVE_BUILD` set no
`libparser_core.a` is linked, so `rust-lld` fails on every `scopemux-core` FFI
symbol.

## Why this exists

Agents copy the documented command, hit a wall of linker errors, and then have to
discover the `SCOPEMUX_PREBUILT_DIR` workaround on their own. During `FEAT-094`
the command failed with `undefined symbol: project_context_*`
(`rebuild_ir`, `update_file`, `remove_file`, `change_impact`,
`reconcile_plan_nodes`, `materialize_plan_node`, …) and the workaround was to
point `SCOPEMUX_PREBUILT_DIR` at the pinned cached bundle. That workaround is not
documented where the skip-native command is documented.

## Evidence / reproduction

```sh
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-provider
# rust-lld: error: undefined symbol: project_context_create
# rust-lld: error: undefined symbol: project_update_file
# ... many project_context_* / project_plan_* symbols ...
# error: could not compile `opencode-server` (lib test)
```

Root cause: `crates/opencode-scopemux/build.rs` (~lines 33-39) returns early and
only writes the empty query stub when `SCOPEMUX_SKIP_NATIVE_BUILD` is set; it
never emits a `cargo:rustc-link-*` for `libparser_core.a`. That is correct for
`check`, wrong for `test`.

Working alternative (proven in `FEAT-094`):

```sh
SCOPEMUX_PREBUILT_DIR="$HOME/.cache/opencode-modded-rust/native/linux-x86_64-<pin>" \
  cargo test -p opencode-provider -p opencode-server -p opencode-tui -p opencode-cli
```

## Scope

Pick the smallest correct fix; either is acceptable:

1. **Auto-link a cached prebuilt when skipping.** In the skip branch, if
   `SCOPEMUX_PREBUILT_DIR` (or the `ensure-native-artifacts.sh` cache for the
   pinned rev) resolves to a complete bundle, `link_prebuilt()` and embed its
   queries even though the C source build is skipped, so `cargo test` links.
   Fall back to the current stub only when no bundle is available.
2. **Fail fast with an actionable message.** When skipping and a link is
   required, emit a `cargo:warning`/`panic!` that names
   `SCOPEMUX_PREBUILT_DIR` and `scripts/ensure-native-artifacts.sh` instead of
   letting the link fail with hundreds of opaque `project_context_*` errors.

Then update the documented verification commands (`AGENTS.md`, affected board
cards, `docs/`) so they either work as written or name the prebuilt path.

## Acceptance criteria

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-provider` either succeeds
  (when a pinned bundle is cached) or fails immediately with a one-line,
  actionable message naming `SCOPEMUX_PREBUILT_DIR`—not linker symbol spam.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace` still works with no
  native toolchain.
- Documentation no longer presents a command that fails silently.

## Implementation - 2026-12-13

Chose Scope option 1 (auto-link a cached prebuilt when skipping) with option 2's
actionable-warning fallback.

- `crates/opencode-scopemux/build.rs`: added `cached_prebuilt_bundle()` which
  resolves `SCOPEMUX_PREBUILT_DIR` first, then the
  `scripts/ensure-native-artifacts.sh` cache at
  `$SCOPEMUX_PREBUILT_ROOT` (default `~/.cache/opencode-modded-rust/native`)
  `<os>-<arch>-<pin12>`. The pin is read from
  `scripts/fetch-scopemux-core.sh` so there is one source of truth.
- The `SCOPEMUX_SKIP_NATIVE_BUILD` branch now links + embeds the cached bundle
  when present; otherwise it writes the stub and prints two actionable
  `cargo:warning`s naming `scripts/ensure-native-artifacts.sh` and
  `SCOPEMUX_PREBUILT_DIR`.
- The normal prebuilt branch also uses `cached_prebuilt_bundle()`, so a plain
  build finds the cache without an explicit env export.
- Added `rerun-if-env-changed` for `SCOPEMUX_PREBUILT_DIR` /
  `SCOPEMUX_PREBUILT_ROOT` before the skip branch.
- `AGENTS.md` now documents the auto-link behavior and the warning.

### Verification (agent-run, this checkout)

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-provider --no-run` —
  **succeeds** now (previously `undefined symbol: project_context_*`); built the
  provider lib + fixture/integration test executables.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace` — clean.
- No-cache fallback (temp `SCOPEMUX_PREBUILT_ROOT`): two actionable warnings
  emitted, `cargo check` still finishes.
- `cargo fmt --all -- --check` clean; scoped clippy shows only the pre-existing
  `supervisor.rs:587` warning.

## Related items

- `FEAT-094` Sail Research provider (hit this during verification)
- `QA-004` Sail live smoke test
- `INFRA-006` Prebuilt native artifact bundles

## QA Lane Audit Closeout — 2026-12-15

- Disposition: Fixed / Done (promoted `qa` -> `done`).
- Evidence: Agent-run verification covers acceptance criteria: skip-native test builds link cached prebuilt, no-cache fallback warns cleanly; merged 580100f.
