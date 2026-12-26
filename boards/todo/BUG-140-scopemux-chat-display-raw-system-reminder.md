---
id: "BUG-140"
title: "Render ScopeMux retrieval as a compact, intuitive context pull instead of a raw system-reminder wall"
priority: "P1"
type: "bug"
area: "BUG"
spec: "wiki/workspace-intelligence.md"
status: "todo"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Visibility gate: land this before BUG-141, SCOPE-028, BUG-142, SCOPE-029, and the delayed EVAL-011 re-evaluation"
---

# Render ScopeMux retrieval as a compact, intuitive context pull instead of a raw system-reminder wall

## Summary

The ScopeMux injection is currently shown in the chat transcript as the raw
model-facing `<system-reminder>` text. It is a wall of absolute paths, symbol
names, provenance prefixes, repeated candidate lines, and a `[matched: ...]`
list that includes stopwords. A human reading the chat cannot tell what
ScopeMux actually pulled, how many distinct files/blocks were involved, whether
the pull was fresh and within budget, or what the model did with it.

This card is display-only: make the pull visible and intuitive without changing
retrieval behavior. It is the visibility gate for the retrieval-quality work and
for the delayed re-evaluation.

## Why this exists

The owner cannot evaluate ScopeMux from the chat because the chat does not show
the useful shape of the retrieval. The same problem showed up in the
`software-analysis` telemetry review: the injected block contained three copies
of the same stale file and a list of stopword matches, and the model had to
reason its way past the noise. The current display makes that failure hard to
see and would make the post-fix comparison just as hard.

The display should answer, at a glance:

- did ScopeMux run, and for which representation?
- was the response fresh/fallback, and how much of the budget was used?
- which distinct files/blocks were pulled?
- how many candidates were duplicates or empty?
- (when available later) did the turn actually read or cite any of them?

## Current format (observed 2026-12-24)

The model-facing text is built by `retrieval_context_reminder`
(`crates/opencode-session/src/retrieval.rs:183-252`) and injected in
`crates/opencode-session/src/prompt.rs:758-766`. The TUI only hides
`<system-reminder>` blocks that contain `Instructions from: ...`
(`crates/opencode-tui/src/components/session_message.rs:493-500`), so the
ScopeMux reminder is rendered verbatim as markdown in the user message.

Actual shape from a Qwen `software-analysis` turn:

```text
<system-reminder>
ScopeMux search context (evidence only; the runtime decides what to include):
- [exact] /home/matrillo/repos/software-analysis/analysis/TGT-0005/scripts/inventory_dotnet.py :: inventory_dotnet.py.main.assemblies - scopemux: /home/matrillo/repos/software-analysis/analysis/TGT-0005/scripts/inventory_dotnet.py [matched: 12,200,60,analysis,bin,committed,core,development,direct,exist,files,first,get,gitignored,id,identified,if,lib,list,mappings,md,mkdir,name,next,not,out,path,per,provenance,re,read,real,resolved,source,staged,steam,target,tgt,yet]
- [exact] /home/matrillo/repos/software-analysis/analysis/TGT-0005/scripts/inventory_dotnet.py :: inventory_dotnet.py.main.behaviors - scopemux: /home/matrillo/repos/software-analysis/analysis/TGT-0005/scripts/inventory_dotnet.py [matched: ...]
- [exact] /home/matrillo/repos/software-analysis/analysis/TGT-0005/scripts/inventory_dotnet.py :: inventory_dotnet.py.main.campaign - scopemux: /home/matrillo/repos/software-analysis/analysis/TGT-0005/scripts/inventory_dotnet.py [matched: ...]
</system-reminder>
```

This is ugly and confusing: the same absolute path appears several times, the
provenance repeats the path, and the matched-term list is mostly noise. It does
not communicate "one file, three blocks, mostly duplicate candidates" even
though that is what happened.

## Proposed improvement

Replace the raw reminder in the default transcript with a compact pull summary.
The model-facing reminder can stay as-is for now; this is a client-side
presentation change.

Single-file example:

```text
ScopeMux · search · fresh · 349/400 tok
  1 file / 3 blocks · 14 candidates -> 1 unique (11 duplicate, 2 empty)
  analysis/TGT-0005/scripts/inventory_dotnet.py · exact
```

Multi-file example:

```text
ScopeMux · search · fresh · 349/400 tok
  pulled 2 files / 4 blocks from 14 candidates (10 duplicate)
  • analysis/TGT-0005/scripts/inventory_dotnet.py · exact · 3 blocks
  • tools/intake.py · heuristic · 1 block
  offered, not yet read by the turn
  [show raw evidence]
```

Zero-useful-context / fallback example:

```text
ScopeMux · search · no useful candidates after dedupe -> generic fallback (no injection)
```

Behavior:

- Header shows provider, representation, freshness, and injected/budget tokens
  when available.
