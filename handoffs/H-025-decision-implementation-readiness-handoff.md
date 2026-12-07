---
id: "H-025"
title: "Decision-layer implementation readiness (ScopeMux gate + DECISION-CONFIRMATION) - Handoff"
status: "ready"
created: "2026-12-06"
updated: "2026-12-06"
owner: ""
target: "development"
blocked_reason: ""
needs_human: "Owner-only gates in sequence: SCOPE-020 ScopeMux live usage + QA sign-off, then DECISION-019 confirmation"
items: ["SCOPE-020", "DECISION-019", "DECISION-003", "DECISION-004", "DECISION-005", "DECISION-006"]
---

# Decision-layer implementation readiness - Handoff

## Objective

Drive the decision layer from its current **gated** state all the way to
**`DECISION-*` implementation readiness** — the point where the first
`DECISION-*` implementation PR (starting with `DECISION-003`) can be opened
immediately with no further discovery.

This handoff does **not** implement `DECISION-*` (that is gated). It clears and
records the two owner gates, executes the ScopeMux cascade, and produces a
concrete, reviewed first-PR spec for `DECISION-003`.

## Readiness definition (this handoff's done state)

- [ ] `SCOPE-020` is `done`: ScopeMux live daily-usage recorded + explicit owner
      QA sign-off.
- [ ] ScopeMux cascade executed: the eight open ScopeMux cards moved to `done`
      with pass date + evidence (list below).
- [ ] `DECISION-019` is `done`: owner confirmation recorded as **go / narrow /
      redirect**, with rationale.
- [ ] The affected `DECISION-*` cards' scope and sequence are updated to match the
      confirmation.
- [ ] `DECISION-003` is reconciled to a concrete first-PR spec (current state,
      gaps, approach, acceptance) — **board/doc edits only, no code**.
- [ ] No `DECISION-*` implementation code was written under this handoff.

## Why this exists

`DECISION-*` implementation is gated on proving ScopeMux live (`SCOPE-020`) and
then a deliberate owner confirmation of the direction (`DECISION-019`). This
handoff turns that gated path into an executable runbook with explicit human
checkpoints, so a fresh agent can carry it forward and hand back a ready-to-build
`DECISION-003`.

## Gate chain

```
DECISION-* implementation
        ^ blocked by
DECISION-019 (DECISION-CONFIRMATION, owner)
        ^ blocked by
SCOPE-020 (ScopeMux live-usage + owner QA)
```

Both `SCOPE-020` and `DECISION-019` are flagged `attention:` and surface in
`bd --check-attention`. Neither may be passed by an agent; both need the owner.

## Covered items and current state

- **`SCOPE-020`** (`todo`, owner gate): ScopeMux live-usage + owner QA. Passing it
  cascades the open ScopeMux cards to `done` and unblocks `DECISION-019`.
- **`DECISION-019`** (`todo`, owner gate, blocked by `SCOPE-020`): confirm the
  decision-layer direction against live ScopeMux evidence; blocks all `DECISION-*`.
- **`DECISION-003`** (`todo`, gated): engine-neutral decision boundary + registry.
  A boundary already exists (see reconciliation note); it is not wired and does
  not yet meet the card's acceptance criteria.
- **`DECISION-004` / `005` / `006`** (`todo`, gated): engine client + degradation
  ladder, shadow log + replay, per-class evaluation harness. Net-new; sequenced
  after `DECISION-003`.

ScopeMux cascade set (moved to `done` when `SCOPE-020` passes):

- `SCOPE-007`, `SCOPE-008`, `SCOPE-011`, `SCOPE-015`
- `FUTURE-PROOFING-014`, `FUTURE-PROOFING-015`, `FUTURE-PROOFING-016`,
  `FUTURE-PROOFING-017`

Do **not** close `DECISION-*`, the `FUTURE-PROOFING-001`/`013` program epics, or
any card that merely mentions `scopemux` for build steps.

## Order of work

### Step 0 — Preflight (agent)

