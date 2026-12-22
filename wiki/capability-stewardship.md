# Capability Stewardship

## Purpose

Keep ORT's capability surface lean and future-proof. This register tracks
owned/embedded capabilities and external harness tools so they can be
evaluated, adopted, disabled, or retired cheaply.

Registration is not adoption: an entry here is not a runtime dependency, does
not grant authority, and does not commit implementation.

## Rules

- External tools remain optional and sit behind a tool, MCP, or provider
  boundary; they never own task state, lifecycle, permissions, verification,
  or completion.
- Every entry records status, role/fit, boundary or fallback, evidence, and a
  review trigger.
- Removing a capability must not require a core change; a capability that
  cannot be removed is a design defect.
- Verify claims against current source/docs before enabling usage; keep the
  generic fallback path intact.

## External harness tools

| Capability | Status | Role / boundary | Evidence | Review trigger |
| --- | --- | --- | --- | --- |
| GitNexus (`gitnexus`) | Registered candidate; not adopted | Terminal-first CLI + MCP repository knowledge graph (symbols, calls/imports, communities, processes) with hybrid search; optional tool/provider behind the boundary, with generic/ScopeMux fallback | [docs](https://github.com/nxpatterns/gitnexus) reviewed 2026-12-18; PolyForm Noncommercial 1.0.0 (commercial licensing separate) | Evaluate before building a custom repo-graph/keyword layer; re-review on adoption, license, freshness, or major release |

## Embedded capabilities

Embedded capability contracts remain owned by their canonical docs (for
example `wiki/workspace-intelligence.md`, `wiki/scopemux-lsp-boundary.md`,
`invariants/providers.md`). This register does not duplicate them.
