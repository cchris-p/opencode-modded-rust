---
title: "Ontology-based semantic layers: prior-art evidence for FUTURE-PROOFING"
status: "evidence-only"
created: "2026-10-24"
source: "transcript-pulls (AI Engineer profile)"
decision: "capture now; implementation and refinement on hold"
---

# Ontology-based semantic layers: prior-art evidence

## Operator directive

These three transcripts are elevated to the **canonical prior-art set** for the
FUTURE-PROOFING program. They are recorded here specifically to show the weight placed
on them for future-proofing decisions. Do not expand this set with other ontology or
semantic-layer material without explicit operator approval.

**Hold status (2026-10-24):** documentation only. No wiki refinements, board edits,
new cards, or code changes have been made. The approved scope is recorded below and
remains on hold until further notice.

## Recommendation

Yes — selectively, as prior-art evidence for the existing substrate, **not** as a new
ontology/knowledge-graph program. Two talks reinforce decisions already made in the
Workspace Intelligence Protocol (WIP) and decision layer; one exposes a genuine gap in
deterministic output validation.

## Strict disposition

| Video ID | Title | Disposition | Fit |
|---|---|---|---|
| `Sir59K8ZDPU` | Why Agentic Systems Need Ontologies — Frank Coyle, UC Berkeley | **Adapt** | Adopt declarative output-constraint validation; reject RDF/OWL tooling |
| `VGN22pPpb-8` | Thinner Agents on a Smarter Substrate — Emil Eifrem, Neo4j | **Reference** | Validates shared-semantic-substrate and execution-trace thesis; enterprise multi-source scope is out of scope |
| `CbiR9xS2skQ` | Why Your Agent's Brain Needs a Playbook — Jesús Barrasa, Neo4j | **Adopt principle** | Ontology/policy-as-data driving retrieval behavior; reject Graph RAG/Neo4j mechanics |

## Per-talk assessment

### Coyle — `Sir59K8ZDPU`

- **Claim:** probabilistic agents need symbolic guardrails; ontologies/RDFS/OWL provide
  inference and constraints; validate tool outputs against the domain to catch duplicate
  refunds, wrong recipients, and invalid enum values.
- **Transfers:** declarative, versioned constraints evaluated deterministically after
  tool execution and after decision results; structured reject → repair/escalate; audit.
- **Does not transfer:** OWL/RDFS/SPARQL dependencies, a full reasoner, or
  model-as-validator.
- **Gap:** the repo validates decision *shape* and repairs malformed tool calls
  (`boards/todo/Wave 2 gate: tool-call normalization and repair.md`), but has no
  deterministic layer for *relational/global* constraints (uniqueness, disjointness,
  required relations, closed enums).
- **Disposition:** adapt; candidate card `FUTURE-PROOFING-018` (on hold).

### Eifrem — `VGN22pPpb-8`

- **Claim:** thin agents on a shared ontology-based semantic layer; three pillars are a
  business ontology, a technical metadata ontology, and runtime execution traces, joined
  by a mapping; the layer enables discovery, trust, DRY, and cross-agent learning.
- **Transfers:** the enterprise analogue of WIP map + capability contract + decision and
  retrieval provenance (`FUTURE-PROOFING-009/013/014`, `SCOPE-008`); supports keeping a
  structured substrate rather than prompt/Markdown-only wiring.
- **Does not transfer:** hundred-database enterprise metadata governance; Neo4j; a
  general-purpose platform. The coding harness is not the enterprise data estate.
- **Disposition:** reference; no new card.

### Barrasa — `CbiR9xS2skQ`

- **Claim:** an ontology is an implementation-agnostic schema; stored in the graph, it
  lets the ontology drive dynamic retriever behavior, so behavior changes by editing a
  data artifact rather than hardcoding logic.
- **Transfers:** retrieval strategy/rung selection belongs in versioned policy data, not
  hardcoded code; this is direct support for `FUTURE-PROOFING-015` and
  `DECISION-016`/`DECISION-017`.
- **Does not transfer:** Graph RAG, property-graph storage, or Cypher-specific
  mechanisms.
- **Disposition:** adopt principle; refinements to existing cards only.

## Approved refinement scope (on hold)

1. Add this evidence note and link it from the FUTURE-PROOFING epic and WIP program.
2. Refine existing cards with no new dependency:
   - `FUTURE-PROOFING-014` — the map/capability schema is the implementation-agnostic
     contract providers map to.
   - `FUTURE-PROOFING-015` — retrieval strategy/rung selection is declared in
     profile/policy data, changeable without code, with the policy version recorded.
   - `DECISION-016` / `DECISION-017` — ontology-as-data reference; the classifier
     selects only within the profile.
   - `SCOPE-008` / `FUTURE-PROOFING-009` — execution outcome traces are the cross-task
     learning signal.
3. Open `FUTURE-PROOFING-018` — "Add declarative constraint validation for tool results
   and decisions":
   - versioned rule artifact; enum/range/required/uniqueness/disjoint/relational rules
   - deterministic evaluation after tool execution and after decision results
   - structured reject → repair/escalate; audit entry; dry-run for destructive tools
   - acceptance: duplicate-refund, wrong-recipient, invalid-status, functional-uniqueness
     cases; removal passes the eight tests; no secrets in logs
   - related: `FUTURE-PROOFING-002/005/008`, `DECISION-003/005/010`
4. **Invariant status:** board-level only for now. No change to
   `invariants/future-proofing.md` without explicit approval.

## Explicit non-goals

- No ontology platform or knowledge-graph epic.
- No RDF/OWL/SPARQL/graph-DB dependency.
- No change to the locked WIP Option B decision.
- No enterprise metadata-governance scope.
- No treating vendor talks as authority; they are prior art only.
- No use of the word "ontology" in repo docs where "constraint rules" or "semantic
  layer" is clearer; reserve "ontology" for this evidence note and external citations.

## Provenance

Transcripts (local):
- `~/apps/transcript-pulls/transcripts/Sir59K8ZDPU/`
- `~/apps/transcript-pulls/transcripts/VGN22pPpb-8/`
- `~/apps/transcript-pulls/transcripts/CbiR9xS2skQ/`

Sources:
- https://www.youtube.com/watch?v=Sir59K8ZDPU
- https://www.youtube.com/watch?v=VGN22pPpb-8
- https://www.youtube.com/watch?v=CbiR9xS2skQ

Metadata dates recorded by transcript-pulls: 2026-07-23, 2026-07-22, 2025-06-27.
