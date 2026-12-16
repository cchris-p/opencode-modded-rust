# Where We Left Off - 2026-12-15 18:05 EST

## Where We Left Off

**QA-lane audit completed** (`work-logs/2026-12-15-qa-lane-audit.md`): all 106
`qa` cards classified. 18 evidence-complete cards promoted `qa` -> `done`
(incl. H-029's `BUG-102`, plus `BUG-111`, `BUG-063`, `BUG-041`, `BUG-048`,
`BUG-072`, `BUG-031`, `FEAT-067`, `LSP-002`, `QA-002`, `QA-003`, `INFRA-012`,
`INFRA-015`, `INFRA-019`, `FUTURE-PROOFING-002`, `FEAT-040/043/044`). Remaining
buckets: 28 owner/live-QA pending, 57 agent-QA pending, 2 needs-work
(`BUG-087`, `BUG-044`), 1 owner hold (`BUG-059`). `qa` now holds **88** cards;
`doing` is empty; decision-layer work remains owner-gated.

## Needs Human Intervention

- **SCOPE-020** (todo): `attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"` — paused.
- **DECISION-019** (todo): `attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"` — paused.
- **FEAT-082** (hold): §2/§3 need a refinement pass. Do not start §2.
- **H-025** (handoff, `needs_human`): owner-only ScopeMux gate — blocked.
- **H-023** (handoff): partial — `DECISION-018` blocked on decision-layer substrate; `FEAT-082` §2-3 blocked on `STD-047`.

## Stale Handoffs

- **H-029** (session resource containment): `partial` — `BUG-102` promoted `done`; `BUG-103` still in `qa` for its interactive TUI bound-breach/resume-hint gate on mb1 (90-day backstop 2027-03-12). Not archive-ready until `BUG-103` leaves `qa`.
- **H-023** (boards-workflow streamlining): `partial`.
- **H-025** (decision-layer readiness): `not-started`, `needs_human`.
- No archive-ready handoffs are waiting.

## Doing Review

- `doing` lane: empty.
- QA backlog: **88** cards at `status: qa` — full triage in `work-logs/2026-12-15-qa-lane-audit.md`.

## Recommended Order

1. **Human gate** — SCOPE-020 -> DECISION-019 unblocks the DECISION-* program.
2. **BUG-098** — P3 quick win: stop non-Ollama runs printing an Ollama probe failure (`boards/todo/BUG-098-...`).
3. **Agent-QA quick wins** — close deterministic pending gates from the audit: `INFRA-013` (stable/preview dry-run evidence), `INFRA-014` (rollback simulation), `BUG-110` (two-server sustained run), `DECISION-002` (code-location check).

## Best Next Step

- **Owner human gate** for SCOPE-020 -> DECISION-019; agent can meanwhile take **BUG-098** or the agent-QA quick wins listed above.

## Completed

- **QA-lane audit** (2026-12-15): 18 done-but-unmoved cards promoted to `done`; full classification in `work-logs/2026-12-15-qa-lane-audit.md`.
- **BUG-111 child permission ask parity** (2026-12-15): merged in PR #276 (`2cabd42`); all tests + `ort-qa.sh all` PASS; promoted `qa` -> `done` in the audit.
- **BUG-084 parity evaluation** (2026-12-15): QA pause checks PASS; card moved to `done`; follow-up **BUG-111** filed.
- **H-030 closeout** (`8bfc44a`), **H-028 QA + closeout** (`a29cee6`), **INFRA-019 fix** (`580100f`).
- **Revert declined + fully removed**, all tests + `ort-qa.sh all` PASS (`4eb4b43`, `0fe96c7`, `062f02a`).

## Offer

- Next up is the owner human gate; agent-side quick wins are listed in Recommended Order.
