---
id: "BUG-146"
title: "macOS finite RLIMIT_AS rejection aborts every ORT launch with EINVAL"
priority: "P0"
type: "bug"
area: "BUG"
spec: "crates/opencode-plugin/src/memory.rs; crates/opencode-cli/src/main.rs; docs/per-host-session-limits.md; standards OPS-023"
status: "done"
created: "2026-12-29"
updated: "2026-12-29"
---

# macOS finite RLIMIT_AS rejection aborts every ORT launch with EINVAL

## Intake

- Source: owner report via standards `OPS-023`, reproduced on `lapis` (macOS 26.5.2, arm64).
- Severity: P0. With the fleet default `OPENCODE_SESSION_MEMORY_MAX_MB=8192`, `ort`, `orti`, and `ortii` all exit before the first prompt with `Error: Invalid argument (os error 22)`.
- Product: `opencode-modded-rust` (detached TUI server spawn + per-session memory bound).

## Summary

`spawn_detached_tui_server` applies the per-session memory bound as `RLIMIT_AS` in a `pre_exec` child. On macOS 26.5.2, `setrlimit(RLIMIT_AS, finite)` returns `EINVAL`; the child propagates it through `cmd.spawn()?`, so the TUI dies before `App::new` and before any provider or model work. With the standards host default of 8192 MB, this blocks every macOS launch.

## Root cause (confirmed)

- `crates/opencode-plugin/src/memory.rs::set_address_space_limit` calls `libc::setrlimit(libc::RLIMIT_AS, ...)` and returns the OS error.
- macOS 26.5.2 rejects any finite `RLIMIT_AS` with `EINVAL`. Verified with `ctypes`: `setrlimit rc -1 errno 22`; `RLIM_INFINITY` succeeds.
- `RUST_BACKTRACE=full ort` in the failing `lapis` pane:
  `spawn_detached_tui_server` -> `run_tui` -> `main`.
- Same pane with `OPENCODE_SESSION_MEMORY_MAX_MB=0 ort` starts and reaches the prompt.

## Fix

Make the macOS `RLIMIT_AS` bound best-effort:

- Attempt `setrlimit` as today.
- On macOS, treat `EINVAL` as "unsupported" and continue; write one static warning to stderr (async-signal-safe) and do not fail the spawn.
- Keep propagating other errors.
- Leave Linux behavior unchanged (systemd scope is primary; `RLIMIT_AS` remains defense-in-depth).

## Acceptance

1. With `OPENCODE_SESSION_MEMORY_MAX_MB=8192` on `lapis`, `ort` starts and accepts a first prompt.
2. `ort --version` still works.
3. Unit test covers the macOS `EINVAL` classification and the non-macOS behavior.
4. `cargo test -p opencode-plugin` and `cargo check -p opencode-cli` pass.
5. The fix is installed on `lapis` and verified with a first prompt.
6. Standards `OPS-023` records the fix revision and verification.

## Verification

- 2026-12-29: PR #341 CI green (`fmt`, `clippy`, `check`, `test`, `native (ubuntu-22.04)`).
- 2026-12-29: merged to `development` as `c230e5d`; the rolling `native-artifacts` release published the `darwin-aarch64` preview at that revision.
- 2026-12-29: installed exact rev `c230e5d` on `lapis` with `OPENCODE_SESSION_MEMORY_MAX_MB=8192`.
- First prompt accepted: sent `Reply with exactly: ORT_OK`; the agent responded `ORT_OK` (23.9K context, 61 tok/s, 4.6s).
- Before fix, the same pane and limit produced `Error: Invalid argument (os error 22)`; after fix, the TUI starts and completes a turn.
- The macOS EINVAL classification test is compiled only on macOS CI; Linux tests confirm the non-macOS branch still propagates errors.

## Release and deploy (2026-12-29)

- `v0.1.34` release PR #342 merged as `cf1c805`; the release published Linux + macOS assets, checksums, `.rev` sidecars, and `release-manifest.json`.
- Fleet deploy `standards-deploy-ort --rev cf1c805...` verified every active machine: jasper, webapps, matrillobase1, matrillosub1, moldavite, dreamxs, j8rsxy/lapis, panda-express. `xp-farmer` is active but unreachable and was skipped; provision via `standards-ssh-mesh` or mark its lifecycle pending.
- `lapis` is back on the stable channel: `0.1.34 (cf1c805, stable)`.
- Stable first-prompt verification on `lapis` with `OPENCODE_SESSION_MEMORY_MAX_MB=8192`: `Reply with exactly: ORT_OK` -> `ORT_OK` (24.0K context, 105 tok/s, 7.6s).
- Deploy report: `/home/matrillo/.local/share/ort/deploy-reports/standards-deploy-ort-20261229T141645Z.tsv`.

## Related

- `BUG-103` (memory bound implementation)
- `BUG-145` (memory-limit containment on WSL)
- Standards `OPS-023` (ORT launch reliability)
