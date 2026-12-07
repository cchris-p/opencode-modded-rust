# Where We Left Off - 2026-12-06 19:53 EST

## Where We Left Off
The v0.1.9 release is shipped and fleet-deployed (`aa30164`); installed artifact
here is `v0.1.9`. `H-024`/`BUG-085` is closed out and the v0.1.9 live-QA burst is
held in `qa` under the 90-day shipped-unverified auto-close policy (auto-closes
2027-03-06). All `DECISION-*` implementation is gated behind two owner-only gates:
`SCOPE-020` (ScopeMux live-usage + QA) → `DECISION-019` (DECISION-CONFIRMATION).
**Active packet: `H-025`** — the runbook to reach `DECISION-*` implementation
readiness through those gates. No cards are in `doing`.

## Needs Human Intervention
- **`SCOPE-020`** (ScopeMux live-usage + owner-QA gate): owner-only. Passing it
  closes the eight open ScopeMux cards and unblocks `DECISION-019`.
- **`DECISION-019`** (DECISION-CONFIRMATION): owner-only; blocked by `SCOPE-020`;
  blocks all `DECISION-*` implementation.
- `qa`/`hold`/`refinement` staleness (see `bd --check-attention`): owner QA/clearance.
- `CLI-007` (`done`): "Needs post-merge QA" — surfaced, not auto-closed.

## Stale Handoffs
- **H-025** (decision implementation readiness): **active**, owner-gated. Use it to
  progress.
- **H-023** (boards-workflow streamlining): **partial** — `FEAT-082` §1 merged;
  §2-3 and `DECISION-018` remain (the latter gated). Not archive-ready.

## Doing Review
- No cards in `doing`.

## Recommended Order
1. **`H-025`** — execute the readiness runbook: prep `SCOPE-020` evidence, owner
   gate A (ScopeMux live QA), cascade ScopeMux cards, owner gate B
   (`DECISION-019` confirmation), reconcile `DECISION-003` to a first-PR spec.
2. **`FEAT-082` section 2** (claim + card session-context banner) — dependency-free
   read surface; §3 stays blocked behind `STD-047`. [quick win, secondary]
3. **`BUG-050`** (permanent-allow config write failures) — needs a repro session
   with the owner; intermittent. [needs repro]

## Best Next Step
- **`H-025`** — the handoff to `DECISION-*` implementation readiness. Its first
  agent step is preparing `SCOPE-020` evidence; the two owner gates pause it.

## Offer
- I can start `H-025` now (prep `SCOPE-020` evidence and surface owner gate A),
  then trim this file as it progresses. Proceed? [awaiting your OK]

## Completed
- 2026-12-06: Closed out `H-024`/`BUG-085` (released-artifact QA PASSED).
- 2026-12-06: Established the 90-day shipped-unverified auto-close policy and
  applied it to the v0.1.9 burst.
- 2026-12-06: Created gates `SCOPE-020` and `DECISION-019`; stamped the gate on
  every `DECISION-*` card and the `DECISION-001` epic.
- 2026-12-06: Authored `H-025` (decision implementation readiness runbook).

## Notes
- Session role: `agent-1` (where-left-off + gate authoring + handoff).
