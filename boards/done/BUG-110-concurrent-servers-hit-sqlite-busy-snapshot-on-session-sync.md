---
id: "BUG-110"
title: "Concurrent servers hit SQLITE_BUSY_SNAPSHOT (517) on session sync, so persistence passes fail with 'database is locked"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/session-durability.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-17"
---

# Concurrent servers hit SQLITE_BUSY_SNAPSHOT (517) on session sync

## Summary

With several ORT servers sharing the one `opencode.db`, session persistence
intermittently fails with `failed to sync sessions to storage: ... database is
locked`. This is not the BUG-093 write-amplification defect (fixed) and not the
BUG-052 busy-timeout gap (also fixed): the dominant code here is **517
(`SQLITE_BUSY_SNAPSHOT`)**, which a `busy_timeout` cannot resolve.

## Evidence (2026-12-13, `OIZG-REM-034`, v0.1.19)

- `~/Library/Application Support/opencode/traces/server.log` recorded **11**
  `failed to sync sessions to storage ... database is locked` errors between
  `08:09:44Z` and `08:20:06Z` (~1/min).
  - 10 are **code 517** (`SQLITE_BUSY_SNAPSHOT`).
  - 1 is **code 5** (`SQLITE_BUSY`).
- At the time, multiple TUIs/serves were running against the shared ORT DB
  (5 live TUI/serve pairs observed later the same session), so more than one
  process was writing.
- The WAL stayed bounded (~4.1 MB), so this is lock/snapshot contention, not
  WAL growth.

## Root cause (grounded)

- `crates/opencode-storage/src/database.rs:83-90` opens the shared DB with
  WAL, `synchronous=NORMAL`, and `busy_timeout` (BUG-052).
- `Database::begin` (`database.rs:117`) calls `pool.begin()`, i.e. a **deferred**
  `BEGIN`.
- `MessageRepository::sync_for_session` (`crates/opencode-storage/src/repository.rs:879`)
  **reads first** (`SELECT ... FROM messages WHERE session_id = ?`) and then
  writes in the same deferred transaction (`:893` onward).
- If another connection commits after that read snapshot is taken, the deferred
  transaction's snapshot is stale and the first write fails with
  **`SQLITE_BUSY_SNAPSHOT` (517)**. `busy_timeout` only waits for a lock; it
  cannot fix a stale read snapshot — the transaction must roll back and retry
  from a fresh `BEGIN`.
- Plain code 5 can still occur if the write lock is held longer than the busy
  timeout, or on a path that does not use the configured connection.

## Why BUG-052 / BUG-093 do not cover it

- `BUG-052` added `journal_mode=wal` + `busy_timeout=30s`, which stops immediate
  `SQLITE_BUSY` on lock acquisition. It does **not** address snapshot upgrade
  failures (517) under a deferred read-then-write transaction.
- `BUG-093` (message-level diff) cut write volume, lowering the odds, but did
  not remove the deferred-transaction snapshot race between concurrent servers.

## Impact

- Repeated persistence passes fail while multiple servers are active; the
  in-memory state is retained and a later pass retries, so this is usually not
  immediate data loss.
- However, if a server exits/crashes before a later successful sync, recent
  session/message changes can be lost.
- Adds write-lock contention and background retry work, contributing to
  intermittent sluggishness on multi-session machines.

## Fix direction

- Use `BEGIN IMMEDIATE` for write transactions (or a dedicated single writer),
  acquiring the write lock before the read so the snapshot cannot go stale.
- Add a bounded retry (backoff) that rolls back and re-begins on 517/5 instead
  of logging and dropping the pass.
- Consider persisting only the touched session(s) per turn rather than a global
  scan, reducing cross-server lock pressure.
- Preserve the BUG-025 freshness/staleness guard and BUG-093 diff semantics.

## Done when

- Two or more servers streaming against one shared DB for a sustained run log
  **zero** `failed to sync sessions to storage` errors.
- A regression test reproduces the 517 snapshot conflict and proves the fix
  (IMMEDIATE begin and/or retry) persists every message.
- No durability loss and the freshness guard still holds.

## Related

- `BUG-093` Session persistence rewrites every message (write amplification) — done
- `BUG-052` Concurrent servers share DB lock contention (`busy_timeout`) — done
- `BUG-025` Concurrent servers delete each other's sessions via full-snapshot sync — done
- `BUG-047` Turn progress not persisted until run completes — done

## Dev Notes (2026-12-13)

Implemented the fix in `opencode-storage`:

- `database.rs`: added `is_retryable_busy_error` (matches SQLite 5 and 517) plus
  `WRITE_RETRY_ATTEMPTS = 5` and `WRITE_RETRY_BASE_DELAY = 10ms`.
