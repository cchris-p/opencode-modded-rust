---
id: "FEAT-010"
title: "Anthropic provider tool transport parity"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-09-09"
---

# Anthropic provider tool transport parity

## Summary

The Rust Anthropic provider cannot carry tools to the model at all. `AnthropicRequest` (`crates/opencode-provider/src/anthropic.rs:228-239`) has no `tools` field, and `convert_request` (`anthropic.rs:99-144`) never reads `ChatRequest.tools`. Tools that `BUG-004` attaches on the session path will be silently dropped for any Anthropic model.

## Why this exists

`BUG-004` makes the coding-session prompt path attach an agent system prompt, environment block, and permission-filtered tool set. The session layer cannot rely on every provider honoring tools by default: `OpenAIProvider` serializes what it is given, but Anthropic structurally cannot receive tools today. This is a provider-boundary gap, not a session-layer gap.

## Scope

- Add a `tools` field to `AnthropicRequest` with reference-compatible Anthropic tool schema serialization.
- Convert `ChatRequest.tools` (`ToolDefinition` → Anthropic `tool` objects) in `convert_request`.
- Ensure `Role::System` messages (used to carry the system prompt) still lift into the Anthropic `system` parameter as they do today, and do not collide with the request `system` field.
- Preserve tool-call and tool-result round-trips through the Anthropic stream parser so declared tools execute and results return to the session.
- Verify against the live Anthropic path used in `BUG-003` QA (`anthropic/claude-haiku-4-5` or equivalent configured model).

## Non-goals

- Rewriting the Anthropic transport or auth.
- Provider breadth beyond the daily-driver path tracked here.

## Done when

- A session on an Anthropic model receives the declared tool set and the model can issue tool calls that execute and return results.
- The system prompt still reaches Anthropic as its `system` parameter.

## Recommended verification

- `cargo check -p opencode-provider`
- `cargo test -p opencode-provider anthropic`
- Live: `./target/debug/opencode run -m anthropic/<model> "List the files in this workspace"` and confirm tool calls execute.

## Related Items

- `PHASE-002` (phase parent)
- `BUG-004` Coding sessions run as bare chat (foundation this follows)
- `BUG-003` Session stops completely after first prompt
- `START-019` Add native Ollama support for the local-model-first V1 path

## Notes

- Coordinate with `BUG-004`; implement only after the session path can actually attach tools.

## Live reproduction (2026-12-27)

`ses_a36c27f0fb744ecaa4c723b0eed661bf` on `lapis`, `anthropic/claude-opus-5-6` on `v0.1.31`:
the model produced a normal completion (2358 output tokens) but the persisted turn is a single
text part containing tool-call markup (`<function=skill>`, `<function=bash>`, `<skill_content>`,
`<tool_result>`) and the turn ends — no `ToolCall`/`ToolResult` parts, no tool loop. The system
prompt says tools are available, but this provider never sends `tools` and cannot carry
`tool_use`/`tool_result`, so the model cannot act. Confirms the "describes the situation and stops"
shape is this gap, not model quality. Sibling of `BUG-118` (empty-thinking-first wedge, now fixed
in `v0.1.31`).

## Implementation (2026-12-27)

Implemented native Anthropic tool transport in `crates/opencode-provider/src/anthropic.rs`:

- `AnthropicRequest` now carries `tools: Option<Vec<AnthropicTool>>`; `convert_request` maps
  `ChatRequest.tools` (`ToolDefinition` → `{name, description, input_schema}`).
- `AnthropicContent` gained `tool_use` (`id`, `name`, `input`) and `tool_result`
  (`tool_use_id`, `content`, `is_error`); `convert_request` maps `ContentPart` tool parts into them.
- Messages containing `tool_result` are forced to the `user` role (ORT stores tool results on an
  assistant-role message; Anthropic requires tool results in a user turn).
- Multiple system messages (stable prompt + dynamic context) are now concatenated into Anthropic's
  single `system` value instead of the last writer silently dropping the stable prompt.
- Extended thinking is disabled when tools are attached: the provider does not persist/replay
  Anthropic `thinking` signatures, so thinking + tool rounds would produce an invalid follow-up.
- Streaming already used the stateful parser (`tool_use` blocks → `ToolCallStart`/`ToolCallDelta`),
  fixed under `BUG-118`.

Tests: `convert_request_carries_tools_and_tool_roundtrip`,
`convert_request_concatenates_system_messages` (plus the existing empty-text and parser tests).

Live validation on `jasper` with a local dev build, real server/session path, `anthropic/claude-haiku-4-5`
and `anthropic/claude-opus-5-6`: prompt to read `/tmp/orttooltest/target.txt` produced
`text → toolCall(read) → toolResult → final text` and the exact file contents. `[tool] read` observed.

## Released and re-validated (2026-12-27)

Released in `v0.1.32` (main merge `f025f02`); deploy poll state `v0.1.32 f025f02…`, `jasper` and
`j8rsxy` (lapis) `ok / verified`.

Post-deploy re-test on `jasper` with the stable `v0.1.32` binary (real server/session path,
`run --attach`), prompt to read `/tmp/orttooltest/target.txt`:
- `anthropic/claude-haiku-4-5`: `[tool] read`, report matches file contents.
- `anthropic/claude-opus-5-6`: `[tool] read`, report matches file contents.

## QA pass (2026-12-27)

Owner confirmed the Anthropic tool path works on the deployed `v0.1.32` build. Promoting to done.
Verified end-to-end on `jasper` (stable `v0.1.32`) with `anthropic/claude-haiku-4-5` and
`anthropic/claude-opus-5-6`: tools are sent, the model issues a real `tool_use`, ORT executes it,
the `tool_result` round-trips, and the model answers from the result.
