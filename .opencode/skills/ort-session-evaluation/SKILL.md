---
name: ort-session-evaluation
description: Run the ORT sessions evaluation track — ad hoc/surgical evaluation of 3-5 real ORT/OpenCode sessions to find ScopeMux/ORT product improvements. Use when asked to surgically review real ORT sessions, run the ORT sessions track, or dig for product improvements from a small session set.
license: MIT
compatibility: opencode
metadata:
  audience: maintainers
  workflow: evaluation-track
---

# ORT Sessions Evaluation Track

Follow `~/standards/docs/evaluation-conventions.md` and
`wiki/agent-evaluation-strategy.md#evaluation-tracks` before starting.

This track is **ad hoc / surgical evaluation of real ORT sessions** (typically
3-5 sessions per pass), using ORT, human review, and deterministic checks. It is
a pure evaluation method and is kept strictly separate from the raven-1 track.

## Required record header

```text
Track: ORT sessions
Subbranch: surgical-review (or named variant)
Goal: product-improvement (ScopeMux/ORT)
Rubric: <review rubric / focus>
Project: <repo/domain>
Agent models: <models> | mixed / not stratified
Owner: <repo>/<board/card>
```

If the requested goal is `fine-tuning`, stop and route to
`agent-benchmarks/.opencode/skills/fine-tuning-goal-evaluation/SKILL.md` as a
separate goal-tagged run. Never pool its findings with product-improvement
findings.

## Workflow

1. **Select 3-5 sessions with a stated reason.** Record session IDs, harness,
   system, repo, date, and selection criterion (recent failures, a specific
   workflow, model/harness slice, or project case). Avoid large breadth sweeps —
   that is not this track.
2. **Acquire full evidence.** Use the session archive CLI for discovery and
   metadata, but note that the archive strips tool call/result payloads
   (`text: null`). For tool-call/loop/tool-error review, pull full trajectories
   from the source machine's `opencode.db` or live ORT endpoint, with secret
   redaction. Never commit raw transcripts or secrets.
3. **Review each session deeply.** Inspect user requests, assistant reasoning,
   tool calls/results, and final outcome. Use deterministic evidence where
   available: commits/PRs, board/QA state, test results, run records, and
   telemetry. Record the failure stage/taxonomy and exact evidence paths.
4. **Check product-specific rigor.** For ScopeMux/context questions, inspect
   actual retrieval/context behavior; for ORT harness questions inspect runtime
   and workflow stages. Use the `transcript-session-audit` skill when the owner
   supplies a single transcript file.
5. **Synthesize findings.** Group by product area, state confidence, distinguish
   confirmed defects from leads, and propose concrete product follow-ups. Do not
   run promotion work (fine-tuning, benchmark arms, efficiency changes) inside
   this evaluation.
6. **Write the report/card** with the required header, a session table,
   evidence-backed findings, and recommended next actions. Commit on the owning
   product repo's `development` branch (or the consuming repo's board for
   project-specific cases).

## Guardrails

- Never insert ORT review/judgments into raven-1 result generation. ORT may
  evaluate raven-1 outputs only as a separate downstream activity.
- Do not declare new evaluation tracks from this skill; additional tracks are
  separate pure evaluation methods.
- Product-improvement findings go to ORT/ScopeMux cards. Fine-tuning labels or
  training/promotion decisions belong to the separate fine-tuning goal, not here.
- No claiming success/failure without observed evidence; record blockers and
  unverifiable items explicitly.

## References

- `~/standards/docs/evaluation-conventions.md`
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
- `docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md` (separate
  raven-1 track; do not mix)
