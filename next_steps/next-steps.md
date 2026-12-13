# Where We Left Off - 2026-12-13 14:00 EST

## Where We Left Off

The last delivered stream was **H-030 (Message Actions / Fork parity rework)**. All
gates merged to `development` today (PR #272 `8cdd36f`, #273 `a6f36cc`, #274 `b572537`,
closeout #275) and the local TUI mouse gate (`scripts/qa/ort-qa.sh tui-mouse`) passes.
BUG-106/107/108, FEAT-096/097, QA-005 and FEAT-095 are all `status: done`, but the seven
cards and the H-030 handoff have not been moved/archived yet, so the board still shows
them in `qa`. The `doing` lane is empty. The `qa` lane is very deep (114 cards, 107 still
`status: qa`), so verification has outrun implementation. The decision-layer program is
hard-gated on the owner (`SCOPE-020` -> `DECISION-019`), so it is not startable now.

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused, do not auto-resume.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): parked 2026-12-10; §2/§3 need a refinement pass reviewing OpenCode session data before any work. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux live-usage + QA sign-off, then DECISION-019 — blocked, not ordinary next work.

## Stale Handoffs

- **H-030** (Message Actions/Fork parity): `status: done`, all gates merged + locally verified 2026-12-13 -> **archive-ready**; archive to `handoffs/archive/` once you give the OK.
- **H-028** (Qwen tool-reliability shim set): `status: qa`; BUG-095/096/FUTURE-PROOFING-019 all merged and sitting in `qa` -> **partial/in-progress**, next step is QA on the merged `development` build, not new code.
- **H-029** (Session resource containment): `status: ready`, but BUG-102 (PR #265) and BUG-103 (PR #266) are already merged and in `qa` -> **implementation-complete, QA pending**; the remaining manual checks are Linux/`mb1`-host specific (PDEATHSIG, OOM bound), so not runnable on this macOS checkout.
- **H-023** (Boards-workflow streamlining): `status: ready`, but its items (DECISION-011, DECISION-018) are blocked by the decision gate and FEAT-082 is on hold -> **blocked, not a ready packet**; do not treat as next work.

## Doing Review

- `doing` lane: empty. Nothing in progress to resume.
- QA drift: 7 cards are `status: done` but still physically in `boards/qa/` — BUG-106, BUG-107, BUG-108, FEAT-096, FEAT-097, QA-005, and `message-actions-menu-and-fork-parity` (FEAT-095). These are the H-030 set; move them `qa -> done`.
- QA backlog: 107 cards remain `status: qa` with no per-card verification recorded in this pass. This is a program-level audit, not a single next step.

## Recommended Order

1. **Close out H-030** — archive `handoffs/H-030-...md` and move the 7 done cards from `qa` to `done` (board drift from today's merge). Quick win; needs your OK to move/archive.
2. **Verify H-028 Qwen shim set** — run `ort-self-qa` on the merged `development` build for BUG-095/096/FUTURE-PROOFING-019 and record evidence; promote or file residuals. (H-029 QA stays pending a Linux `mb1` host.)
3. **Implement FEAT-098 Real Revert** — P1, unblocked, fresh follow-up to BUG-108; snapshot/revert plumbing already exists, the route just bypasses `RevertManager`. Best real implementation step.
4. **BUG-084** P1 (pending question/permission still renders as "running") and **INFRA-019** P2 (`SCOPEMUX_SKIP_NATIVE_BUILD` link failure) — unblocked cleanup/bug wins.
5. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the entire DECISION-* / workspace-intelligence program; cannot proceed without owner sign-off.

## Best Next Step

- **Close out H-030 first** (archive handoff + `qa -> done` on its 7 cards), because the work is already merged and only bookkeeping remains; then start **FEAT-098 Real Revert** as the next real implementation while H-028 QA runs.

## Offer

- I can execute these in order, one at a time, trimming this file as each is done. Start with the H-030 closeout? [awaiting your OK]
