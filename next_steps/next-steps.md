# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

The last delivered streams were **H-030 (Message Actions / Fork parity)** and **H-028
(Qwen tool-reliability shim set)**. H-030's 7 cards are `done` in the `done` lane and its
handoff is archived (commit `8bfc44a`). H-028's BUG-095/096/FUTURE-PROOFING-019 were
re-verified by the agent on the current build (`ort-qa.sh all` — ALL CHECKS PASSED),
promoted to `done`, and its handoff archived (commit `a29cee6`). The `doing` lane is
empty. The `qa` lane is still deep (107+ cards at `status: qa`), so verification has
outrun implementation. The decision-layer program is hard-gated on the owner
(`SCOPE-020` -> `DECISION-019`), so it is not startable now.

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused, do not auto-resume.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): parked 2026-12-10; §2/§3 need a refinement pass reviewing OpenCode session data before any work. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux live-usage + QA sign-off, then DECISION-019 — blocked, not ordinary next work.

## Stale Handoffs

- **H-030** (Message Actions/Fork parity): **archived**; 7 cards moved `qa -> done` (commit `8bfc44a`).
- **H-028** (Qwen tool-reliability shim set): **done + archived**; QA re-verified on current build, 3 cards promoted to `done` (commit `a29cee6`).
- **H-029** (Session resource containment): `status: ready`, but BUG-102 (PR #265) and BUG-103 (PR #266) are already merged and in `qa` -> **implementation-complete, QA pending**; the remaining manual checks are Linux/`mb1`-host specific (PDEATHSIG, OOM bound), so not runnable on this macOS checkout.
- **H-023** (Boards-workflow streamlining): `status: ready`, but its items (DECISION-011, DECISION-018) are blocked by the decision gate and FEAT-082 is on hold -> **blocked, not a ready packet**; do not treat as next work.

## Doing Review

- `doing` lane: empty. Nothing in progress to resume.
- QA drift from H-030 and H-028 is resolved.
- QA backlog: 107+ cards remain `status: qa` with no per-card verification recorded in this pass. This is a program-level audit, not a single next step.

## Recommended Order

1. **Implement FEAT-098 Real Revert** — P1, unblocked, fresh follow-up to BUG-108; snapshot/revert plumbing already exists, the route just bypasses `RevertManager`. Best real implementation step.
2. **BUG-084** P1 (pending question/permission still renders as "running") and **INFRA-019** P2 (`SCOPEMUX_SKIP_NATIVE_BUILD` link failure) — unblocked cleanup/bug wins.
3. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the entire DECISION-* / workspace-intelligence program; cannot proceed without owner sign-off.

## Completed

- **H-030 closeout** — handoff archived, 7 done cards moved `qa -> done` (commit `8bfc44a`).
- **H-028 QA + closeout** — `ort-qa.sh all` ALL CHECKS PASSED on rebuilt current binary; BUG-095/096/FUTURE-PROOFING-019 promoted to `done`; handoff archived (commit `a29cee6`).

## Best Next Step

- **Implement FEAT-098 Real Revert** — the last merged message-action follow-up, now unblocked and implementation-ready.

## Offer

- Continuing in order, one at a time, trimming this file as each is done. Next: FEAT-098.
