---
id: "BUG-092"
title: "ORT startup takes up to ~1 min on lapis (macOS); orphaned serve processes accumulate because BUG-082 reap is Linux-only"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2026-12-10"
updated: "2026-12-13"
---

# ORT startup is slow again on lapis (~1 min); orphaned servers accumulate on macOS

## Intake

- Source: owner report (macOS `lapis` / `j8rsxy`); suspected fleet-wide.
- Severity: P1 — startup latency is the core reason ORT was adopted over vanilla
  opencode. The owner reports "up to 1 minute" to load on `lapis`, "likely other
  machines too," and says it "used to not be a problem."
- Product: `opencode-modded-rust` (ORT).
- Filed for a **permanent fix later** at the owner's request; not fixed in this pass.

## Summary

On `lapis` (macOS, `j8rsxy`), launching `ort` can take up to ~1 minute before the
session is usable. v0.1.12 was deployed to the fleet on 2026-12-10 but the delay
persists. This is a startup-time regression and directly attacks ORT's main
value proposition (fast startup vs. vanilla).

Two distinct problems were found during intake; they may or may not share a root
cause:

1. **Confirmed:** macOS never reaps orphaned `serve` processes. BUG-082 added a
   startup sweep that is **Linux-only (`/proc`)**. On `lapis`, orphaned
   `opencode-modded-rust serve` processes (PPID=1) have accumulated, some running
   for **months**, occupying ports 3187–3222 and each holding the shared
   `opencode-ort` SQLite DB/WAL.
2. **Unconfirmed:** the actual ~1-minute startup delay. The server side is fast;
   the TUI client path and the interaction with the accumulated state need
   profiling.

## Evidence (measured on lapis / j8rsxy, 2026-12-10)

Binary: `~/.local/share/ort/bin/7ed64e3f.../opencode-modded-rust` (v0.1.12); the
launcher resolves `~/.local/share/ort/bin/current/...`.

- The launcher (`opencode-config`) sets `OPENCODE_DATA_DIR` to ORT's **own**
  data dir (`~/Library/Application Support/opencode-ort`), distinct from the
  vanilla/non-ORT DB I first measured. Sizes on lapis:
  - ORT DB: `opencode.db` 34 MB + `opencode.db-wal` 54 MB (~89 MB dir).
  - (The unrelated plain `.../Application Support/opencode` DB is 4.6 MB.)
- **Server startup is fast even with the real ORT DB:** `serve` reached `/health`
  in **0.75–0.96 s**; `--cwd` both a neutral dir and real workspaces
  (`~/standards`, `~/apps/opencode-modded-rust`). Server-reachable ~0.5–0.96 s.
- **Bootstrap endpoints the TUI calls are fast (ms):** on a real-config server,
  `/config/providers` ~27 ms, `/mcp` ~2 ms, `/lsp` ~1 ms, `/session` ~2 ms.
- **Port scan crosses many orphans.** The launcher passes
  `tui --port $(_opencode_rust_free_port)`; one sampled TUI had `--port 3187`
  (an orphan was already listening there) yet connected to a server on 3219.
- **Orphan inventory (`ps -Ao pid,ppid,...`)**: many `serve --port 31xx`
  processes with **PPID=1**, elapsed **2–10 days to months**, all from
  `bin/current/opencode-modded-rust`. These are leftovers BUG-082 was meant to
  clear; macOS never reaps them.
- **Stack sample of the running TUI** (`/usr/bin/sample`, 1 s): the TUI was
  actually in its event loop (`App::run` → `Receiver::recv_timeout`), not hung in
  `App::new`; a `reqwest-internal-sync-runtime` blocking client thread was also
  active. `App::run` → `handle_event` → `MemoryMonitor::maybe_sample` →
  `memory::run_capture` appeared on the event path. (This particular process was
  ~2 min old and idle, so it did not reproduce the 1-min stall on its own.)
- A PTY capture of a real `ort` launch showed the alt-screen entered and repeated
  redraws; my "Ask anything" prompt-marker grep never matched — the exact
  time-to-first-usable-prompt was not reliably measured headlessly.

## Root cause status

- The **macOS orphan leak is confirmed** (BUG-082 reap is `/proc`-only).
- The **~1-minute delay is not yet pinned down.** The server and its endpoints are
  fast, so the remaining suspects are client-side (the synchronous bootstrap
  sequence in `App::new`, event-path work such as `MemoryMonitor::run_capture`,
  a blocking reqwest call, or URL/connect behavior when many orphans occupy the
  port range) and/or DB/WAL contention caused by many processes holding the ORT
  DB open. Do not assume; profile before changing.

