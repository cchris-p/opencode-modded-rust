---
id: "BUG-095"
title: "Skill tool loops on empty arguments: flatten the union schema and make the error actionable"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/skills/runtime.md"
status: "done"
created: "2026-12-11"
---

# Skill tool loops on empty arguments: flatten the union schema and make the error actionable

## Summary

A Qwen-via-Ollama session (`ses_802467b9cf564387efb691aedca7b0`) emitted the
`skill` tool **161 times in one turn**, all with `input: {}`. 160 returned the
identical error `Missing required field: provide either 'skill_name' or 'name'`,
and the model repeated the call because nothing in the response told it how to
recover. The model's own reasoning repeatedly resolved to pass `skill_name`, but
the parsed argument set was always empty.

This is the **tool-schema / tool-call-repair shim** half of the Qwen
tool-reliability work. The repetition guard that would have stopped the loop is
`BUG-096`; activation and shim-registry records are `FUTURE-PROOFING-019`.

## Root cause

- `SkillTool::parameters()` (`crates/opencode-tool/src/skill.rs:332-358`) is the
  only tool in the codebase with a top-level `anyOf` union
  (`anyOf: [{required:["skill_name"]},{required:["name"]}]`). Every other tool
  uses a plain object schema. The local Qwen/Ollama tool-call grammar emits `{}`
  for the union schema while serializing plain-object tools (`bash`, `grep`,
  `read`) correctly in the same turn.
- Empty/absent arguments are silently coerced to `{}`:
  - `parse_qwen_tool_call` defaults a missing `arguments` key to `"{}"`
    (`crates/opencode-provider/src/stream.rs:788`).
  - the deferred-call path deserializes with
    `unwrap_or_else(|_| empty object)` (`crates/opencode-provider/src/stream.rs:929-930`).
- The missing-name error (`crates/opencode-tool/src/skill.rs:180-196`) is static
  and, unlike the unknown-name error (`skill.rs:371-385`), does not list
  available skills or show the expected call shape, so a weak model cannot
  self-correct.

## Scope

1. **Flatten the schema.** In `SkillTool::parameters()` keep `type: "object"` with
   properties `name` (string), `skill_name` (string, alias), `arguments`
   (object), `prompt` (string), and set `"required": ["name"]`. Remove the
   top-level `anyOf`. Do not add a `oneOf`/`allOf` replacement.
2. **Preserve deserialization back-compat.** `SkillInput` and
   `resolve_skill_name` must keep accepting either `skill_name` or `name`
   (`skill.rs:21-32`, `:180-196`); no behavior change for existing callers.
3. **Stop silent empty-object coercion.** Replace the silent
   `unwrap_or_else(|_| {})` fallback on the skill/tool path with a detectable
   outcome (typed error and/or a `tracing::warn!` carrying the tool name), so a
   stripped argument set is distinguishable from a deliberate `{}`. Do not
   silently discard raw arguments.
4. **Make the missing-name response self-healing.** After skill discovery, the
   empty/missing-name case returns the available skill names plus a literal
   example call `{"name":"<skill>"}`. A bare `{}` call is treated as
   **list-and-return available skills with the example call** (this is the
   resolved behavior; not an error-only dead end).
5. **Guard the class of defect.** Add a schema test/lint asserting no tool's
   `parameters()` emits a top-level `anyOf`/`oneOf`/`allOf`, so a future union
   cannot reintroduce the degeneration.

## Acceptance Criteria

- With the flattened schema, a Qwen-via-Ollama (or fixture-replayed) `skill` call
  carrying a valid name executes and returns skill content; it no longer
  degenerates to `{}`.
- A `skill {}` call returns a response that lists available skill names and the
  expected call shape.
- A fixture replay of the recorded loop no longer reproduces: the call carries
  arguments, so the model is not fed a static dead-end error.
- Unit tests cover the schema shape (no top-level union), the empty/missing-name
  response content, and `name`/`skill_name` back-compat.
- `cargo test -p opencode-tool` and the provider fixture tests pass;
  `cargo fmt --all -- --check` is clean.

## Non-Goals

- The cross-step repetition/doom-loop guard (`BUG-096`).
- Changing skill discovery/listing or per-step system-prompt reinjection
  (`SKILLS-005`).
- Model-specific prompts beyond the tool schema and error/response changes.
- Building the capability-profile store (`FUTURE-PROOFING-003`/`-015`).

## Verification

- `opencode-tool` unit tests: schema has no top-level union; empty/missing-name
  response lists names + example; `name` and `skill_name` both resolve.
- Provider fixture replay: a stream that previously yielded `input: {}` for
  `skill` now yields parsed arguments; assert `skill` executes.
- Optional live check: `ollama/qwen3:30b` headless — a `skill` call with an
  installed skill name executes exactly once.

## Related Items

- `BUG-006`, `BUG-060`, `BUG-062` — DeepSeek/Qwen native tool-call normalizers
  (the existing "ported capabilities" this shim extends).
- `SKILLS-005` — skill referencing/reinjection; introduced the free-form `name`
  that left the union schema behind.
- `BUG-096` — live repetition guard.
- `FUTURE-PROOFING-019` — Qwen shim activation and shim-registry records.
## Dev Notes

- Flattened `SkillTool::parameters()` to a plain object with `required: ["name"]`; removed the top-level `anyOf` with no union replacement.
- Kept `name`/`skill_name` back-compat in `SkillInput`/`resolve_skill_name` (added an execution test for the alias).
- Empty/missing name now lists discovered skill names and a literal example call (`{"name":"<skill>"}`) as an executable list-and-return response.
- Replaced the silent `{}` fallbacks in the Qwen native tool-call parser/deferred path with `tracing::warn!` carrying the tool name and raw arguments.
- Added schema-shape and empty-arguments tests; provider test documents that a call without an `arguments` key remains detectable.

### Verification

- `cargo test -p opencode-tool` — 87 passed.
- `cargo test -p opencode-provider` — all passed.
- `cargo fmt --all` — clean.
### PR

- PR #251 merged into `development`; awaiting QA on the merged build.

### QA evidence

- Development HEAD: `f547c00` (after PR merge); binary `target/debug/opencode-modded-rust`.
- `QA_BIN="$PWD/target/debug/opencode-modded-rust" scripts/qa/ort-qa.sh all` — `ort-qa: ALL CHECKS PASSED`.
- `cargo fmt --all -- --check` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` — clean (warnings only, no errors).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test --workspace --exclude opencode-cli -- --test-threads=1` — all suites passed (0 failures).
- Re-verified by agent 2026-12-13 at HEAD `58c2734`: rebuilt binary (`cargo build -p opencode-cli` with prebuilt native) + `QA_BIN=target/debug/opencode-modded-rust scripts/qa/ort-qa.sh all` — `ort-qa: ALL CHECKS PASSED`.
