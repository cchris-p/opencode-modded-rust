# Where We Left Off - 2026-12-11

## Where We Left Off
The v0.1.13 release blocker is resolved and the two QA-lane cards are closed:

- **`INFRA-018`** (`done`) — self-hosted `oizg-mac-1` macOS fallback verified;
  `v0.1.13` published (PR #246, Release `48718725470`) and deployed fleet-wide
  (`72ba5cf`, all `ok / verified`).
- **`FUTURE-PROOFING-018`** (`done`) — TUI tok/s footer owner-QA'd; emitter merged
  in PR #235.
- **`STD-199`** in `~/standards` is now **implemented and in `qa`** (PR #39,
  `dad1c5d`): ORT perf delta collection, standalone `perf_samples` /
  `perf_ingest` / `perf_rollups` tables, `perf query` / `perf rollup`, and a
  `standards-sync` rollup step. 156 tests pass (9 new).

## Handoff Archival Audit (2026-12-11)
`H-027` and **`H-026`** are archived. Two handoffs still cannot be archived:

- **`H-023`** — `FEAT-082` §2/§3 parked pending an owner refinement pass;
  `DECISION-011/018` still `todo`. → not done.
- **`H-025`** — `SCOPE-020` + `DECISION-019` + `DECISION-003..006` owner-gated in
  `todo`. → not done.

`H-026` completed: `FUTURE-PROOFING-018` and `STD-199` both `done`; the archive
holds real perf samples (`perf_samples=12`, `perf_rollups=11`) and
`perf-rollup.md` is populated.

## Per-Machine Sync Issues (2026-12-11 fleet pass: 4 pass / 4 skip / 4 blocker)
- **`j8rsxy`** — uncommitted `~/standards` changes → refused git pull, ran the
  old archive CLI (no perf), archive sync blocked. Needs the owner to commit or
  stash the changes, then a clean sync.
- **`xp-farmer`** — untracked `links.txt.idm-queued.txt` in `~/standards` →
  refused git pull; archive shipped vanilla only (old CLI). Same fix.
- **`jasper`** — archive SSH exit 255 (known VPN/kill-switch reachability,
  `STD-028`). Investigate the VPN profile; no code issue.
- **`panda-express`** — unreachable (expected Windows/WSL sleep).
- **CaveHouse has no git** — apply archive code changes by copying
  `session-archive/` there; done this pass (backup
  `session-archive.bak-20261211T095848Z`). Do not run two `--apply-all` passes
  at once (index lock contention was seen from another host running old code).

## Needs Human Intervention
- **`SCOPE-020` -> `DECISION-019`** — owner ScopeMux live-usage/QA gate, then
  DECISION confirmation; blocks all `DECISION-*` (`H-025`).
- **`FEAT-082` refinement** — owner-parked §2/§3 pending a session-data
  refinement pass (`H-023`).
- **Dirty `~/standards` checkouts on `j8rsxy`/`xp-farmer`** — owner commit/stash
  so those machines can pick up the perf sync.
- Stale `qa`/`hold`/`refinement` cards (`bd -ca`): owner QA/clearance.

## Doing Review
- No cards in `doing`. Active frontier is the decision-layer owner gates and the
  `FEAT-082` refinement.

## Recommended Order
1. **Unblock `j8rsxy`/`xp-farmer`** — commit/stash their `~/standards` changes,
   then a clean `standards-sync --apply-all` so their ORT perf deltas ship.
2. **`jasper` VPN check** — confirm the archive SSH path works under its VPN
   profile (`STD-028`); then it syncs like the rest.
3. **`FEAT-082` refinement** — refine the boards surface, unblock §2/§3 (`H-023`).
4. **Owner gates** — pass `SCOPE-020` then `DECISION-019` (`H-025`).

## Best Next Step
- Clear the two dirty `~/standards` checkouts (`j8rsxy`, `xp-farmer`), then rerun
  the fleet sync so every ORT machine ships perf deltas. The product work is
  otherwise waiting on owner gates/refinement.

## Completed
- 2026-12-11: `STD-199` perf ingest/rollup validated on the real archive
  (`perf_samples=12`, `perf_ingest=3`, `perf_rollups=11`, report written); card
  `done`; `H-026` archived.
- 2026-12-11: `STD-199` implemented (PR #39) + field-allowlist hardening
  (`979077a`).
- 2026-12-11: `INFRA-018` and `FUTURE-PROOFING-018` QA-passed and moved to `done`;
  `v0.1.13` published and deployed fleet-wide (`72ba5cf`).
- 2026-12-10: Archived superseded `H-027`.
- 2026-12-10: `BUG-092`/`BUG-093` fixed builds merged, released in v0.1.13,
  deployed.

## Notes
- Session role: `agent-1`.
- The report generator writes `<archive-root>/perf-rollup.md` by default and
  accepts `--report <path>` to also write a checkout copy for committing.
