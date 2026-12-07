---
id: "DECISION-019"
title: "DECISION-CONFIRMATION - confirm decision layer after ScopeMux live validation"
priority: "P1"
type: "chore"
area: "DECISION"
spec: "wiki/decision-layer.md"
status: "todo"
created: "2026-12-06"
attention: "Owner-only confirmation gate; blocked by SCOPE-020; blocks all DECISION-* implementation"
---

# DECISION-CONFIRMATION - confirm decision layer after ScopeMux live validation

## Summary

A confirmation gate for the **decision layer**, distinct from implementation.
Before any `DECISION-*` implementation proceeds, the owner confirms that the
decision-layer direction is the right thing to build now that ScopeMux has been
validated in live use.

This card **blocks all `DECISION-*` implementation** and is itself **blocked by
`SCOPE-020`** (ScopeMux live-usage + owner QA).

## Why this exists

The engine-neutral decision boundary already exists in code
(`crates/opencode-core/src/decision.rs`, added under `FUTURE-PROOFING-002`) but is
not wired into the runtime. The `DECISION-003`-`006` program is large. Rather
than build it on assumptions, confirm the direction against real ScopeMux
results first: build the full program, narrow it, or redirect it.

## Order

1. `SCOPE-020` passes (ScopeMux proven live; ScopeMux cards move to `done`).
2. This card: owner confirms the decision-layer direction and records the call.
3. Only then does `DECISION-*` implementation unblock.

## Scope (confirmation, not implementation)

- Owner reviews: `SCOPE-020` live evidence, `wiki/decision-layer.md`,
  `wiki/decision-log-egress.md`, `invariants/decision-layer.md`, and the existing
  `crates/opencode-core/src/decision.rs` boundary.
- Confirm or redirect: which decision classes to build first, the
  `DECISION-003`-`006` sequence, and whether the boundary needs finishing
  (registry, budget enforcement, schema validation) before the clients.
- Record the confirmed plan and any narrowed/deferred scope on this card.

## Pass criteria

- [ ] `SCOPE-020` is `done` (referenced).
- [ ] Owner confirmation recorded: go / narrow / redirect, with rationale.
- [ ] The affected `DECISION-*` cards' scope/sequence updated to match.
- [ ] Gate cleared: `DECISION-*` implementation is unblocked.

## Blocks (implementation held until this passes)

`DECISION-003`, `004`, `005`, `006`, `007`, `008`, `009`, `010`, `011`, `012`,
`013`, `014`, `016`, `017`, `018` (and the `DECISION-001` epic sequencing).

## Dependencies

- Blocked by: `SCOPE-020`.
- Blocks: all `DECISION-*` implementation.

## Related

- `SCOPE-020` (upstream gate), `DECISION-001` (epic), `DECISION-002` (inventory)
- `crates/opencode-core/src/decision.rs`, `FUTURE-PROOFING-002`
- `wiki/decision-layer.md`, `invariants/decision-layer.md`
