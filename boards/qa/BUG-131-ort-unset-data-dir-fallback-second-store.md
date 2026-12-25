---
id: "BUG-131"
title: "ORT session DB must be one hardcoded canonical opencode-ort path per platform with no env override and fail-loud on missing store"
priority: "P2"
type: "bug"
area: "BUG"
spec: "docs/opencode-storage.md"
status: "qa"
created: "2026-12-23"
updated: "2026-12-23"
---

# BUG-131 — One hardcoded canonical ORT session-DB path per platform (no override, fail loud if missing)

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

## Desired fix (owner direction 2026-12-23, supersedes override option)

- Hardcode exactly one canonical ORT data directory per platform from the home
  directory: macOS `~/Library/Application Support/opencode-ort/opencode.db`,
  Linux `~/.local/share/opencode-ort/opencode.db`.
- Remove the `OPENCODE_DATA_DIR` override entirely (and any `XDG_DATA_HOME`
  override). Direct ORT runs and launcher runs must use the same canonical path;
  no env var may redirect the session store.
- If the canonical database file does not exist, fail loud. `Database::open`
  must refuse to start with an error naming the canonical path and must not
  create a store or fall back to another path. (Existing malformed stores keep
  the BUG-130 quarantine-aside + fresh-store behavior.)
- Align the sibling ORT data-dir resolver (`auth_data_dir()` in
  `crates/opencode-server/src/server.rs`) to the same canonical `opencode-ort`
  directory so `auth.json` is also one canonical location.
- Align CLI helpers (`local_database_path`, `db` shell, uninstall data target)
  with the canonical helper; no code/doc may target
  `data_local_dir()/opencode/opencode.db`.
- Update `tests/database_path.rs`, storage tests (`missing_database_fails_loud`),
  `AGENTS.md`, `docs/opencode-storage.md`, `docs/provider-setup.md`, and
  `wiki/headless-usage.md`.

## Acceptance

- `Database::get_database_path()` returns the hardcoded canonical path on macOS
  and Linux; setting/blanking `OPENCODE_DATA_DIR` does not change it (unit test).
- `Database::open` on a missing canonical file returns a clear error naming the
  path and does not create the file (unit test).
- A provisioned empty/cleared canonical store opens cleanly; malformed existing
  store still quarantines and starts fresh.
- Direct `opencode-modded-rust` launch and `ort` launcher use the same canonical
  ORT DB path on a host; auth data dir matches it.
- Docs/tests updated; no remaining code/doc claim that ORT uses
  `data_local_dir()/opencode/opencode.db` or honors `OPENCODE_DATA_DIR`.

## Related

- `STD-076` (ORT session-store isolation), `BUG-130` (malformed-store fail-fast
  / clean-slate start), `OIZG-013` (OIZG local session-store cleanup),
  `SYNC-020` (dual-location sync), standards
  `invariants/centralized-session-archive.md`.

## Disposition

_Open — unverdicted._


## Dev Notes (2026-12-23)

- Implementation branch: `bug/BUG-131-canonical-ort-db-path`.
- Canonical ORT path is now hardcoded per platform in
  `opencode_storage::canonical_ort_data_dir()` /
  `Database::get_database_path()`:
  - macOS: `~/Library/Application Support/opencode-ort/opencode.db`
  - Linux: `~/.local/share/opencode-ort/opencode.db`
- `OPENCODE_DATA_DIR` override removed/ignored; no `XDG_DATA_HOME` override;
  no `data_local_dir()/opencode/opencode.db` fallback. A direct ORT run and the
  launcher resolve the same store.
- `Database::open` now fails loud when the canonical DB file is missing/not a
  file (error names the canonical path, nothing is created). Existing corrupt
  stores keep BUG-130 quarantine-aside + fresh-store behavior.
- `auth_data_dir()` in `opencode-server` and CLI `db path` / sqlite / uninstall
  data target now use the same canonical `opencode-ort` directory.
- Tests: `opencode-storage` 15 unit + 2 path tests (canonical path hardcoded,
  override ignored, missing DB fails loud without creation, cleared store
  reopens, malformed quarantines); `opencode-cli` 59 passed; `cargo check`
  storage/server/cli; `cargo fmt --check`.
- Smoke on built binary with `HOME=<temp>`: `db path` printed
  `<home>/Library/Application Support/opencode-ort/opencode.db` with
  `OPENCODE_DATA_DIR=/tmp/should-not-win`; `serve` with missing DB exited 1
  naming the canonical path and created nothing; `serve` with garbage DB
  quarantined to `.corrupt-*` and answered `/health`.
- Docs updated: `AGENTS.md`, `docs/opencode-storage.md`,
  `docs/provider-setup.md`, `wiki/headless-usage.md`.
- Awaiting QA on merged `development`.

## QA harness adaptation (2026-12-24)

- `scripts/qa/ort-qa-lib.sh` now provisions an empty canonical ORT DB inside the
  isolated QA `HOME` (`~/Library/Application Support/opencode-ort/opencode.db` on
  macOS, `~/.local/share/opencode-ort/opencode.db` elsewhere). Without this the
  self-QA server correctly failed loud on the missing canonical store; the QA
  harness still never touches the operator's real database.
