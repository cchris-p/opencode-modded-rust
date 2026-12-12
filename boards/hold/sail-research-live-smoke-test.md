---
id: "QA-004"
title: "Add an env-gated live Sail Research smoke test"
priority: "P2"
type: "feature"
area: "QA"
spec: "invariants/coding-session-behavior.md"
status: "hold"
created: "2026-12-11"
---

# Add an env-gated live Sail Research smoke test

## Summary

`FEAT-094` adds the Sail provider. Add a repeatable, env-gated live smoke test so the
provider path is verified against the real endpoint, not just unit tests. Follows the
`scripts/qa/stream-smoke.sh` pattern.

## Depends on

- `FEAT-094` (Sail provider registered and selectable). Promote this card from `hold`
  to `todo`/`doing` when `FEAT-094` is merged into `development`.

## Scope

- Add `scripts/qa/sail-smoke.sh` (or a `sail` mode in `stream-smoke.sh`) that:
  - exits 0 with a skip message when `SAIL_RESEARCH_API_KEY` (or `SAIL_API_KEY`) is
    absent;
  - uses an isolated `HOME`/DB so it never touches the operator store (reuse
    `scripts/qa/ort-qa-lib.sh` where possible);
  - starts an isolated ORT server or drives the built CLI;
  - runs a text turn on a registered Sail model and asserts a non-empty reply;
  - runs a tool-bearing turn (for example "List the files in this workspace") and
    asserts the tool executed and the run reached a terminal state;
  - never prints the key; only reports model id and pass/fail.
- Document how to run it in `docs/provider-setup.md` and/or
  `wiki/agent-debugging-without-tui.md`.

## Non-goals

- Replacing manual TUI QA.
- A multi-provider live matrix.
- CI wiring that requires the secret; the script stays env-gated and local.

## Done when

- The script exists, is executable, skips cleanly without a key, and passes live on a
  fleet machine with the key.
- The live run's commit, model id, commands, and outcome are recorded here (never the
  key value).
- A failure produces a linked defect card rather than a silent pass.

## Related items

- `FEAT-094` Add Sail Research as a first-class ORT provider
- `QA-001` `scripts/qa/stream-smoke.sh` precedent