- Body shows **distinct** files and a block count per file; collapse duplicate
  paths and drop empty entries visually even before BUG-141 fixes the source.
- Show candidate totals and unique/duplicate/empty counts so the user can see
  why a pull does or does not look useful.
- Hide the raw `[matched: ...]` list and the `scopemux:` provenance noise by
  default.
- Keep a raw view behind an explicit action (a debug toggle or a `debug`
  command) for troubleshooting.
- When the turn has already read or cited a pulled path, show a small
  `used`/`read` marker; if that is not available in the first slice, show
  `offered` and leave the marker for a follow-up.
- Use workspace-relative paths in the display when possible; reserve absolute
  paths for the raw view.

Implementation direction:

- Prefer structured message metadata (`retrieval_provider`,
  `retrieval_profile`, `retrieval_representation`, `retrieval_candidate_count`,
  `retrieval_budget`, `retrieval_fallback_reason`, `retrieval_freshness`,
  `retrieval_injected_tokens`, and `retrieval_candidates`) over re-parsing the
  reminder text. The metadata is already written in `prompt.rs`.
- Fall back to parsing the reminder for messages persisted before the metadata
  was recorded.
- Detect the ScopeMux reminder with a prefix check on the first line
  (`ScopeMux ` / `ScopeMux search context`) so it is not confused with
  instruction reminders.
- Do not change the model-facing retrieval text in this card; terser model
  text is a separate token-efficiency concern and must not be smuggled in.

## Scope

- TUI transcript rendering for user messages that carry a ScopeMux reminder or
  retrieval metadata.
- A compact summary model/helper and a raw-evidence escape hatch.
- Tests with fixtures for one file, multiple files, duplicate-only, empty
  candidates, fallback, and no-candidate cases.
- No change to retrieval ranking, activation, budgets, fallback policy, or the
  model-facing prompt.

## Execution policy (owner, 2026-12-24)

- Implement in a dedicated temporary worktree; one card = one branch = one PR
  targeting `development`.
- Merge the PR to `development` after local verification; QA runs on the merged
  `development` build.
- After merge, leave this card in `qa` (not `done`) for later owner testing.
- Remove the worktree and merged branch before finishing; never merge to `main`.

## Non-goals

- Fixing duplicate/empty candidates in the provider (`BUG-141`).
- Fixing relevance, stopwords, or activation policy (`SCOPE-028`).
- Changing the model-facing reminder format or token budget.
- Adding a new telemetry system or dashboard.
- Showing prompt/response text or secrets.

## Acceptance criteria

- [ ] A ScopeMux-bearing turn no longer renders the raw `<system-reminder>` in
      the default transcript.
- [ ] The default display shows provider, representation, freshness, budget /
      injected tokens, distinct files/blocks, and candidate total ->
      unique/duplicate/empty counts when available.
- [ ] Duplicate paths are collapsed; empty paths are not displayed as files.
- [ ] The raw evidence remains accessible through an explicit debug action.
- [ ] A fallback/no-useful-candidate turn shows a clear "no injection" line.
- [ ] Old persisted messages still render acceptably via the parsing fallback.
- [ ] `is_instruction_reminder` behavior and existing AGENTS.md hiding tests are
      unchanged.
- [ ] Tests cover the fixtures listed above; no prompt/response text is
      introduced into the display.

## Verification

- Unit tests for the summary renderer and reminder detection.
- TUI snapshot/span tests for the single-file, multi-file, duplicate-only,
  empty, and fallback fixtures.
- Live `ort` run on `software-analysis` with Qwen via the OIZG endpoint: confirm
  the compact summary appears and the raw reminder is only visible via the
  debug action.

## Boundary with the compaction cards

This card is the **live chat transcript** display for a ScopeMux-bearing turn.
It is distinct from:

- `BUG-134` (existing) — the `Session compacted` disclosure arrow/layout; reuse
  its expand/collapse affordance where useful, but do not fold this card into
  the compaction view.
- `BUG-135` (existing) — compaction must hide synthetic ScopeMux reminders and
  show the full injected compaction payload. This card must not reintroduce a
  raw reminder into the transcript or into compaction.

## Related

- `BUG-141` — deduplicate candidates and drop empty paths at the source
- `SCOPE-028` — relevance gate, stopword-aware matching, and task-class
  activation
- `BUG-142` — perf telemetry duplicate emission and endpoint locality
- `SCOPE-029` — candidate-quality, tool-use, and task-outcome telemetry joins
- `SCOPE-027` — the `software-analysis`/Qwen telemetry analysis that exposed the
  display and retrieval-quality problems
- `EVAL-011` — delayed re-evaluation after the fixes and several weeks of usage
- `H-036` — handoff that sequences this card first
- `BUG-134` / `BUG-135` (existing compaction cards) — boundary above
- `wiki/workspace-intelligence.md`, `wiki/agent-evaluation-strategy.md`
