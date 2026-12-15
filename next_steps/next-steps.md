# Where We Left Off - 2026-12-15 13:17 EST

## Where We Left Off

Completed the **BUG-084 parity evaluation** against vanilla `dev` at
`f54ce313b99a6661d7758ad042f7a6e05c8e0972` (checkout provisioned at
`$HOME/repos/opencode-modded`). All four pause QA checks PASS; checks #1-#2 pass,
#3/#5/#6 are vanilla-identical or behaviorally equivalent, and the one remaining
divergence (#4: child `task` permission asks auto-approve) is tracked as
**BUG-111**. BUG-084 moved to `done`. `doing` is still empty; `qa` holds 105
cards; decision-layer work remains owner-gated.

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.
- **H-023** (handoff): partial — `DECISION-018` blocked on decision-layer substrate; `FEAT-082` §2-3 blocked on `STD-047`.

## Stale Handoffs

- **H-029** (session resource containment): `in-progress` — implementation merged (PR #265/#266), QA pending on Linux/mb1; not archive-ready until `BUG-102`/`BUG-103` leave `qa`.
- **H-023** (boards-workflow streamlining): `partial`.
- **H-025** (decision-layer readiness): `not-started`, `needs_human`.
- No archive-ready handoffs are waiting.

## Doing Review

- `doing` lane: empty.
- QA backlog: 105 cards at `status: qa` — includes BUG-102/BUG-103 and the 2026-12-13 QA cluster.

## Recommended Order

1. **QA-lane audit** — triage the 105 `qa` cards for done-but-unmoved vs truly pending (start with H-029's `BUG-102`/`BUG-103`).
2. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.
3. **BUG-111** — child task permission ask parity (new follow-up from BUG-084).
4. **BUG-098** — P3 quick win: stop non-Ollama runs printing an Ollama probe failure (`boards/todo/BUG-098-...`).

## Best Next Step

- **QA-lane audit**: classify the 105 `qa` cards and identify done-but-unmoved work.

## Completed

- **BUG-084 parity evaluation** (2026-12-15): QA pause checks PASS; card moved to `done`; follow-up **BUG-111** filed (`boards/todo/BUG-111-child-task-permission-asks-auto-approve.md`).
- **H-030 closeout** (`8bfc44a`), **H-028 QA + closeout** (`a29cee6`), **INFRA-019 fix** (`580100f`).
- **Revert declined + fully removed**, all tests + `ort-qa.sh all` PASS (`4eb4b43`, `0fe96c7`, `062f02a`).

## Offer

- Want me to take these in order, one at a time? Next up is the QA-lane audit; I will trim this file after each step. [awaiting your OK]
