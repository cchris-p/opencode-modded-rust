---
id: "DECISION-018"
title: "Board-task classification gate (Jev)"
priority: "P2"
type: "feature"
area: "DECISION"
spec: "wiki/decision-layer.md"
status: "todo"
created: "2026-11-29"
---

# Board-task classification gate (Jev)

## Summary

Add a **board/task classification** decision: given a task description (a bug report, a
raw request, or an existing card), suggest the **lane**, **type**, **next action**, and
**duplicate/related** cards. Classifiers propose; a human or the runtime disposes. This is
the "software-factory" lever from `DECISION-001`: a ticket can be triaged without a human
rewriting the card from scratch.

Split from the original `DECISION-011` bundle; model-tier routing remains in
`DECISION-011`.

## Why this exists

The boards workflow (`bd`, `board.toml`, `boards/`) is external to the product and is
currently driven by hand: an agent reads many cards, guesses the lane/type, and often
re-diagnoses duplicates. That is repetitive, expensive generation where a cheap typed
decision is enough. Jev is the preferred engine for this class and its economics are
already proven (~84k decisions / $1.73 on the transcript corpus). Cross-repository
`bd` usage means the harness should *suggest* against real card text, never mutate it.

## Scope

- **Input** (`DecisionRequest` by `DECISION-003`): task text; active repo and lane rules
  from `board.toml`; a bounded slice of existing cards (id, title, area, lane, status,
  short summary) selected cheaply — this is where ScopeMux helps
  (`wiki/workspace-intelligence.md` locate/slice), but the map is an input, not the
  decision maker.
- **Outputs** (typed, with confidence):
  - `lane`: one of the workspace's actual `board.toml` lanes (never invent a lane; there
    is no `completed` lane).
  - `type`: e.g. bug/feature/chore/epic.
  - `area`: existing area vocabulary where possible.
  - `next_action`: a short suggested step (e.g. "reproduce", "refine", "duplicate of
    DECISION-011").
  - `related`: candidate duplicate/related card ids with confidence.
- **Authority**: `advisory` only at first (`invariants/decision-layer.md`). The class may
  **never** move a card, change a disposition, close/merge, or create a card by itself.
  Applying a suggestion is an explicit human/agent action through `bd`.
- **Logging/replay**: every decision is recorded in the append-only decision log
  (`DECISION-005`) with inputs hash, engine, confidence, policy version, cost, latency.
- **Evaluation** (`DECISION-006`): measure **human acceptance rate** (did the operator
  accept lane/type/duplicate without editing?) on a held-out set of historical cards
  (inventory row 16 proposes ~200 historical cards), plus duplicate precision/recall.

## Dependencies

- `DECISION-003` (decision boundary + registry) — blocking.
- `DECISION-004` (engine client + degradation ladder) — blocking.
- `DECISION-005` (shadow mode + decision log + replay) — blocking for shadow rollout.
- `DECISION-006` (per-class evaluation harness) — required before promotion past advisory.
- `FEAT-082` (boards/bd tool + card-aware claims) — recommended input surface; not
  strictly blocking, because the class can be driven from the `bd` shell path first.

## Acceptance criteria

- A classification is produced through the `DECISION-003` boundary for a raw task text and
  for an existing card, and is recorded in the decision log with provenance.
- The suggested lane is always a real lane from the active `board.toml`; unknown lanes are
  rejected by the runtime validation layer.
- Duplicate/related suggestions are measured on a labelled held-out set; precision is
  reported alongside recall (no silent "matches everything").
- Human acceptance rate is measured and recorded on this card.
- No path in this class mutates a card, disposition, or lane; a test asserts the decision
  boundary is read-only against `boards/`.
- Shadow mode runs beside the manual triage path and logs agreement before any promotion.
- The class can be disabled and the boards workflow still completes normally.

## Non-goals

- Auto-moving, auto-closing, auto-merging, or auto-creating cards.
- Replacing human QA or the disposition rules (`invariants/defect-and-ticket-funnel.md`).
- Inventing lanes, areas, ids, or board items.
- Routing sensitive card text to a hosted engine when the class sensitivity tier forbids
  egress (`wiki/decision-log-egress.md`); local-first applies where required.
- Building a full board UI (see `FEAT-082` for the product surface).

## Verification

- Unit: classification request/response schema validation; lane validation against
  `board.toml`.
- Offline eval: replay the ~200-card holdout from inventory row 16 (no network) and record
  human-acceptance and duplicate precision/recall.
- Shadow: run one real triage session in shadow mode, log suggestions vs. operator action,
  and record the agreement on this card.
- Read-only assertion: a test that runs the class against a temp `boards/` tree and
  confirms zero writes.

## Related

- `DECISION-001` (epic), `DECISION-002` (inventory, row 16), `DECISION-011` (routing split)
- `DECISION-003`, `DECISION-004`, `DECISION-005`, `DECISION-006`
- `DECISION-016` (workspace-intelligence signals; ScopeMux as input)
- `FEAT-082` (boards/bd tool + card-aware claims)
- `wiki/decision-layer.md`, `wiki/workspace-intelligence.md`,
  `wiki/decision-log-egress.md`
- `invariants/decision-layer.md`, `docs/decision-inventory.md`

## Gate (2026-12-06)

Implementation of this card is **blocked** until both gates clear:

- `SCOPE-020` - ScopeMux live-usage + owner QA must pass (on pass, all ScopeMux
  cards move to `done`).
- `DECISION-019` (DECISION-CONFIRMATION) - owner confirms the decision-layer
  direction after ScopeMux is proven live; itself blocked by `SCOPE-020`.

No `DECISION-*` implementation starts before these clear.
