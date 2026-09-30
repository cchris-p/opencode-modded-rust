---
id: "SCOPE-006"
title: "Evaluate an ontology/semantic layer as the ScopeMux vocabulary"
priority: "P2"
type: "research"
area: "SCOPE"
spec: "wiki/ai-engineer-videos.md"
status: "refinement"
created: "2026-09-30"
---

# Evaluate an ontology/semantic layer as the ScopeMux vocabulary

## Summary

Decide whether ScopeMux should model retrieval around an explicit ontology / typed semantic
layer (entities, relationships, properties) as its shared vocabulary, or stay a narrower
structural-retrieval engine over the repository.

## Why this exists

External research on ontologies, GraphRAG, and the agentic semantic layer (see
`wiki/ai-engineer-videos.md`) argues that agent retrieval improves when many agents share one
formal conceptualization instead of re-deriving ad-hoc context per task. This product already
owns a retrieval-provider boundary (`START-025`) and an idealized map model
(`wiki/scopemux-map-integration.md`), but has no explicit answer to whether ScopeMux is
ontology-shaped. Without that answer, later retrieval work risks hard-coding a vocabulary
implicitly.

## Scope

- Review the ontology / knowledge-graph / GraphRAG material in `wiki/ai-engineer-videos.md`.
- Compare an ontology-shaped vocabulary against the current generic-runtime responsibilities
  and the ideal ScopeMux map model.
- Decide one of: adopt a typed semantic layer, keep ScopeMux structural-only, or defer with a
  recorded boundary.
- Record the decision in repo-local docs. No runtime change lands under this card.

## Done when

- A decision exists for whether ScopeMux carries an ontology/semantic layer.
- If adopted, follow-up cards name the vocabulary source, ownership boundary, and evaluation.
- If deferred or rejected, the reasoning is recorded in `wiki/` or invariants as appropriate.

## Related items

- `SCOPE-001` Idealized ScopeMux map integration
- `SCOPE-002` Integrate scopemux-core behind a retrieval-provider boundary
- `SCOPE-004` Consume map delta observability and refactor nodes
- `START-025` Add retrieval-provider boundary for task-context assembly
- `RESEARCH-003` Evaluate the external R&D department's evidence supplementation

## Notes

- Runtime authority stays intact: an ontology is retrieval input, not lifecycle or task-state
  authority (`invariants/retrieval.md`, `invariants/task-state.md`).
- Source talks are referenced by title and URL, not by tracked transcript files.