- `repository.rs`: `MessageRepository::sync_for_session` and
  `replace_for_session` now run inside `BEGIN IMMEDIATE` (via
  `sqlx::Connection::begin_with`) so the write lock is taken before the diff's
  read and the snapshot cannot go stale. Transient busy errors are retried with
  linear backoff; messages are serialized once before the retry loop so a retry
  does not re-serialize.
- The BUG-025 freshness guard and BUG-093 diff semantics are unchanged.

Tests:

- New `sync_for_session_waits_for_a_concurrent_writer_instead_of_failing`:
  a second connection holds the write lock, the sync waits and succeeds, and
  both messages persist (the old deferred path would fail with 517).
- New `busy_snapshot_after_concurrent_commit_is_retryable`: proves a deferred
  read-then-write transaction gets a retryable busy error after a competing
  commit, and that `BEGIN IMMEDIATE` avoids it.
- `cargo test -p opencode-storage --lib` — 8 passed.
- `cargo test -p opencode-server --lib` — 96 passed.
- `cargo fmt --all -- --check`, `cargo clippy -p opencode-storage --all-targets`
  (pre-existing `opencode-core` warnings only), and
  `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-cli` pass.

Remaining QA gate: a sustained live run with two or more servers on one shared
DB must show zero `failed to sync sessions to storage` errors. Then move to
`done`.

## Next Agent Instructions

**Current state:** Fix on `development` at `ad20ddc`; `opencode-storage` and
`opencode-server` unit suites pass. Card is in `qa`.
**Start here:** this card, then
`crates/opencode-storage/src/database.rs` (`is_retryable_busy_error`) and
`crates/opencode-storage/src/repository.rs` (`sync_for_session`,
`replace_for_session`).
**Verify:** run two or more `serve` processes against one `opencode.db` under
streaming load, then `grep "failed to sync sessions to storage" <server.log>`;
it must be empty over a sustained run.
**Known issues:** retries cover codes 5 and 517 only; a writer that holds the
lock longer than the 30 s busy timeout still surfaces the error.
**Gates:** live two-server sustained run, then promote to `done`.
**Do not:** mark `done` from unit tests alone, or touch `main`.
**References:** `BUG-052`, `BUG-093`, `BUG-025`.

## Work note — 2026-12-16 (mb1 live evidence; fix not in stable v0.1.19)

- mb1 runs the stable `0.1.19` binary from `main` (`355c2d6`). The fix
  `ad20ddc` (`BEGIN IMMEDIATE` + busy retry) is on `development` only and not in
  the installed release, so mb1 still exhibits the defect.
- In `~/.local/share/opencode-ort/traces/server.log`, from
  `2026-12-15T20:49:21Z` onward the server logged
  `failed to sync sessions to storage: Query error: error returned from database:
  (code: 517) database is locked` continuously (~1/s; **26 errors in 10 s**
  measured at 04:35Z on 2026-12-16 with three servers sharing the DB).
- The ORT WAL had grown to **1.23 GB** (`opencode.db-wal`). A suspended (`T`
  state) serve process (pid 1675361) held SQLite read marks on
  `opencode.db-shm` (inode 7209659) while frozen. SIGKILLing the stopped process
  group dropped the WAL to **64 MB** within seconds and reduced the error rate
  to ~8 per 10 s.
- Suspended-session cap deadlock/reaping is fixed in standards commit `0b5830c`
  (`opencode-reap-suspended-ort`); the remaining per-session memory bound wiring
  is standards `OPS-007`.
- Even after the suspended process was reaped, the two remaining live servers
  still logged sporadic 517 errors, so the sustained two-server zero-error gate
  remains open. Next: verify on a development/preview build (carrying `ad20ddc`)
  with two sustained servers, then release the fix to `main`/stable and promote
  this card to `done`.

## QA Pass — 2026-12-17 (sustained two-server run)

- Verified on `development` at `221a799` (fix `ad20ddc`, ancestor of
  `origin/main` v0.1.21), freshly built `opencode-modded-rust 0.1.21`.
- Isolated `HOME`/`XDG` shared by two `serve` processes on distinct ports
  (`127.0.0.1:64722`, `127.0.0.1:64723`) against one `opencode.db`; deterministic
  mock `text` provider; 3 sessions per server with 6 concurrent worker threads
  posting prompts for 30 seconds:
  - accepted prompts: **566** total (`started=114`, `queued=452`), transport
    errors `0`; both servers drained their queues to idle at the end.
  - `grep -c "failed to sync sessions to storage"` in each server log:
    **server1=0, server2=0** over the sustained run.
- This clears the remaining live two-server zero-error gate. Promotion
  `qa -> done` recorded 2026-12-17.