- Confirm `development` is clean and current (`git fetch origin development`;
  no `DECISION-*` code started).
- Read `SCOPE-020`, `DECISION-019`, `DECISION-003`, and
  `crates/opencode-core/src/decision.rs`.
- Confirm both gate cards still carry `attention:` and are in `todo`.

### Step 1 — Prepare `SCOPE-020` evidence (agent)

- Run `scripts/qa/ort-qa.sh all` on the current shipped artifact and record the
  result on `SCOPE-020`.
- Run the ScopeMux self-QA (`scopemux-self-qa` skill) against the installed
  artifact; record it.
- Post a short "ready for owner live-usage QA" note on `SCOPE-020` with exactly
  what the owner should exercise (daily driver with the workspace-intelligence
  capability profile active).
- **Do not** mark `SCOPE-020` `done`. It is owner-only.

### Step 2 — Owner gate A: `SCOPE-020` sign-off (HUMAN — pause here)

- Surface the gate to the owner with the prepared evidence and the live-usage ask.
- Wait for explicit owner sign-off. If the owner reports a defect, fix/file it and
  keep this handoff partial.
- No other work proceeds past this point until the owner signs off.

### Step 3 — On `SCOPE-020` pass: execute the cascade (agent)

- Record the pass + date on `SCOPE-020`.
- Move each card in the cascade set to `done` (`bd -p <id>`), adding a one-line
  closeout to each: "ScopeMux validated live under SCOPE-020 (<date>)."
- Move `SCOPE-020` to `done`.
- This is the **only** cascade; do not touch `DECISION-*` or generic cards.

### Step 4 — Owner gate B: `DECISION-019` confirmation (HUMAN — pause here)

- Give the owner the confirmation packet: `SCOPE-020` live evidence, the
  `decision.rs` audit summary (below), `wiki/decision-layer.md`,
  `wiki/decision-log-egress.md`, `invariants/decision-layer.md`,
  `docs/decision-inventory.md`.
- Ask for **go / narrow / redirect** and the rationale.
- Wait for explicit owner confirmation.

### Step 5 — On `DECISION-019` confirmation: record + ready `DECISION-003` (agent)

- Record the owner's call on `DECISION-019`; move it to `done`.
- Update the affected `DECISION-*` cards' scope/sequence to match the call
  (narrow/defer where the owner said so).
- Reconcile `DECISION-003` into a concrete first-PR spec on the card:
  - record the existing boundary state and the gaps (below),
  - specify the first-PR scope and acceptance (what to add, where),
  - note that the code change itself is the **next** handoff.
- Board/doc edits only in this step. No `DECISION-*` code.

### Step 6 — Readiness checkpoint (agent)

- Verify every item in "Readiness definition" above is true.
- Mark `H-025` `status: complete`; write the "Completed with" entry.
- Stop. The first `DECISION-003` implementation PR is the next handoff; do not
  open it under this handoff.

## `DECISION-003` reconciliation note (record on the card; implement later)

Existing: `crates/opencode-core/src/decision.rs` (363 lines, commit `7ca4d2b`,
filed under `FUTURE-PROOFING-002`) already defines `DecisionRequest`,
`DecisionResult`, `DecisionProvider`, `DecisionRule`, `DeterministicProvider`,
and `DecisionError`, with add / delete / swap / invalid-choice tests. It is
exported from `opencode-core` but **not imported by any crate** (unwired).

Gaps against `DECISION-003` acceptance criteria:

- No rich **class-metadata registry** (owner, schema, authority tier, threshold,
  fallback, budget, evaluation card, retirement criterion) — only a rule map.
- **Budget not enforced** (only the `BudgetExceeded` error variant exists).
- No explicit **schema versioning/validation** beyond serde.
- Duplicate classes are silently **replaced** rather than **rejected**.
- No runtime wiring/caller.

Proposed first-PR scope (confirm at `DECISION-019`, then implement in the next
handoff): finish the registry + budget enforcement + schema validation +
duplicate rejection, add one deterministic caller/wiring point, and cover the
acceptance criteria with tests. `DECISION-004`-`006` follow in sequence.

