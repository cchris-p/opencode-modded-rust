# Where We Left Off - 2026-12-15 17:12 EST

## Where We Left Off

**BUG-111 is implemented and merged** (PR #276, merge `2cabd42`): child `task`
subagent permission asks now install the shared ask callback, evaluate agent +
derived subagent rules, park until answered, surface on the parent via
descendant-inclusive `GET /session/{id}/permission` + ancestor `session.updated`
broadcasts, and appear in the TUI. Local verification: cargo fmt clean,
opencode-server 101 tests + opencode-tui 325 tests pass, `scripts/qa/ort-qa.sh
all` ALL CHECKS PASSED (including new `child-permission-pause` and
`tui-child-permission-pause`). Card is in `qa` with the QA evidence recorded.
`doing` is empty; `qa` holds the 106-card backlog; decision-layer work remains
owner-gated.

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

1. **QA-lane audit** — triage the 106 `qa` cards for done-but-unmoved vs truly pending (start with H-029's `BUG-102`/`BUG-103`; BUG-111 has full QA evidence).
2. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.
3. **BUG-098** — P3 quick win: stop non-Ollama runs printing an Ollama probe failure (`boards/todo/BUG-098-...`).

## Best Next Step

- **QA-lane audit**: classify the 105 `qa` cards and identify done-but-unmoved work.

## Completed

- **BUG-111 child permission ask parity** (2026-12-15): merged in PR #276 (`2cabd42`); all tests + `ort-qa.sh all` PASS; card in `qa` with QA evidence.
- **BUG-084 parity evaluation** (2026-12-15): QA pause checks PASS; card moved to `done`; follow-up **BUG-111** filed.
- **H-030 closeout** (`8bfc44a`), **H-028 QA + closeout** (`a29cee6`), **INFRA-019 fix** (`580100f`).
- **Revert declined + fully removed**, all tests + `ort-qa.sh all` PASS (`4eb4b43`, `0fe96c7`, `062f02a`).

## Offer

- Want me to take these in order, one at a time? Next up is the QA-lane audit; I will trim this file after each step. [awaiting your OK]
