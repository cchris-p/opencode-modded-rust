---
id: "REFACTOR-002"
title: "Remove the opt-in DeepSeek Anthropic-Messages transport"
priority: "P3"
type: "refactor"
area: "REFACTOR"
spec: "invariants/providers.md"
status: "todo"
created: "2026-12-11"
---

# Remove the opt-in DeepSeek Anthropic-Messages transport

## Summary

Remove the unused, opt-in DeepSeek Anthropic-Messages transport
(`crates/opencode-provider/src/deepseek_anthropic.rs`) and every switch that can
select it. `/chat/completions` remains the only DeepSeek transport.

This is not the Anthropic provider. The `anthropic` provider and its transport
are out of scope and must not be changed.

## Why this exists

Owner decision (2026-12-11): the transport has no use in this product and should
be removed. It is not part of the DeepSeek Harness adoption; it was an ORT-only
experiment against DeepSeek's additional Anthropic-Messages-compatible endpoint
(`https://api.deepseek.com/anthropic/v1/messages`). It still targets DeepSeek
models, not Anthropic models.

The experiment measured a null result (no cache/latency win), so
`/chat/completions` stayed the default and the transport stayed opt-in. The owner
will never select it. Keeping an unused alternate wire path, its environment
variable, its tests, and its invariant line is dead capability.

## Scope

- Delete `crates/opencode-provider/src/deepseek_anthropic.rs`.
- Remove the module export/import and the `DeepSeekAnthropicProvider` branch in
  `crates/opencode-provider/src/bootstrap.rs`.
- Remove `deepseek_transport_is_anthropic`, the `transport` provider option, and
  the `DEEPSEEK_TRANSPORT` environment variable.
- Remove the DeepSeek Anthropic conversion, request, and response tests.
- Update `invariants/providers.md` to drop the opt-in transport rule.
- Update active docs/notes that still advertise the switch
  (`docs/research/RESEARCH-008-deepseek-harness-vs-opencode.md`,
  `boards/qa/evaluate-deepseek-harness-integration-into-ort.md`). Archived
  handoffs may keep their historical record, but must not present the transport
  as a live capability.
- Confirm no remaining reference to `DEEPSEEK_TRANSPORT`, `transport =
  "anthropic"`, or `deepseek_anthropic` selects or documents a live transport.

## Non-goals

- Do not remove or modify the separate `anthropic` provider.
- Do not change the default DeepSeek `/chat/completions` path, metadata, effort
  variants, or cache-prefix behavior.
- Do not rewrite historical archive handoffs beyond a clear superseded note.

## Done when

- `deepseek_anthropic.rs` and all selection code are gone.
- `cargo fmt --all -- --check`, `cargo check`, `cargo clippy --workspace
  --all-targets`, and the affected provider/session tests pass.
- `invariants/providers.md` and active docs describe only the
  `/chat/completions` transport.
- A clean build with `DEEPSEEK_TRANSPORT=anthropic` set still uses
  `/chat/completions` and does not select a removed path.

## Notes

- Owner request: 2026-12-11 — "card it for removal later."
- Related: `RESEARCH-008`, `H-017`, `FEAT-093`.
- The transport is currently opt-in only; no default behavior depends on it.