## Proposed permanent fix (for later)

1. **Cross-platform orphan reap.** Make BUG-082's startup sweep and
   `debug servers --clean` work on macOS (no `/proc`): use `ps`/`sysctl`/libproc
   or `lsof` to enumerate `opencode-modded-rust`/`scopemux-code` `serve` PIDs for
   the current workspace and reap those whose TUI parent is gone. Keep the
   parent-liveness watchdog; the watchdog should also have cleaned these on
   macOS, so verify why it did not (they may predate v0.1.11/v0.1.12).
2. **Bound the port scan and detect already-serving ports.** `find_available_port`
   should skip ports already bound and, ideally, recognize/reattach-or-reap a
   stale product server instead of scanning past months of orphans.
3. **Profile the TUI client startup** end-to-end on macOS (add timing around
   `App::new` bootstrap calls, `MemoryMonitor::maybe_sample`/`run_capture`, and
   any blocking reqwest) to find the actual second-scale cost; make the bootstrap
   dialog refreshes non-blocking or bounded with short timeouts so a slow
   endpoint can never gate the first prompt.
4. **Related risk to investigate:** `matrillobase1`'s ORT WAL
   (`~/.local/share/opencode-ort/opencode.db-wal`) is **279 GB**. That indicates
   WAL checkpointing is not happening; large WALs can make open/recovery slow and
   waste disk. Separate defect unless shown to share a cause.

## Done when

- On a `lapis` checkout with accumulated orphans, launching `ort` reaps stale
  `serve` processes (macOS) and reaches a usable prompt in a small, bounded time
  (target: single-digit seconds; define the budget on the card).
- No product-owned orphaned `serve` processes persist across launches on macOS.
- The client bootstrap path cannot be gated indefinitely by a slow server
  endpoint (bounded timeouts / non-blocking refresh).
- The 279 GB WAL on `matrillobase1` is explained and corrected (or split to its
  own bug).
- `cargo fmt --check`, `cargo clippy`, and relevant tests pass.

## Notes

