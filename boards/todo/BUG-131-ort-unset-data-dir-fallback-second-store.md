---
id: "BUG-131"
title: "ORT's unset-OPENCODE_DATA_DIR fallback writes a second ORT session DB at data_local_dir()/opencode instead of the canonical opencode-ort path"
priority: "P2"
type: "bug"
area: "BUG"
spec: "docs/opencode-storage.md"
status: "todo"
created: "2026-12-23"
updated: "2026-12-23"
---

# BUG-131 — Align ORT's default session-DB path with canonical `opencode-ort`

## Intake

- Source: agent-discovered (2026-12-23) on `OIZG-REM-034` during ORT/vanilla
  session-store cleanup; owner raised the path-canonicalization gap.
- Severity: P2 — only two canonical session stores should exist per machine
  (one vanilla, one ORT); the unset-env fallback creates a third ORT store in
  normal-looking direct runs, splitting history and confusing cleanup/archiving.
- Product: `opencode-modded-rust` (`opencode-storage` database path).

## Reproduction

1. Canonical fleet launch (`opencode-config` → `_opencode_rust_exec`) sets
   `OPENCODE_DATA_DIR="$HOME/Library/Application Support/opencode-ort"` on macOS
   (`$XDG_DATA_HOME/opencode-ort` on Linux). That is the canonical ORT store
   (STD-076): `~/Library/Application Support/opencode-ort/opencode.db`.
2. Run ORT without `OPENCODE_DATA_DIR` (direct binary invocation / any launcher
   or tool that does not set the env override). `Database::get_database_path()`
   (`crates/opencode-storage/src/database.rs`) falls back to
   `dirs::data_local_dir()/opencode/opencode.db` — on macOS
   `~/Library/Application Support/opencode/opencode.db`.
3. Observed on `OIZG-REM-034`: `~/Library/Application Support/opencode/opencode.db`
   existed as an ORT-schema DB (129 sessions, 2026-08-31..2026-12-17, 0 overlap
   with the canonical `opencode-ort` store and 0 overlap with the archive).
   Calling it "legacy" was wrong: it is ORT's fallback-path store from runs
   with `OPENCODE_DATA_DIR` unset, not the canonical ORT store.
4. Unit tests encode the mismatch: `crates/opencode-storage/tests/database_path.rs`
   asserts `unset_opencode_data_dir_falls_back_to_default` ==
   `data_local_dir()/opencode/opencode.db`.

## Impact

- Two possible ORT session stores per machine depending on how ORT was
  launched; a direct run silently uses/creates the wrong DB.
- Archives/collectors resolve the canonical `opencode-ort` path, so sessions
  written to the fallback path are invisible to archive/cleanup/parity tooling
  and were never archived (129 local-only sessions lost on OIZG when the
  fallback store was removed per owner "go with canonical").
- Violates the invariant that only two canonical session stores exist per
  machine: vanilla `$XDG_DATA_HOME/opencode/opencode.db` and ORT
  `$OPENCODE_DATA_DIR/opencode.db` / `data_local_dir()/opencode-ort/opencode.db`.

## Root cause

`Database::get_database_path()` in `crates/opencode-storage/src/database.rs`
keeps the historical fallback `dirs::data_local_dir()/opencode/opencode.db`
when `OPENCODE_DATA_DIR` is unset/blank, while the canonical isolated ORT path
is `opencode-ort`.

## Origin investigation (2026-12-23)

- There was never a separate macOS fallback and Linux fallback. The initial
  publish (`e937c3c`) resolved the DB with one expression,
  `dirs::data_local_dir()/opencode/opencode.db`, mirroring vanilla OpenCode's
  default. `dirs::data_local_dir()` is the cross-platform resolver
  (`~/Library/Application Support` on macOS, `$XDG_DATA_HOME` /
  `~/.local/share` on Linux), so the single fallback manifests on both OSes.
- `STD-076` (`b8666a0`, PR #146, 2026-10-18, "honor OPENCODE_DATA_DIR for the
  session DB") added the `OPENCODE_DATA_DIR` override so the launcher could
  isolate ORT, but its commit explicitly *preserved*
  `dirs::data_local_dir()/opencode/opencode.db` when the variable was unset or
  blank. Its new test (`unset_opencode_data_dir_falls_back_to_default`) locked
  that mismatch in.
- Isolation was therefore opt-in via launcher env only: any direct/unset-env
  ORT run created or opened the shared vanilla-style `opencode/opencode.db`,
  producing the third store observed on `OIZG-REM-034`.
- Same-shape parallel found during investigation (not a session store, decide
  fold-in vs separate card): `auth_data_dir()` in
  `crates/opencode-server/src/server.rs:535` also falls back to
  `dirs::data_local_dir()/opencode/data` when `OPENCODE_DATA_DIR` is unset, so
  a direct run writes `auth.json` there instead of the canonical
  `opencode-ort/auth.json` (docs/provider-setup.md).

## Desired fix

- Change the unset/blank `OPENCODE_DATA_DIR` fallback to the canonical isolated
  default: `dirs::data_local_dir()/opencode-ort/opencode.db` (macOS
  `~/Library/Application Support/opencode-ort/opencode.db`, Linux
  `$XDG_DATA_HOME/opencode-ort/opencode.db`). Keep `OPENCODE_DATA_DIR` as the
  override used by the launcher and scratch runs.
- Keep one canonical resolution expression with no separate macOS/Linux
  fallback branches: `OPENCODE_DATA_DIR` override, else
  `dirs::data_local_dir()/opencode-ort/opencode.db`. A direct ORT run must never
  resolve or write the session DB inside vanilla's `opencode/` directory.
- Update `tests/database_path.rs` and `docs/opencode-storage.md`, and ensure the
  `opencode-ort` directory is created as needed.
- No write should ever target `data_local_dir()/opencode/opencode.db` again;
  `data_local_dir()/opencode/{traces,perf}` remain for traces/perf only.
- Coordinate with standards conventions: `invariants/centralized-session-archive.md`
  and `session-archive/docs/session-archive.md` now name exactly these two
  canonical stores and point here for the fallback mismatch.

## Acceptance

- Unset/blank `OPENCODE_DATA_DIR` resolves to
  `dirs::data_local_dir()/opencode-ort/opencode.db` on macOS and Linux (unit
  test); explicit `OPENCODE_DATA_DIR` override still wins.
- Direct `opencode-modded-rust` launch and `ort` launcher use the same canonical
  ORT DB path on a host.
- Docs/tests updated; no remaining code/doc claim that the unset-env fallback
  is `data_local_dir()/opencode/opencode.db`.

## Related

- `STD-076` (ORT session-store isolation), `BUG-130` (malformed-store fail-fast
  / clean-slate start), `OIZG-013` (OIZG local session-store cleanup),
  `SYNC-020` (dual-location sync), standards
  `invariants/centralized-session-archive.md`.

## Disposition

_Open — unverdicted._
