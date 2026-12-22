---
id: "EVAL-003"
title: "raven-1 full-trajectory exporter and model/harness metadata capture"
priority: "P1"
type: "feature"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# raven-1 full-trajectory exporter and model/harness metadata capture

Parent: `EVAL-001`.

## Summary

Build the exporter/access path that turns a real ORT/OpenCode session into a
raven-1-compatible full trajectory with tool call/result payloads and reliable
model/harness/project metadata, for the raven-1
`full-trajectory-validation` subbranch.

The session archive strips tool payloads (`text: null`) and lacks reliable
agent-model metadata in the fields used by the pilot. Archive transcripts remain
acceptable for `breadth-session-review`, not for tool-level evaluation.

## Scope

- Export path from source `opencode.db` (same-machine store) and/or live ORT
  session endpoint for an explicitly selected session.
- Preserve text, reasoning, tool calls (name/args), tool results, and step
  boundaries in a raven-1 accepted format (prefer LangSmith trajectory).
- Capture/attach metadata: agent model/provider, harness (ORT vs vanilla
  OpenCode), repo/project, system/host, session id, date, source commit/runtime
  version where available.
- Redaction hooks for secrets/PII with an explicit redacted-output audit path;
  integrate with the egress gate (`standards` `INFRA-155`).
- Deterministic provenance (source path/DB ref + hash) and fixture tests; never
  commit raw transcripts or secret-bearing exports.
- Support a bounded export CLI/script that the raven-1 helper can consume.

## Acceptance criteria

- One approved fixture/session exports to a raven-1 accepted trajectory with
  tool calls/results preserved and metadata populated (model/provider/harness).
- Redaction hook is exercised on a fixture containing a secret sentinel.
- Export is deterministic for the same session snapshot and records provenance.
- No raw transcript/export content is committed.

## Non-goals

- Changing session archive retention/indexing (separate work if needed).
- Sending any data to a hosted judge before the egress gate passes.
- Evaluating with ORT inside raven-1 generation; export only prepares input.
- Broad selection or running pilots (those are `EVAL-007`/`EVAL-009`).

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-007`, `EVAL-009`
- standards `INFRA-155` — session-evaluation redaction/egress gate
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
- `.opencode/skills/raven-1-evaluation/SKILL.md`
