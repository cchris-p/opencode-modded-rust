---
id: "BUG-130"
title: "ORT hangs ~90s then times out when the local session DB is malformed/absent instead of failing fast or starting fresh after the archive migration"
priority: "P1"
type: "bug"
area: "BUG"
spec: "docs/opencode-storage.md"
status: "qa"
created: "2026-12-22"
updated: "2026-12-23"
---

# BUG-130 — ORT hangs on a malformed local session DB instead of clean-slate start

## Intake

- Source: owner report (2026-12-22) on `OIZG-REM-034` (`ort` from
  `~/standards`).
- Severity: P1 — `ort` cannot start on the host; every launch blocks ~90 s and
  exits with a generic timeout. Workaround is removing the local DB by hand.
- Product: `opencode-modded-rust` (opencode-cli TUI local-server startup and
  opencode-storage local SQLite store).
- Owner direction (2026-12-22): **do not recover the old local history.** The
  data was archived to Watchdog before the local purge; after migration we start
  over on a fresh local store. The permanent fix is clean-slate startup, not a
  recovery flow.

## Reproduction

1. On `OIZG-REM-034`, run `ort` in `~/standards`. It prints:

   ```text
   Starting fresh local server for TUI at http://127.0.0.1:3187 (workspace /Users/cchrisleepyles/standards)
   Server log: /Users/cchrisleepyles/Library/Application Support/opencode/traces/server.log
   Error: Timed out waiting for local server to start at http://127.0.0.1:3187
   ```

   The timeout arrives after ~90 s (`wait_for_server_ready(...,
   Duration::from_secs(90), None)`).

2. `~/Library/Application Support/opencode/traces/server.log` holds the real
   failure:

   ```text
   Starting opencode-modded-rust serve server on 127.0.0.1:3187
   Error: Database connection error: error returned from database: (code: 11) database disk image is malformed
   ```

3. The store `~/Library/Application Support/opencode-ort/opencode.db` (120,946,688
   bytes, last written 2026-12-22 11:52:50 local, no `-wal`/`-shm`) fails
   `PRAGMA quick_check` on a copy with `database disk image is malformed (11)`.

4. While waiting, the `opencode-modded-rust tui --port 3187` process sits fully
   parked (all tokio threads idle, no `serve` child, DB never opened) until the
   timeout kills it.

## Evidence

- Direct cause: `opencode-modded-rust serve` exits immediately when the SQLite
  store cannot be opened/migrated (`crates/opencode-storage/src/database.rs`,
  `DatabaseError::ConnectionError`). The TUI's detached server path passes
  `server_handle = None` to `wait_for_server_ready`
  (`crates/opencode-cli/src/main.rs:1766`), so a dead child is not noticed; the
  TUI simply polls `/health` for 90 s and prints the generic timeout instead of
  the server error.
- There is no fresh-start path for an unusable store and no fast-fail path; a
  malformed or unreadable local DB bricks `ort` until an operator deletes or
  moves it.
- Suspected trigger — local history purge after the Watchdog archive transfer
  (`standards-session-archive clear` / `apply-deletes` / `purge`,
  `SYNC-015`/`SYNC-016`/`SYNC-017`/`SYNC-018`, OIZG purge program `OIZG-013` +
  `SYNC-020`): `clear.apply_clear` deletes rows in place from the local ORT
  SQLite store (`DELETE FROM parts/messages/sessions`) with no check that the
  ORT server/TUI has the store closed and no post-delete integrity check. The
  exact causal link is unconfirmed; the in-place row-delete path and the
  in-place DB left behind are the lead.
- Owner requirement (2026-12-22): any sessions that had **not** migrated over
  must either be migrated to the archive from the recovered DB or restored into
  the new DB before the local store is reset. Never silently drop unarchived
  local sessions in a clean-slate reset.
- Migration check on OIZG: the corrupt store held 185 ORT sessions / 26,301
  messages (recovered via `sqlite3 .recover` to a temp DB). Against both archive
  locations, 25 were not up to date (23 missing, 2 stale; created/updated
  2026-12-22 14:49–16:52 UTC, after the last archive snapshot `20261222T082644Z`).
  Migrated with the sanctioned pipeline from the recovered DB: `collect
  --system oizg-rem-034 --harness ort` (`20261222T170820659828Z`,
  `20261222T171004796846Z`) -> `ship` to `~/watchdog-archive` and CaveHouse
  (`/volume1/temp-storage-volume-1/opencode-sessions`) -> sidecar-open -> `index`
  x2 both -> `verify_parity.py`: **184/185 synced in both**; the 1 remaining
  stale (`ses_d64f15a3c81f4f58ba9a910d2d3c7f63`) is a live ORT session still
  writing, and needs a final collect/verify after it closes before reset.
- Reference only (not the desired path): `sqlite3 .recover` on a copy yields a
  valid DB (185 sessions, 26,301 messages, latest write 2026-12-22 11:52:50).

## Desired behavior / permanent fix

Owner decision: after the archive migration, **start over fresh** — do not
recover old local history.

1. **Fail fast with the real error.** When the spawned `serve` child exits
   during startup, the TUI must detect it (monitor child liveness on the
   detached path too) and print the server's actual error / tail of
   `server.log`, exiting non-zero in ~1 s instead of a blind 90 s timeout.
