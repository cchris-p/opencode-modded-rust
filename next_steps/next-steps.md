# Where We Left Off - 2026-12-06 19:53 EST

## Where We Left Off
The v0.1.9 release is shipped and fleet-deployed (`aa30164`); installed artifact
here is `v0.1.9`. This pass closed out the last human-gated handoff: `BUG-085`
(settings back-navigation) was verified against the **released artifact** and
moved to `done`, and `H-024` was archived. The v0.1.9 live-QA burst is
intentionally **held in `qa`** under a new 90-day shipped-unverified auto-close
policy (see `invariants/qa/README.md`) — it is not addressed until a defect is
reported, and auto-closes to `done` on 2027-03-06 if none is. No cards are in
`doing`. The P1 decision-layer substrate (`DECISION-003`-`006`) is still
unstarted.

## Needs Human Intervention
- `qa` lane staleness (most cards untouched since 2026-10-23) and `hold`/
  `refinement` staleness (`BUG-035`, `CLI-002`, `CLI-009`, `FEAT-036`,
  `FEAT-062`, `RESEARCH-002`, `START-020`-`024`, `DECISION-001`, `EPIC-001`,
  `FUTURE-PROOFING-001`/`013`, `SKILLS-002`/`004`, `START-029`): staleness flags
  only; owner QA/clearance required before ranking. See `bd --check-attention`.
- `CLI-007` (`done`): "Needs post-merge QA" — surfaced, not auto-closed.

## Stale Handoffs
- **H-024** (BUG-085): **archived** — release gate satisfied by v0.1.9; BUG-085
  verified on the released artifact and moved to `done`.
- **H-023** (boards-workflow streamlining): **partial** — `FEAT-082` §1 merged
  (PR #213, `b3e4761`). Open: `FEAT-082` §2-3 (claim+card banner; lifecycle
  auto-claim behind `STD-047`) and `DECISION-018` (needs the `DECISION-003`-`006`
  substrate). Still the coherent packet for boards work; not archive-ready.

## Doing Review
- No cards in `doing`.

## Recommended Order
1. **`DECISION-003` -> `DECISION-004` -> `DECISION-005` -> `DECISION-006`**
   substrate chain — P1 foundational unblocker for the whole decision layer and
   for `DECISION-018` (the deferred half of H-023).
2. **`FEAT-082` section 2** (claim + card session-context banner) — dependency-free
   slice; section 3 stays blocked behind `STD-047`. [quick win]
3. **`BUG-082`** (orphaned local server processes) and **`BUG-050`**
   (permanent-allow config write failures) — independent P2 bugs. [quick wins]
4. **`DECISION-018`** (Jev board-task classification, advisory) — only after the
   substrate; shadow-mode on the ~200-card holdout before promotion past
   `advisory`.

## Best Next Step
- **`DECISION-003`** — the P1 substrate unblocker that releases the decision-layer
  chain (including the deferred `DECISION-018` half of H-023). Pending your choice
  after reviewing points 3-6 above.

## Offer
- I can take these in order, one at a time, and trim this file as each is done.
  Proceed? [awaiting your OK]

## Completed
- 2026-12-06: Closed out `H-024`/`BUG-085` — ran
  `scripts/qa/ort-qa-tui-settings-back.sh` against the released v0.1.9 artifact
  (`QA_BIN=~/.local/share/ort/bin/current/opencode-modded-rust`) -> PASSED;
  moved `BUG-085` to `done` (Fixed); archived `H-024`.
- 2026-12-06: Established the **90-day shipped-unverified auto-close** policy in
  `invariants/qa/README.md`; applied it to the v0.1.9 live-QA burst (`BUG-079`,
  `BUG-088`, `FEAT-087`, `BUG-087`, `interrupt-does-not-stop-deepseek-thinking`),
  which stays in `qa` until a reported defect or 2027-03-06.

## Notes
- Session role: `agent-1` (where-left-off review + closeout).
- `bd --check-attention` still flags the large stale `qa`/`hold`/`refinement` set;
  surfaced, not auto-resumed.