## Verification

```sh
git fetch origin development
git log --oneline origin/development -3
bd --status SCOPE-020        # todo, attention set
bd --status DECISION-019     # todo, attention set, blocked by SCOPE-020
bd -ca | grep -E 'SCOPE-020|DECISION-019'
scripts/qa/ort-qa.sh all     # green before owner QA
```

Expected: both gates open and flagged; `ort-qa all` green; `decision.rs` present
and unwired; no `DECISION-*` code committed.

## Gates / do not

- Do not pass `SCOPE-020` or `DECISION-019` on the owner's behalf; both are
  owner-only and are `attention:`-flagged.
- Do not implement any `DECISION-*` code under this handoff — implementing before
  both gates clear violates the gate.
- Do not cascade `done` beyond the eight ScopeMux cards.
- Do not merge into `main`; this handoff targets `development` only.
- Do not redo resolved work (`opencode-go` provider surfaces, mb1 novita default).

## Next Agent Instructions (paste this)

> Work in `/home/matrillo/apps/opencode-modded-rust` on `development`.
> Read `handoffs/H-025-decision-implementation-readiness-handoff.md`,
> `boards/todo/ScopeMux live-usage and owner-QA gate.md`,
> `boards/todo/DECISION-CONFIRMATION - confirm decision layer after ScopeMux live validation.md`,
> and `boards/todo/Add the engine-neutral decision boundary and registry.md`.
>
> Your job is to take the decision layer to **`DECISION-*` implementation
> readiness** — not to implement `DECISION-*`. Follow the order in the handoff:
>
> 1. Preflight; confirm both gates are open/flagged and no `DECISION-*` code is
>    started.
> 2. Prepare `SCOPE-020` evidence: run `scripts/qa/ort-qa.sh all` and the
>    ScopeMux self-QA on the installed artifact; post a ready-for-owner note.
> 3. **Pause for owner gate A**: `SCOPE-020` live usage + explicit owner
>    sign-off. Do not mark it done.
> 4. On `SCOPE-020` pass: move the eight listed ScopeMux cards to `done` with a
>    closeout note, then `SCOPE-020` to `done`. Nothing else.
> 5. **Pause for owner gate B**: `DECISION-019` confirmation (go/narrow/redirect).
> 6. On confirmation: record it, update `DECISION-*` scope/sequence, and reconcile
>    `DECISION-003` into a concrete first-PR spec (existing boundary + gaps +
>    approach) — board/doc edits only, no code. Move `DECISION-019` to `done`.
> 7. Verify the readiness checklist, mark `H-025` complete, and stop. The first
>    `DECISION-003` implementation PR is the next handoff.
>
> Never pass an owner gate yourself. Never write `DECISION-*` code under this
> handoff. Never cascade `done` past the eight ScopeMux cards. Target
> `development`, never `main`.

## Completion

- [ ] `SCOPE-020` evidence prepared and owner gate surfaced.
- [ ] `SCOPE-020` `done`; eight ScopeMux cards cascaded to `done` with evidence.
- [ ] `DECISION-019` confirmation recorded; card `done`.
- [ ] `DECISION-*` scope/sequence updated to the confirmation.
- [ ] `DECISION-003` reconciled to a concrete first-PR spec.
- [ ] Readiness checklist green; `H-025` complete; no `DECISION-*` code written.

## Completed with

- (filled in as the handoff progresses)

## References

- `SCOPE-020`, `DECISION-019`, `DECISION-001`, `DECISION-003`-`006`
- `crates/opencode-core/src/decision.rs`, `FUTURE-PROOFING-002`
- `wiki/decision-layer.md`, `wiki/decision-log-egress.md`,
  `invariants/decision-layer.md`, `docs/decision-inventory.md`
- `wiki/workspace-intelligence.md`, `invariants/workspace-intelligence.md`
- `docs/qa-self-qa.md`, `invariants/qa/README.md`