2. **Clean-slate start on absent/unusable store.** A missing DB already means a
   fresh store; a malformed/unopenable DB must also start fresh: quarantine or
   replace the bad file (e.g. timestamped `.corrupt`/`.bak` aside, or delete)
   and create a new empty DB, logging one clear line. No recovery pipeline
   required; never brick `ort` on a local-store problem. Any sessions not yet
   migrated must first be migrated from the recovered DB or restored into the
   new DB — never silently dropped.
3. **Make archive-purge migration produce a clean slate.** After the archive
   copy is verified (dual-location sync), the local reset should be a whole-file
   operation with the harness stopped, not partial in-place row deletes against a
   live store; ORT must start cleanly on the fresh/empty store afterward.
4. **Tests:** `serve` startup with a malformed DB starts fresh / exits with an
   actionable error; TUI start with an immediately-exiting server child fails
   fast with the server error; cleared store reopens cleanly.

## Related

- Standards (purge/archive program this is likely related to):
  - `OIZG-013` — Purge OIZG OpenCode and ORT local session stores only after
    dual-location sync (blocked)
  - `SYNC-020` — Dual-location session sync before local purge
  - `SYNC-015` (local clear), `SYNC-016` (apply-deletes), `SYNC-017` (bulk
    purge), `SYNC-018` (true-erasure / apply-deletes invalid-store guard),
    `SYNC-022` (WAL snapshot sidecar quirk)
- ORT: `BUG-110`, `BUG-093`, `BUG-025`, `BUG-052`, `BUG-092`, `BUG-082`,
  `BUG-123`.

## Disposition

_Open — unverdicted._

## Implementation notes (2026-12-22)

- Standards side landed the canonical post-sync reset: `standards-session-archive
  reset` (`session-archive/standards_session_archive/reset.py`, CLI `reset`,
  tests `tests/test_reset.py`) verifies every removable session against all
  `--target`s, refuses while any process holds the store/`-wal`/`-shm` open,
  copies the store + WAL, deletes only non-kept sessions in the temp copy,
  `VACUUM` + `PRAGMA integrity_check`, atomically swaps in a fresh DB, removes
  stale sidecars. `--keep-session` retains sessions still in use / not yet
  migrated (never dropped).
- Locked into conventions as a required step: `invariants/centralized-session-archive.md`
  ("Post-sync whole-file store reset"), `session-archive/docs/session-archive.md`,
  and `opencode/skills/oizg-session-archive-sync/SKILL.md` step 6.
- OIZG ORT local reset completed 2026-12-23 (with live ORT TUIs closed): all
  **194** ORT sessions verified synced in both `~/watchdog-archive` and CaveHouse
  (`verify_parity.py` ok=true, missing 0, stale 0); `reset --keep-session
  ses_d64f15a3c81f4f58ba9a910d2d3c7f63` removed 193, kept 1, shrank the store
  from 130,035,712 to 1,761,280 bytes, `integrity: ok`; `serve` started and
  answered `/health` on the fresh DB. Leftover temp-sidecar cleanup after swap
  fixed in `reset.py` + test.
- ORT product work still required: fail fast with the server's real error and
  clean-slate startup on missing/malformed local stores.

## Dev Notes (2026-12-23)

- Implementation branch: `bug/BUG-130-malformed-store-fail-fast`.
- `opencode-storage` (`crates/opencode-storage/src/database.rs`): `Database::open`
  now treats a corrupt/unusable local store (SQLite corruption/not-a-database
  errors) as a clean-slate start. The bad `opencode.db` plus any `-wal`/`-shm`
  sidecars are quarantined aside to a timestamped
  `opencode.db.corrupt-<UTC-timestamp>` (never silently deleted), one clear
  stderr line names the original and quarantined paths, and a fresh migrated DB
  is created at the original path. Transient lock/busy and permission errors are
  not treated as corruption. Absent and cleared stores already start fresh.
- `opencode-cli` (`crates/opencode-cli/src/main.rs`): `wait_for_server_ready`
  now monitors the spawned detached `serve` child (`try_wait`) alongside the
  90 s `/health` poll. When the child exits, startup fails fast in ~100-200 ms
  with the exit status and the tail of `server.log` (the real SQLite/startup
  error) instead of the generic 90 s timeout.
- Tests added: malformed DB is quarantined and starts fresh; absent/cleared store
  starts fresh and reopens cleanly; TUI start with an immediately-exiting server
  child fails fast with the child status and server log tail.
- Verification: `cargo test -p opencode-storage` (16 passed),
  `cargo test -p opencode-cli wait_for_server_ready_fails_fast_when_child_exits`
  (passed; full `opencode-cli` suite 58 passed / 1 pre-existing parallel
  `find_available_port_returns_base_when_free` port race), `cargo fmt --check`.
  Smoke test on the freshly built binary: `serve` with a random-bytes
  `opencode.db` logged the quarantine line, created
  `opencode.db.corrupt-20261224T015909Z`, and answered `/health` on the fresh DB.
- CI note: `cargo clippy ... -D warnings` is currently blocked by pre-existing
  `derivable_impls` lints in `opencode-types/src/task.rs` under the local clippy
  1.98 toolchain, unrelated to this change.
- Standards-side `standards-session-archive reset` post-sync whole-file reset and
  the OIZG ORT local reset already landed per Implementation notes above.
- Awaiting QA on merged `development`.
