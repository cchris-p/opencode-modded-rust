# Where We Left Off - 2026-12-06 19:53 EST

## Where We Left Off
The v0.1.9 release is shipped and fleet-deployed (`aa30164`); installed artifact
here is `v0.1.9`. `H-024`/`BUG-085` is closed out (verified on the released
artifact, card `done`, handoff archived). The v0.1.9 live-QA burst is held in
`qa` under the new 90-day shipped-unverified auto-close policy (auto-closes
2027-03-06 if no defect reported). **New this pass:** all `DECISION-*`
implementation is now gated behind two owner-only gates — `SCOPE-020` (ScopeMux
live-usage + owner QA) and `DECISION-019` (DECISION-CONFIRMATION, itself blocked
by `SCOPE-020`). When `SCOPE-020` passes, all ScopeMux cards move to `done`. No
cards are in `doing`.

## Needs Human Intervention
- **`SCOPE-020`** (ScopeMux live-usage + owner-QA gate): owner-only. Passing it
  closes all open ScopeMux cards and unblocks `DECISION-019`.
- **`DECISION-019`** (DECISION-CONFIRMATION): owner-only; blocked by `SCOPE-020`;
  blocks all `DECISION-*` implementation.
- `qa` lane staleness and `hold`/`refinement` staleness (see `bd --check-attention`):
  staleness flags only; owner QA/clearance required before ranking.
- `CLI-007` (`done`): "Needs post-merge QA" — surfaced, not auto-closed.

## Stale Handoffs
- **H-023** (boards-workflow streamlining): **partial** — `FEAT-082` §1 merged
  (PR #213, `b3e4761`). Open: `FEAT-082` §2-3 (claim+card banner; lifecycle
  auto-claim behind `STD-047`) and `DECISION-018` (blocked by the new gates).
  Not archive-ready.

## Doing Review
- No cards in `doing`.

## Recommended Order
1. **`BUG-082`** (orphaned local server processes) — clean, well-scoped P2 with a
   clear plan; safe standalone win while the decision gates sit with the owner.
   [quick win]
2. **`FEAT-082` section 2** (claim + card session-context banner) — dependency-free
   read surface; §3 stays blocked behind `STD-047`. [quick win]
3. **`BUG-050`** (permanent-allow config write failures) — needs a repro session
   with the owner (toast + server log) before the fix; intermittent. [needs repro]
4. **Gated (owner-only):** `SCOPE-020` -> `DECISION-019` -> then `DECISION-003`-`006`
   and the rest of the `DECISION-*` program. Do not start until both gates clear.

## Best Next Step
- **`BUG-082`** — the cleanest agent-actionable quick win now that `DECISION-*` is
  gated behind the owner-only `SCOPE-020`/`DECISION-019` gates. (The gates
  themselves are owner-driven.)

## Offer
- I can take `BUG-082` next (or `FEAT-082` §2), one at a time, and trim this file
  as each is done. Proceed? [awaiting your OK]

## Completed
- 2026-12-06: Closed out `H-024`/`BUG-085` (released-artifact QA PASSED ->
  `BUG-085` `done`, handoff archived).
- 2026-12-06: Established the 90-day shipped-unverified auto-close policy
  (`invariants/qa/README.md`) and applied it to the v0.1.9 live-QA burst.
- 2026-12-06: Created the decision-layer gates `SCOPE-020` and `DECISION-019`
  (block all `DECISION-*` implementation); stamped the gate on every `DECISION-*`
  card and the `DECISION-001` epic.

## Notes
- Session role: `agent-1` (where-left-off review + closeout + gate authoring).
- `bd --check-attention` surfaces `SCOPE-020` and `DECISION-019` as owner gates.
