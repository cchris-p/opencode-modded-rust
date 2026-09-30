---
id: "RESEARCH-007"
title: "Convert the video research index into remaining board items"
priority: "P2"
type: "research"
area: "RESEARCH"
spec: "wiki/indydevdan-videos.md"
status: "refinement"
created: "2026-09-30"
---

# Convert the video research index into remaining board items

## Summary

Track the follow-on work of turning the external video research (the IndyDevDan, Jev, and
AI Engineer wikis) into refined, implementation-ready board items. Four cards already exist;
this card is the checklist and guardrail for everything that remains, so a later session can
create and refine the rest without re-deriving the mapping.

## Why this exists

The research wikis exist to plan board items, but only a first slice has been carded. Without a
tracking card, the remaining mapped surfaces (observability, prompt/context, task focus,
evaluation, model routing, skills, subagents, compaction, retrieval) risk being lost between
sessions. This card keeps the full backlog of research-to-card conversions in one place.

## Scope

This card only creates/tracks board items. It does not implement any surface itself.

### Already carded (from this research)

- `SCOPE-006` — ontology/semantic layer as the ScopeMux vocabulary (`wiki/ai-engineer-videos.md`)
- `START-033` — V1 review stage from the reviewer-agent research (`wiki/indydevdan-videos.md`)
- `FEAT-067` — plan stage and plan-file workflow (`wiki/indydevdan-videos.md`)
- `FEAT-068` — generic bash safety gating (`wiki/jev-10-levels.md`)

### Remaining — IndyDevDan Tier 1 (workflow primitives)

- [ ] Observability: "Pi Coding Agent Observability: HTML Specs" — candidate against
  `boards/todo/add-runtime-poll-registry-and-tui-surface.md` and
  `wiki/agent-debugging-without-tui.md`.
- [ ] Prompt engineering: "FIXING Opus 5: PROOF that Prompt Engineering IS NOT DEAD" —
  candidate against `invariants/context.md` and stage/context construction.
- [ ] Operating level / focus: "Agentic Engineering Operating Level: WHERE to FOCUS your
  AGENTS?" — candidate against `invariants/task-state.md`.

### Remaining — IndyDevDan Tier 2 (harness, routing, skills)

- [ ] Harness engineering: "Intelligence EXPLOSION: Harness Engineering with Pi Agent,
  Deepseek, and Gemini" — custom-tool and model-pairing patterns.
- [ ] Benchmarks/eval: "Agentic Engineering Benchmarks: How I RANK Astra, Fable 5.1, and
  Open-Weights" — feeds `START-021`, `START-006`, `wiki/agent-evaluation-strategy.md`.
- [ ] Model stacking/routing: "GLM-5.2 vs MiniMax-M3" and "STOP Picking GPT-5.6 Sol OR Claude
  Fable 5… FUSE THEM" — candidate against `invariants/providers.md` and
  `boards/todo/model-capability-gating-and-deprecated-model-surfacing.md`.
- [ ] Multi-agent context: "One Agent Is NOT ENOUGH: Agentic Coding BEYOND Claude Code".
- [ ] Skills distribution: "The Library Meta-Skill: How I Distribute PRIVATE Skills, Agents and
  Prompts" — candidate against `SKILLS-002`.
- [ ] Pi agent teams: "My Pi Agent Teams. Claude Code Leak SIGNAL. Harness Engineering" —
  candidate against `boards/qa/background-subagents-parity.md` and
  `boards/qa/cli-subagent-surface-parity.md`.

### Remaining — IndyDevDan Tier 3 (defer by default)

- [ ] Decide explicitly: agent swarms, agent sandboxes, software factory, CMUX orchestration,
  Pi CEO agents, local MLX stack. Default is to defer with a recorded note; only card them if a
  real personal workflow needs them.

### Remaining — Jev note (`wiki/jev-10-levels.md`)

- [ ] Self-compaction (Level 7): candidate follow-ups for multi-level thresholds, an
  agent-callable compact tool, and note-to-self against the `crates/opencode-session` compaction
  engine. (`FEAT-068` covers only the bash gating levels 4/6.)
- [ ] Cheap reads / files-at-scale (Levels 8-9): candidate retrieval/context cards, likely
  behind the `START-025` retrieval-provider boundary or related to `SCOPE-006`.
- [ ] Intent/model routing (Level 5): candidates against `invariants/providers.md`.

### Remaining — AI Engineer note (`wiki/ai-engineer-videos.md`)

- [ ] Decide whether to review the "related talks (not yet pulled)" ontology/GraphRAG list
  (Practical GraphRAG, the two long workshops, provenance, litigation, Cisco, taxonomy,
  semantic blindness) and fold findings into `SCOPE-006` or new cards.

## Done when

- Every bullet above is either turned into a refined board item or explicitly deferred/rejected
  with a short recorded reason.
- Each new card meets the repo readiness standard (goal, scope, acceptance criteria,
  constraints, verification) before implementation is attempted.
- Cards link their source wiki and the related board items listed here.

## Related items

- `SCOPE-006` Evaluate an ontology/semantic layer as the ScopeMux vocabulary
- `START-033` Design the V1 review stage from the reviewer-agent research
- `FEAT-067` Strengthen the plan stage and plan-file workflow
- `FEAT-068` Evaluate generic safety gating for the bash tool
- `START-021` Define V1 evaluation task pack
- `START-022` Define review quality rubric and fixtures
- `SKILLS-002` Plan URL-backed skills parity
- `RESEARCH-003` Evaluate the external R&D department's evidence supplementation

## Notes

- Source research lives in `wiki/indydevdan-videos.md`, `wiki/jev-10-levels.md`, and
  `wiki/ai-engineer-videos.md`.
- Local transcripts are gitignored; cite talks by title and source URL, never by transcript
  path.
- Do not create all remaining cards at once or as one giant card. Split per coherent surface,
  and ask the human when scope is unclear.
- Nothing here expands V1 scope on its own; each surface must pass the same narrow-workflow
  test as any other card.
