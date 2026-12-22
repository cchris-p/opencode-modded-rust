---
id: "EVAL-008"
title: "Pilot: raven-1 general vs project-scoped review (aa-studies vs watchdog-dev)"
priority: "P2"
type: "research"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# Pilot: raven-1 general vs project-scoped review (aa-studies vs watchdog-dev)

Parent: `EVAL-001`.

## Summary

Test whether raven-1 product-improvement review works better with a general
behavioral rubric or a project-scoped rubric by comparing runs over distinct
project corpora (e.g. `aa-studies` vs `watchdog-dev`).

## Scope

- Two separate corpus slices (small bounded samples) with project labels
  recorded; use archive-redacted text/reasoning for breadth or approved full
  payloads if needed.
- Compare a general product-improvement rubric pack against a project-scoped
  rubric pack (domain invariants/expected workflow/outcome criteria for the
  project).
- Strict `goal: product-improvement`; separate runs per project/rubric; never
  pool findings with fine-tuning or across goals.
- Record where generic questions miss domain correctness and where
  project-scoped questions add signal; capture model/harness metadata or mark
  `mixed / not stratified`.
- Record results in catalog (`EVAL-005`) with bounded summary only.

## Acceptance criteria

- Comparison report answers: general vs project-scoped strengths/weaknesses
  and recommendation for when to use each.
- Project-specific question examples/evidence recorded without raw transcript
  dumps.
- Both corpora use the same protocol/metadata rules; no cross-goal pooling.
- Catalog entry created.

## Non-goals

- Building project-specific product fix cards from this pilot alone.
- Fine-tuning goal evaluation.
- Declaring new tracks.

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-004`, `EVAL-005`, `EVAL-006`, `EVAL-010`
- `RESEARCH-011` — general product-improvement question baseline
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