- Not to be fixed in the pass that filed this card (owner: "card a permanent fix
  for later").
- During intake I started several test TUIs/servers on `lapis`; these should be
  reaped. Pre-existing orphans are PPID=1 and can be cleared by the eventual
  reap path. Coordinate before mass-killing anything on `lapis`.
- Overlaps: BUG-082 (orphan servers), BUG-090 (previous startup fix / Ollama
  probe), FEAT-090/091 (`MemoryMonitor`), feat/FUTURE-PROOFING-018 (per-turn
  telemetry).


## Investigation (2026-12-10) — root causes confirmed

### 1. The ~1 min startup was real: the first draw was gated by auxiliary endpoints

`App::new` made seven synchronous HTTP calls (providers, agents, skills, session
list/status, LSP, MCP) before the first draw. Each used the default 30 s client
timeout, so a slow endpoint stalled the TUI before the prompt existed.

Reproduced deterministically against a stub server that answers every auxiliary
endpoint immediately but delays `GET /mcp` by 20 s:

- **Before the fix:** `tui.log` showed `loop=0 draws=0` for 20 s; the first
  `App::run` iteration was at **~21 s**. Two such slow calls are enough to
  produce the owner's ~1 min report.
- **After the fix:** first `App::run` iteration at **3.059 s** with the same
  20 s-delayed `/mcp` (2 s auxiliary timeout, 4 s total bootstrap budget).

This also explains why the server was fast (`/health` 0.46–0.62 s on lapis, 59
sessions / 7,325 messages) while the client looked slow: the server was fine,
the client's serial bootstrap was not.

### 2. macOS never reaped because the collector was a Linux-only stub

`collect_serve_processes()` on non-Linux returned `Vec::new()`, so both the
startup sweep and `debug servers --clean` were no-ops on macOS. Added a portable
collector: `ps -ww -Ao pid=,ppid=,command=` for candidates plus one
`lsof -a -d cwd -p <pids> -Fn` for cwds, then the existing orphan/workspace
checks. Parsers and the external-command path are unit tested. The launch sweep
stays workspace-scoped; `debug servers --clean --all` explicitly clears a
machine-wide backlog (including old deliberately-detached servers).

The parent-liveness watchdog itself is healthy on macOS: a `serve` started with
`OPENCODE_TUI_PARENT_PID=<pid>` exited within 2 s of the declared parent being
killed. The 31 orphans on lapis predate the watchdog (2–10 days to months), so
they are historical, not newly produced.

### 3. The macOS launcher never probed ports

`_opencode_rust_free_port` used `ss`, which does not exist on Darwin, so every
macOS launch returned **3187** regardless of listeners. Each launch then walked
up from 3187, which is why the orphan ports are contiguous. Fixed in the
standards repo (`a2697b2`) with an `lsof` fallback; unrelated launch debug
echoes (including `OPENCODE_CONFIG_CONTENT`) were removed upstream (`ed3c5fa`).

### 4. The 279 GB WAL is a separate storage defect

The WAL is valid (72.6 M frames) but stale with no holders. Root cause:
`sync_sessions_to_storage` rewrites every message of every session on every
persistence point; split to **BUG-093**. Added `wal_autocheckpoint=1000` and
`journal_size_limit=64 MiB` here so a WAL that grows while a reader holds a
snapshot truncates after checkpoint instead of staying at its high-water mark.
The existing 279 GB file was checkpointed/truncated on matrillobase1:
279 GiB → 0, filesystem 90% → 61% used, `quick_check=ok` (see BUG-093 Dev
Notes).

## Fix delivered

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/242
- Branch: `fix/BUG-092-macos-reap-bounded-startup`
- Merge into `development`: `238c08e` (commit `fbf5b5c`)
- Files:
  - `crates/opencode-cli/src/server_lifecycle.rs` — non-procfs collector,
    `reap_all_orphaned_servers`, parser tests.
  - `crates/opencode-cli/src/main.rs` — `debug servers --clean --all`.
  - `crates/opencode-tui/src/api.rs` — 2 s `aux_client` for list/status calls.
  - `crates/opencode-tui/src/app/app.rs` — 4 s bootstrap refresh budget.
  - `crates/opencode-storage/src/database.rs` — WAL pragmas + test.
- Standards: `opencode-config` `_opencode_rust_free_port` `lsof` fallback
  (`a2697b2`).

## Verification

- Stub-server gate test, before/after: ~21 s → **3.06 s** (see above).
- `cargo test -p opencode-cli server_lifecycle` — 16 passed.
- `cargo test -p opencode-storage --lib` — 5 passed.
- `cargo fmt --check` — pass; clippy on touched crates — pass (pre-existing
  warnings only).
- CI on PR #242: check, clippy, fmt, test, native all green.
- macOS watchdog on lapis: dies within 2 s after parent kill.
- macOS `ps`/`lsof` collector commands measured on lapis: `ps` 66 ms, `lsof`
  with 33 pids 21 ms, so the sweep is cheap.

## QA (on lapis after the stable deploy)

1. Deploy/install the merged build on lapis.
2. Run `opencode-modded-rust debug servers --all` (list) and
   `opencode-modded-rust debug servers --clean --all` to clear the historical
   backlog; confirm the count drops to zero.
3. Launch `ort` normally several times; confirm the first prompt appears in
   single-digit seconds even with a slow MCP/LSP endpoint, and that no new
   `serve` orphan (PPID=1) is left after quitting/killing a TUI.
4. Check `~/Library/Application Support/opencode/traces/tui.log` for the
   `BOOTSTRAP refresh budget exhausted` marker only when an endpoint is
   genuinely slow, not on every launch.

Residual gate: the non-Linux collector is compiled and its helpers are tested on
Linux, and the mac commands were measured directly, but the full macOS binary
path is validated by step 2–3 on lapis.

## Remaining gate (2026-12-10, agent-1 / matrillobase1)

- The fix is merged to `development` (#242 `238c08e`, #243 `f695fec`) but **no
  release has been cut and no machine runs it**: every installed binary predates
  the merges. mb1 `ort` is still v0.1.12 / `7ed64e`, which lacks the bounded
  bootstrap (#242), the portable reap/`--clean --all` (#242), and the message-diff
  persistence (#243). So the lapis ~1-min bootstrap and the BUG-093 write
  amplification are still live in shipped builds even though `development` is
  fixed.
- mb1 storage verified healthy after the one-time WAL reclaim: `opencode.db`
  17.6 MB, `opencode.db-wal` **absent**, `quick_check=ok`, `journal_mode=wal`,
  43 sessions / 5,240 messages preserved. With a small WAL, v0.1.12 no longer hits
  the connect-time `pool timed out` crash on mb1.
- Residual risk until a fixed build runs: v0.1.12 still has BUG-093 write
  amplification, so heavy use can regrow the WAL. Mitigation below.
- Next:
  1. **mb1 immediate relief (dev host, allowed):** `ort-build` from `development`
     (has #242/#243), launch `ort`, confirm single-digit first prompt and that the
     WAL stays small during a normal turn; reap the stale 5-day orphan
     (`serve --port 3187`, old `88e05` binary, PPID=1, no clients) via the new
     `debug servers --clean --all`.
  2. **Fleet permanent fix:** cut v0.1.13 from `development` (dev→main release PR,
     owner-gated), let `standards-deploy-ort-poll` deploy, then run the QA steps in
     the section above on lapis.
  3. **No session purge needed** for this defect; see BUG-093.

## mb1 verification — fixed build runs clean (2026-12-10, agent-1)

- Built from `development` (`25ad404`, includes #242/#243) via `ort-build`
  (`cargo build -p opencode-cli`, prebuilt native bundle): success in ~55 s.
  New binary `target/debug/opencode-modded-rust`; on the dev host `ort` launches
  this checkout build, so it now supersedes the installed v0.1.12.
- Reaped the stale 5-day orphan: `debug servers` flagged `pid=3337362
  orphaned=true` (old `88e05` binary, port 3187, no clients); `debug servers
  --clean` reaped it. The non-ORT `ollama serve` was correctly left untouched.
- Server smoke against the real ORT DB (`OPENCODE_DATA_DIR=…/opencode-ort`):
  `/health` ok in **4.84 s** (cold debug-build start), **no `pool timed out`**;
  WAL remained absent (0 B) before and after; DB 17.6 MB unchanged. This is the
  exact launch path that used to crash.
- Held per owner: release cut, fleet deploy, and lapis QA/TUI first-prompt timing.

## Release + deploy progress (2026-12-10, agent-1 / matrillobase1)

- Release PR **#244** (`development -> main`) merged to `main` at `796211c` under
  owner prod-deploy authorization; version bumped `0.1.12 -> 0.1.13`.
- Release workflow run `48631949768` (and auto-retries): **Linux build succeeds**,
  every **macOS `macos-15` job is cancelled** ("not acquired by Runner of type
  hosted"), so `publish` is skipped and **no `v0.1.13` release exists yet**. This is
  the same hosted-macOS shortage as `H-027`/`INFRA-018`. `release-retry.yml`
  (INFRA-017) is auto-retrying (attempt 3/6 in flight).
- Fleet control plane (`standards-deploy-ort-poll`, mb1) healthy and idle at
  `v0.1.12 7ed64e3`, not paused; it will deploy `v0.1.13` within ~5 min of publish.
- **Fleet still runs v0.1.12** until the macOS asset builds and `publish` succeeds;
  the BUG-092/BUG-093 fixes are not yet on any machine.
- Remaining: hosted macOS to succeed (auto-retry) or an owner decision on
  `INFRA-018` hardware / the decouple-publish invariant amendment. Then `lapis` QA.

## v0.1.13 released + deployed fleet-wide (2026-12-11, agent-1 / matrillobase1)

- Release PR **#246** (`development -> main`) merged; Release run `48718725470` on `main`
  **succeeded** and **`v0.1.13` is published** with `opencode-modded-rust-darwin-aarch64.tar.gz`
  + Linux assets, manifest, and notes.
- The hosted-macOS blocker is closed by **`INFRA-018`**: `release.yml` now falls back to the
  self-hosted `oizg-mac-1` runner (`[self-hosted, macOS, ARM64, oizg]`) when the hosted
  macOS leg fails; OIZG was separately proven to build the full macOS asset. This run hosted
  macOS had capacity, so the fallback stayed idle.
- `standards-deploy-ort-poll` deployed `v0.1.13` (`72ba5cf`). Report
  `standards-deploy-ort-20261211T052503Z.tsv`: **jasper, webapps, matrillobase1,
  matrillosub1, matrillosub2, j8rsxy, xp-farmer, panda-express — all `ok / verified`**;
  `disabled`/`pending` machines skipped.
- Remaining for this card: on-device `lapis`/macOS first-prompt timing QA against v0.1.13
  (steps above). The release/publish blocker itself is resolved.

## QA / Closeout — 2026-12-13 (owner, fleet-wide)

- Owner reports startup is now **2–10 s fleet-wide**, versus the up-to-~1 min
  regression this card was filed for, after the recent fixes.
- The bounded bootstrap (#242) and portable macOS collect/reap are shipped in
  `v0.1.13`+; every active machine was deployed and verified at that release.
- Current host check (`OIZG-REM-034`, macOS, installed `0.1.19`): 5 live TUIs
  each with exactly one `serve`, and every `serve` PPID is its own live TUI — no
  PPID-1 orphaned `serve` processes. The ORT WAL is bounded at ~4.1 MB.
- Disposition: **Fixed** per explicit owner direction; the owner accepted the
  2–10 s range as the closed state. Refile if startup regresses.
