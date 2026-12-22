---
id: "SKILLS-007"
title: "Track frequency of skill calls"
priority: "P3"
type: "feature"
area: "SKILLS"
spec: ""
status: "todo"
created: "2026-12-22"
updated: "2026-12-22"
---

# Track frequency of skill calls

## Summary

Add observability that records how often each skill is invoked (skill call frequency), so operators and agents can see which skills are used heavily, which are never used, and how usage changes over time.

## Scope

- Record a bounded event each time the skill tool loads/invokes a named skill, including enough metadata to aggregate by skill name.
- Expose an aggregation surface (and/or durable storage) that answers "how frequently is each skill called?".
- Keep recording lightweight and non-blocking on the skill-call path; handle errors without breaking skill invocation.
- Cover the existing skill tool (`crates/opencode-tool/src/skill.rs`) and any shim/registry integration points.

## Non-Goals

- Evaluating skill quality or effectiveness (separate from raw call counts).
- Changing skill discovery or loading behavior.
- Telemetry upload to external third parties without an explicit contract.

## Done when

- Skill call frequency is observable and queryable with documented schema/retention.
- Tests cover counting, aggregation, and failure isolation on the skill-call path.

## Provenance

- Origin: operator board-intake request via create-or-update-board-item
- Harness: ORT
- System/session/run identifiers: unavailable (not supplied in request context)

## Open Questions

- Should frequency be counted per-repo, per-session, per-harness, or across the fleet?
- Where should the counts live (session store, durable telemetry store, board/standards report, or TUI surface)?
- Should counts distinguish loaded skills vs attempted/failed skill calls?
- What retention window and aggregation granularity (daily, rolling, lifetime) are required?
- Is this ORT-only or should it cover vanilla OpenCode too for parity?
- Does this need a privacy/redaction policy for skill names or paths?
