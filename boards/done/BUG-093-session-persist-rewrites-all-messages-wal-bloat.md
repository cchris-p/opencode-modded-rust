---
id: "BUG-093"
title: "Session persistence rewrites every message of every session, driving the 279 GB ORT WAL and DB contention"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2026-12-10"
updated: "2026-12-13"
---

# Persistent storage rewrites all session history on every persistence point

## Intake

- Source: agent-discovered while root-causing BUG-092 on `lapis` / `matrillobase1`.
- Severity: `P1` — unbounded disk use (279 GB WAL, 90% full root filesystem),
  write amplification, SQLite write-lock contention, and slower open/recovery.
- Product: `opencode-modded-rust` (ORT).
- Split out of BUG-092 per that card's "separate defect unless shown to share a
  cause"; it is a distinct storage bug, though it worsens the same DB/startup
  symptoms.

## Root cause

`ServerState::sync_sessions_to_storage` (`crates/opencode-server/src/server.rs:223`):

1. `session_repo.list(None, 100_000)` loads **every session** in the database
   (plus a per-session task query).
2. For every session whose stored `updated_at` is not strictly newer, it calls
   `message_repo.replace_for_session(...)` (`crates/opencode-storage/src/repository.rs:823`),
   which **deletes every message in that session and re-inserts all of them**.

The skip condition is `stored_updated > in_memory_updated`; equal timestamps
(the normal no-change case) are **not** skipped, so each pass rewrites every
message of every session, not just the one that changed. `time.updated` is
touched on every part update, and the streaming path calls
`persist_sessions_if_enabled` at most once per second
(`STREAM_PERSIST_INTERVAL`, `routes.rs:3360`), so an active turn rewrites the
entire history of every session roughly once per second.

Consequences:

- WAL write volume is O(total message bytes) per persistence point, per second.
- Long-lived readers (other ORT servers on the shared DB) can hold WAL
  snapshots, so checkpoints cannot advance past them; the WAL grows without
  bound until the reader goes away, and SQLite does not shrink the file unless
  `journal_size_limit` is set (added in BUG-092).
- A pool of five connections can be exhausted while these large
  delete+reinsert transactions run; the orphan server log on `matrillobase1`
  shows `pool timed out while waiting for an open connection`.

## Evidence (matrillobase1, 2026-12-10)

- `~/.local/share/opencode-ort/opencode.db-wal` = **299,142,372,672 bytes**
  (278.6 GiB), valid SQLite WAL: magic `0x377f0682`, page size 4096,
  checkpoint sequence 177, **~72.6 M frames**. The main DB is 15.8 MB.
- No process held the DB or WAL at measurement time; the WAL was stale since
  2026-12-07 08:35 while the `-shm` was still mapped.
- Root filesystem: 983 GB, 839 GB used, 103 GB free (**90%**).
- `lapis` (smaller): 59 sessions / 7,325 messages / 30 MB message data; server
  `/health` 0.46–0.62 s. So DB **size** is not the startup blocker there; the
  write amplification is the storage risk.
- A one-time `PRAGMA wal_checkpoint(TRUNCATE)` was run on the stale matrillobase1
  DB to reclaim the file; see Dev Notes for the result.

## Proposed fix

1. Replace `replace_for_session` in `sync_sessions_to_storage` with a
   transactional **message-level diff**:
   - compare `(role, created_at, data)` per message id;
   - upsert only changed/new messages;
   - delete only messages that disappeared from the session.
   This makes one streaming persist write O(changed message) instead of
   O(session history).
2. Skip sessions that have not changed. A monotonic in-memory revision (bumped
   in `Session::touch`) or a cached per-session digest is preferable to relying
   on millisecond `updated_at`, which can collide within a streaming burst and
   is why the current `>` test cannot simply become `>=`.
3. Consider throttling the full-database scan itself: only the session(s)
   touched by the request need persisting; the current global snapshot pass can
   be reserved for shutdown/periodic reconciliation.
4. Keep the BUG-092 pragmas (`wal_autocheckpoint=1000`,
   `journal_size_limit=64 MiB`); optionally add a periodic `PASSIVE` checkpoint
   so a WAL blocked by a transient reader truncates once the reader clears.
5. Do not bulk-delete a large WAL: checkpoint it so uncheckpointed committed
   messages are preserved. `sqlite3 db "PRAGMA wal_checkpoint(TRUNCATE)"` (or
   the Python `sqlite3` equivalent) with no live holders is the safe reclaim.

## Done when

- One full turn over a large session does not rewrite unchanged messages; the
  WAL stays bounded (roughly the changed-message size, well under 64 MiB) even
  while another server holds a read snapshot.
- A regression test covers: unchanged message not rewritten, changed message
  updated, new message inserted, removed message deleted, other sessions
  untouched.
