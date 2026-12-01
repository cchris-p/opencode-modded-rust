# Where We Left Off - 2026-12-01 12:36 EST

## Where We Left Off
Since the last review (2026-11-25) three merges landed on `development`:
`TUI-002`/`TUI-003` (paste summary + `@file` styling, PR #211), `FEAT-083`
(queued-prompt acknowledgement, PR #212, 2026-11-30), and the `BUG-076`
context-overflow fix (HEAD `4d81540`, 2026-12-01). All are in `qa` awaiting live
QA. The only live handoff is `H-023` (boards-workflow streamlining, status
`ready`, created/refined 2026-11-29, nothing implemented yet). No cards are in
`doing`. The queue is dominated by the stale `qa` lane (~77 cards) and the `todo`
backlog (~54 cards). The decision-layer substrate (`DECISION-003`-`006`) is
still `todo`, so `DECISION-018` (Jev board classification) remains blocked behind
it; `FEAT-082` (board-aware ORT `bd` tool) is parallel-safe.

## Needs Human Intervention
Staleness/attention flags only (no explicit `attention:` reasons beyond lane age);
do not auto-resume:
- Recent merges awaiting live QA: `TUI-001`, `TUI-002`, `TUI-003`, `FEAT-083`,
  `BUG-076`, plus `BUG-074`, `BUG-058`, `BUG-056`.
- Deployment cards in `qa` (`INFRA-009/010/011/012/013/014/015`, `INFRA-017`):
  owner QA sweep; watch the first automatic `main` release→deploy run.
- `qa` lane overall (~77 cards, most no activity since 2026-10-23): needs an
  owner QA sweep or batch closeout. `bd --check-attention` lists them.
- `hold`/`refinement` stale items (`BUG-035`, `BUG-057`, `CLI-002`, `CLI-009`,
  `FEAT-036`, `FEAT-062`, `RESEARCH-002`, `START-020`-`024`, `DECISION-001`,
  `EPIC-001`, `FUTURE-PROOFING-001/013`, `SKILLS-002/004`, `START-029`): flags are
  staleness, not explicit human reasons; owner clearance required before ranking.

## Stale Handoffs
- `H-023` (boards-workflow streamlining): `partial`/not-started -> still the best
  next execution packet, not archive-ready. Covers `DECISION-011`, `DECISION-018`,
  `FEAT-082`. `FEAT-082` is parallel-safe; `DECISION-018` needs the
  `DECISION-003`-`006` substrate first.
- No archive-ready handoffs; `handoffs/archive/` is already populated.

## Doing Review
- No cards in `doing`.

## Recommended Order
1. `H-023` -> `FEAT-082` (board-aware ORT `bd` tool + card-aware claims) - the
   live handoff's parallel-safe first slice; refined P2; read-only board surface +
   claim binding do not need the decision engine.
2. `DECISION-003` (engine-neutral decision boundary + registry) - P1 foundational
   unblocker for the whole decision layer and for `DECISION-018`.
3. `DECISION-004` -> `DECISION-005` -> `DECISION-006` (engine client, shadow log,
   eval harness) - substrate chain gating `DECISION-018`.
4. `DECISION-018` (Jev board-task classification, advisory) - after the substrate;
   shadow-mode on the ~200-card holdout before any promotion past `advisory`.
5. `BUG-050` (permanent-allow config write failures) - independent P2 bug; [quick
   win] if you want a small standalone fix between larger items.
6. Owner QA sweep - human gate; close out the recently merged `qa` cards.

## Best Next Step
- Start `H-023` with `FEAT-082` because the handoff already packages coherent
  work, `FEAT-082` is refined and parallel-safe, and it does not wait on the
  decision substrate. Follow with the `DECISION-003` P1 substrate chain.

## Offer
- I can execute these in order, one at a time (starting with `FEAT-082` via
  `board-item-to-pr`) and trim this file as each is done. Proceed? [awaiting your OK]

## Notes
- `agent_roles.py list` shows `agent-1` held by a different live session
  (`ses_dd07102a0ffe6scom3jcJHuBJB`, pid 2808182) than this session
  (`ses_dcd537869ffeLQHDIsAZYz55FD`, pid 2967949); claim was refused. This is a
  read-only review, so no write scope was duplicated, but the identity mismatch
  is the known `STD-047` claiming-friction defect.
