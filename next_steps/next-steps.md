# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

This session closed three streams and unblocked a fourth. **H-030 (Message
Actions / Fork parity)** cards are `done` and its handoff is archived (`8bfc44a`).
**H-028 (Qwen tool-reliability shim set)** was re-verified by the agent on a rebuilt
current binary (`ort-qa.sh all` ALL CHECKS PASSED), its 3 cards promoted to `done`,
handoff archived (`a29cee6`). **INFRA-019** was fixed: `SCOPEMUX_SKIP_NATIVE_BUILD`
now auto-links the cached prebuilt bundle so `cargo test` links, with an actionable
no-cache warning (`580100f`, card in `qa`). **FEAT-099** (the FEAT-098 prerequisite)
was built: real revert now has per-step snapshot data persisted on tool-call messages
(`4393345`, card in `qa`). `doing` is empty; the `qa` lane remains deep (107+ cards).
The decision-layer program is hard-gated on the owner (`SCOPE-020` -> `DECISION-019`).

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.

## Unblocked / Next Design

- **FEAT-098 Real Revert** — the snapshot prerequisite is delivered (`FEAT-099`).
  Remaining work: wire the route through `RevertManager` using the persisted
  `step_start_snapshot` / `snapshot_files`, apply reverse patches, truncate, store
  truncated messages + pre-revert snapshot for `/redo`, populate the diff preview,
  restore the `Revert` label, and add a file-changing revert/redo QA check. One
  design decision remains: how `SessionRevert` stores truncated messages for redo.

## Stale Handoffs

- **H-030**: archived; 7 cards moved `qa -> done` (`8bfc44a`).
- **H-028**: done + archived; QA re-verified, 3 cards promoted (`a29cee6`).
- **H-029**: implementation-complete (PR #265/#266), QA pending; linux/`mb1`-host specific.
- **H-023**: blocked (DECISION gate + FEAT-082 hold).

## Doing Review

- `doing` lane: empty.
- QA backlog: 107+ cards at `status: qa` with no per-card verification in this pass — a program-level audit.

## Recommended Order

1. **FEAT-098 Real Revert** — now unblocked by `FEAT-099`; implement the revert route + truncation + diff preview + `/redo` storage, and fail the QA gate if a file-changing turn cannot revert+redo.
2. **BUG-084** — P1 display/state honesty recurrence; deep (live repro, descendant permission aggregation, subagent permission callback, pending-sync-while-running).
3. **QA-lane audit** — triage 107 `qa` cards for done-but-unmoved vs truly pending.
4. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.

## Completed

- **H-030 closeout** — archived, 7 cards `qa -> done` (`8bfc44a`).
- **H-028 QA + closeout** — `ort-qa.sh all` ALL CHECKS PASSED; 3 cards `done`; archived (`a29cee6`).
- **FEAT-098 readiness audit** — blocker grounded and recorded (`ac31976`).
- **INFRA-019 fix** — auto-link cached prebuilt on skip; actionable warning; docs updated (`580100f`, in `qa`).
- **FEAT-099 prerequisite** — per-step snapshot persistence on tool-call messages + round-trip revert test (`4393345`, in `qa`).

## Best Next Step

- **Implement FEAT-098 Real Revert** now that snapshots are persisted. Decide the
  `SessionRevert` truncated-message storage first, then wire route + TUI + `/redo`
  and the QA check.

## Offer

- Continue with FEAT-098, or switch to BUG-084 / QA-lane triage. [awaiting your pick]