- `cargo fmt --check`, `cargo clippy`, and the storage/server tests pass.
- The 279 GB WAL is reclaimed from a verified checkpoint (record size before and
  after).

## Notes

- Related: BUG-092 (startup/reap), BUG-027 (streaming refetch storm), BUG-051
  (message tombstones must still be honored by the diff).
- The fix must preserve the stale-writer guard (a writer with older
  `updated_at` must not overwrite newer durable state) and explicit deletions.


## Dev Notes

- Fix: PR https://github.com/cchris-p/opencode-modded-rust/pull/243
  (merge `f695fec`; commit `d5cdffa`).
- `MessageRepository::sync_for_session` (storage) diffs the stored
  `(id, role, created_at, data)` rows in one transaction: unchanged rows are
  kept, changed/new rows are upserted, rows absent from memory are deleted.
  `ServerState::sync_sessions_to_storage` now calls it instead of
  `replace_for_session`.
- Persistence behavior preserved: stale-writer guard, additive session saves,
  tombstones/explicit deletion, and cross-server concurrent-state tests all
  still pass.
- Tests: `cargo test -p opencode-storage --lib` 6 passed; `cargo test -p
  opencode-server --lib` 87 passed (including concurrent/stale cases);
  `cargo fmt --check` and clippy pass (pre-existing warnings only); CI on PR
  #243 all green (check, clippy, fmt, test, native).
- Residual: the global scan still reads every session and its message rows on
  each persistence point (no write amplification, but O(history) reads). A
  follow-up can skip unchanged sessions with a revision/digest cache if read
  load becomes material.

## One-time reclaim result (matrillobase1, 2026-12-10)

Ran `PRAGMA wal_checkpoint(TRUNCATE)` against the stale DB with no live
holders:

- Result: `(busy=0, log=0, checkpointed=0)` after **662.8 s (~11 min)**.
- `opencode.db-wal` went from **299,142,372,672 bytes (279 GiB)** to absent.
- Root filesystem: **90% used / 97 GB free → 61% used / 376 GB free**.
- `PRAGMA quick_check` = `ok`; DB still has 43 sessions / 5,240 messages, so the
  checkpoint preserved the uncheckpointed committed data.
- The main DB grew from 15.8 MB to 17 MB; `-shm` was removed on close.

## mb1 post-reclaim verification + remaining gate (2026-12-10, agent-1)

- Verified healthy after reclaim: `opencode.db` = 17,633,280 B (17.6 MB),
  `opencode.db-wal` **absent**, `PRAGMA quick_check` = `ok`, `journal_mode=wal`,
  43 sessions / 5,240 messages intact.
- The #243 diff fix is merged to `development` (merge `f695fec`, commit `d5cdffa`)
  but is **not in any deployed build**: mb1 `ort` is still v0.1.12 / `7ed64e`.
  Until a build containing #243 runs, `sync_sessions_to_storage` still rewrites
  all messages, so heavy use can regrow the WAL.
- **Session purge is not required to fix this defect.** The checkpoint preserved
  all committed data and #243 prevents regrowth; a purge/prune script is optional
  hygiene only, not part of the remediation.
- mb1 fixed-build verification (agent-1): server opened the ORT DB with WAL =
  0 B before and after startup/shutdown and no regrowth on open; DB stayed
  17.6 MB. Heavy multi-message turn timing on the fixed build is folded into
  fleet QA.

## Fleet QA observation — 2026-12-13 (`OIZG-REM-034`, v0.1.19)

- Live ORT store: `opencode.db` = 30 MB, `opencode.db-wal` = ~4.1 MB, `-shm` =
  32 KB — bounded, with no 279 GB-style blowup.
- A recent 40-step / 26,164-output-token turn completed on the shipped build with
  the WAL still ~4 MB, consistent with the #243 message-diff persistence fix.
- Not closed: the owner deferred on this storage defect (no opinion). A deliberate
  heavy-turn WAL check remains the gate if one is wanted before `done`.

## Closeout — 2026-12-13 (owner)

- Owner asked whether this defect was a material contributor to the perceived
  performance improvements and authorized closing it if so.
- Assessment: it is a **real but secondary** contributor. It was not the primary
  cause of the earlier ~1 min startup (BUG-092 traced that to the client's serial
  bootstrap), and it does not change raw provider tok/s. But the fix removes
  O(all-history) rewrites per persistence point, which materially reduces
  write-lock hold time, disk I/O, WAL growth, and cross-server DB contention
  during heavy/streaming use — improving overall operating smoothness and
  eliminating the pathological 279 GiB-WAL / `database is locked` failure mode.
- Fix: PR #243 (message-level diff), shipped in `v0.1.13`+. The one-time 279 GiB
  WAL reclaim on `matrillobase1` and the bounded-WAL verification above stand.
- Disposition: **Fixed** per explicit owner direction.
