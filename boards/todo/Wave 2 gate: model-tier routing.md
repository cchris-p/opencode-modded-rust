---
id: "DECISION-011"
title: "Wave 2 gate: model-tier routing"
priority: "P2"
type: "feature"
area: "DECISION"
spec: "wiki/decision-layer.md"
status: "todo"
created: "2026-10-24"
---

# Wave 2 gate: model-tier routing

## Summary

Add a **model-tier routing** decision: for the next step of a task, choose a cheap,
standard, or strong model (or escalate/stop), within a per-task cost cap, and fall back to
the configured model when confidence is low. This card was split from the original
"model-tier routing and board-task classification" bundle; board/task classification now
lives in `DECISION-018`.

The decision is **advisory first**: it proposes a tier and the runtime applies it under
its own authority. The configured default model remains the safe fallback
(`invariants/decision-layer.md`).

## Why this exists

Routing is the direct efficiency lever: most steps in a task do not need the strongest
model. A typed, calibrated tier choice lets a cheap model carry routine steps and escalate
to a strong model only on observed difficulty — without a human re-picking the model each
turn. It is also an absorption-resistant advantage: a generic harness can copy a prompt
but not an owned, per-model decision policy and decision log.

## Scope

- **Input** (`DecisionRequest` by the `DECISION-003` boundary): task stage/size, complexity
  signals (tool-call count, recent failures, diff size, retrieval sufficiency from
  `DECISION-009`/`DECISION-016`), current model, remaining budget, confidence, and failure
  history.
- **Classes**: `cheap`, `standard`, `strong`, `escalate`, `stop`.
- **Policy**: a deterministic floor and hard caps (cost per task, escalation rate, max
  escalations per task). Below the class confidence floor → escalate or fall back, never
  silently downgrade.
- **Fallback**: the current configured model. Routing never changes the global default
  model and never seeds a default for another session (`AGENTS.md` "Default Model And
  Per-Launch Overrides").
- **Logging/replay**: record every decision (choice, confidence, engine, cost, latency,
  policy version, inputs hash) in the append-only decision log (`DECISION-005`); a routing
  decision must be replayable.
- **Evaluation** (`DECISION-006`): measure cost per successful task and task success on a
  fixed task pack; routing is promoted from advisory only on evidence and owner sign-off.

## Dependencies

- `DECISION-003` (decision boundary + registry) — blocking.
- `DECISION-004` (engine client + degradation ladder) — blocking.
- `DECISION-005` (shadow mode + decision log + replay) — blocking for shadow rollout.
- `DECISION-006` (per-class evaluation harness) — required before promotion past advisory.
- `DECISION-009` / `DECISION-016` (retrieval sufficiency signals) — optional inputs.

## Acceptance criteria

- A routing decision is produced through the `DECISION-003` boundary and recorded in the
  decision log with provenance.
- Routing reduces cost per successful task on the task pack **without** a success
  regression; the comparison and result are recorded on this card.
- Escalation is bounded by the declared caps and is observable in the log.
- A past routing decision can be replayed to the same choice (given the same policy
  version and inputs).
- The configured model remains the fallback and is unchanged by routing.
- Shadow-mode agreement vs. the current model choice is measured before any promotion.

## Non-goals

- Changing, or proposing to change, the global/default model (see `AGENTS.md`).
- Auto-merging, auto-closing, or changing a task disposition.
- Building a pricing optimizer or a cross-provider router that bypasses auth/budget checks.
- Auto-routing across providers that lack credentials or budget.

## Related

- `DECISION-001` (epic), `DECISION-002` (inventory, row: model/provider selection)
- `DECISION-003`, `DECISION-004`, `DECISION-005`, `DECISION-006`
- `DECISION-018` (board-task classification, split from this card)
- `FUTURE-PROOFING-007`
- `wiki/decision-layer.md`, `wiki/agent-evaluation-strategy.md`
- `invariants/decision-layer.md`

## Gate (2026-12-06)

Implementation of this card is **blocked** until both gates clear:

- `SCOPE-020` - ScopeMux live-usage + owner QA must pass (on pass, all ScopeMux
  cards move to `done`).
- `DECISION-019` (DECISION-CONFIRMATION) - owner confirms the decision-layer
  direction after ScopeMux is proven live; itself blocked by `SCOPE-020`.

No `DECISION-*` implementation starts before these clear.
