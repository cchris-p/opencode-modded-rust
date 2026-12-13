# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

**Real Revert is declined** (owner workflow is Fork/Copy, not revert). The board items
are archived and the language is deprecated. Message Actions is now **Copy** and **Fork**
only: the "Rewind prompt" action was removed (commit `4eb4b43`) and `scripts/qa/ort-qa-tui-mouse`
PASSES on the rebuilt binary. The FEAT-099 snapshot persistence was removed from the live
loop (it existed only for revert). Board housekeeping (commit `0fe96c7`): FEAT-098 + FEAT-099
archived; FEAT-095, BUG-108, FEAT-097 carry a deprecation note. Earlier this session: H-030
closed (`8bfc44a`), H-028 QA'd + closed (`a29cee6`), INFRA-019 fixed (`580100f`, in `qa`).
`doing` is empty; the `qa` lane is still deep. The decision layer is owner-gated
(`SCOPE-020` -> `DECISION-019`).

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.

## Optional Cleanup (dead revert plumbing)

Revert is gone from the UI, but unused machinery remains and can be removed in a
follow-up if you want: `POST /session/{id}/revert` + `clear_session_revert`,
`RevertManager` (`crates/opencode-session/src/revert.rs`), `Snapshot` snapshot repo
(`crates/opencode-session/src/snapshot.rs`), the TUI `revert_card.rs` renderer, and the
`/undo` + `/redo` prompt-rewind/resubmit commands. Flagged, not removed (larger blast
radius; some are referenced by tests).

## Stale Handoffs

- **H-030**: archived; 7 cards moved `qa -> done` (`8bfc44a`).
- **H-028**: done + archived; QA re-verified (`a29cee6`).
- **H-029**: implementation-complete (PR #265/#266), QA pending; Linux/`mb1`-host specific.
- **H-023**: blocked (DECISION gate + FEAT-082 hold).

## Doing Review

- `doing` lane: empty.
- QA backlog: 100+ cards at `status: qa` with no per-card verification in this pass — a program-level audit.

## Recommended Order

1. **QA-lane audit** — triage the `qa` cards for done-but-unmoved vs truly pending; revert removal also leaves a few now-obsolete QA references to clean.
2. **Optional revert-plumbing cleanup** — remove the dead route/RevertManager/snapshot/revert_card and `/undo`+`/redo` if you confirm (see above).
3. **BUG-084** — P1 display/state honesty recurrence; deep (live repro, descendant permission aggregation, subagent permission callback, pending-sync-while-running).
4. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.

## Completed

- **H-030 closeout** — archived, 7 cards `qa -> done` (`8bfc44a`).
- **H-028 QA + closeout** — `ort-qa.sh all` ALL CHECKS PASSED; 3 cards `done`; archived (`a29cee6`).
- **INFRA-019 fix** — auto-link cached prebuilt on skip; actionable warning; docs updated (`580100f`, in `qa`).
- **Revert declined** — FEAT-098/FEAT-099 archived; FEAT-099 code removed; "Rewind prompt" dropped from menu (Copy+Fork only); tui-mouse PASSES (`4eb4b43`, `0fe96c7`).

## Best Next Step

- **Triage the QA lane** (and optionally confirm the dead-revert-plumbing cleanup). The
  revert decision is fully closed on the board and in the UI.

## Offer

- Want me to remove the dead revert plumbing + `/undo`/`/redo`, or start the QA-lane triage? [awaiting your pick]
