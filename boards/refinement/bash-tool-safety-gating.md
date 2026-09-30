---
id: "FEAT-068"
title: "Evaluate generic safety gating for the bash tool"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/jev-10-levels.md"
status: "refinement"
created: "2026-09-30"
---

# Evaluate generic safety gating for the bash tool

## Summary

Decide whether to add a generic, command-aware safety gate in front of the bash tool that
complements the static permission ruleset (the Jev level 4/6 gating pattern).

## Why this exists

`BUG-048` shows the bash permission path is fragile and `START-026` made allow/deny
deterministic, but the ruleset can only block commands someone enumerated. The external research
in `wiki/jev-10-levels.md` (levels 4 and 6) and the "delete the bash tool" talk in
`wiki/indydevdan-videos.md` argue that a cheap classifier can gate unknown
destructive/irreversible commands generically.

## Scope

- Evaluate a bounded gate that classifies a bash command (irreversible, destructive intent,
  read-only) before execution.
- Define how the gate interacts with the permission ruleset without bypassing `Ask`/`Deny`.
- Decide whether to adopt, defer, or reject. Any gate is optional and non-blocking.
- No runtime change lands under this card.

## Done when

- A decision exists for a generic bash safety gate.
- If adopted, follow-up cards define the classifier boundary, failure behavior, and
  provider/optionality model.
- The decision records that permission authority stays with the runtime.

## Related items

- `BUG-048` Bash permission arity panics on short command nodes, killing the run
- `START-026` Make permission allow/deny config deterministic

## Notes

- A gate must never auto-approve what the ruleset would Ask or Deny; it can only add caution.
- Source talks are referenced by title and URL, not by tracked transcript files.
