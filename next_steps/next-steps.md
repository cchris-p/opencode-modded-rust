# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

The last delivered streams were **H-030 (Message Actions / Fork parity)** and **H-028
(Qwen tool-reliability shim set)**. H-030's 7 cards are `done` in the `done` lane and its
handoff is archived (commit `8bfc44a`). H-028's BUG-095/096/FUTURE-PROOFING-019 were
re-verified by the agent on the current build (`ort-qa.sh all` — ALL CHECKS PASSED),
promoted to `done`, and its handoff archived (commit `a29cee6`). The `doing` lane is
empty. The `qa` lane is still deep (107+ cards at `status: qa`). The decision-layer
program is hard-gated on the owner (`SCOPE-020` -> `DECISION-019`).

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused, do not auto-resume.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): parked 2026-12-10; §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.

## Blocked / Needs Refinement

- **FEAT-098 Real Revert** — NOT implementation-ready (card updated, commit `ac31976`). Per-step snapshots are computed but never persisted (`take_patches()` has no callers; `step_start_snapshot`/`step_finish_snapshot` are read but never written), `RevertManager::revert` tracks the current worktree instead of the message snapshot, and `SessionRevert` has no storage for truncated messages (no reliable undo). Recommended split: a prerequisite card that persists step snapshots, then FEAT-098. Needs owner OK to create the prerequisite card.

## Stale Handoffs

- **H-030**: archived; 7 cards moved `qa -> done` (commit `8bfc44a`).
- **H-028**: done + archived; QA re-verified, 3 cards promoted (commit `a29cee6`).
- **H-029**: implementation-complete (PR #265/#266), QA pending; manual checks are Linux/`mb1`-host specific, not runnable on this macOS checkout.
- **H-023**: blocked (DECISION gate + FEAT-082 hold); not a ready packet.

## Doing Review

- `doing` lane: empty.
- QA backlog: 107+ cards remain `status: qa` with no per-card verification in this pass — a program-level audit, not one step.

## Recommended Order

1. **BUG-084** — P1, unblocked, contained bug: pending question/permission prompt still renders as "thinking/running". Safe to implement next.
2. **INFRA-019** — P2, contained: `SCOPEMUX_SKIP_NATIVE_BUILD=1` test builds fail to link (`undefined project_context_*`). Quick win.
3. **FEAT-098 Real Revert** — P1 but blocked on the missing snapshot-persistence prerequisite; refine/split before implementation (needs owner OK to create the prerequisite card).
4. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* / workspace-intelligence program.

## Completed

- **H-030 closeout** — handoff archived, 7 done cards moved `qa -> done` (commit `8bfc44a`).
- **H-028 QA + closeout** — `ort-qa.sh all` ALL CHECKS PASSED on rebuilt current binary; BUG-095/096/FUTURE-PROOFING-019 promoted to `done`; handoff archived (commit `a29cee6`).
- **FEAT-098 readiness audit** — blocker grounded and recorded on the card (commit `ac31976`).

## Best Next Step

- **BUG-084** (contained P1) while FEAT-098 awaits its prerequisite split.

## Offer

- Continuing in order. Next: BUG-084, unless you'd rather refine/split FEAT-098 first.
