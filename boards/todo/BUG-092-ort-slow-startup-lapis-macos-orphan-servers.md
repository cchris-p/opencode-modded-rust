---
id: "BUG-092"
title: "ORT startup takes up to ~1 min on lapis (macOS); orphaned serve processes accumulate because BUG-082 reap is Linux-only"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
created: "2026-12-10"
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
