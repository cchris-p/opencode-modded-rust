---
id: "REFACTOR-002"
title: "Remove the opt-in DeepSeek Anthropic-Messages transport"
priority: "P3"
type: "refactor"
area: "REFACTOR"
spec: "invariants/providers.md"
status: "qa"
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
- The transport was opt-in only; no default behavior depended on it.

## Dev Notes

- Removed `crates/opencode-provider/src/deepseek_anthropic.rs`; dropped the
  `deepseek_anthropic` module and the `DeepSeekAnthropicProvider` import/branch.
- `deepseek` now always constructs `DeepSeekProvider`;
  `deepseek_transport_is_anthropic`, the `transport` provider-option lookup, and
  `DEEPSEEK_TRANSPORT` are gone.
- Removed `deepseek_transport_option_selects_anthropic`; updated
  `invariants/providers.md` to state DeepSeek has exactly one
  `/chat/completions` transport.
- Marked the historical transport sections in `RESEARCH-008`, the
  `RESEARCH-008` QA card, and archived `H-017` as superseded; no live-capability
  wording remains.

### Verification (2026-12-11)

- `cargo fmt --all -- --check` — pass.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace` — pass (only
  pre-existing `opencode-cli` dead-code warnings).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` — pass
  (only pre-existing warnings).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-provider --lib` — 162
  passed.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session --lib -- --skip
  test_find_up_walks_parents --skip test_find_up_stops_at_stop_dir` — 194 passed.
- `test_find_up_walks_parents` and `test_find_up_stops_at_stop_dir` fail
  identically on the main `development` checkout; pre-existing macOS temp-path
  tests, unrelated to this change.
- `rg` confirms no code reference to `DEEPSEEK_TRANSPORT`, `deepseek_anthropic`,
  or `DeepSeekAnthropicProvider`; setting the env var cannot select a removed
  path.

## Merge

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/253
- Merged into `development` as `b375e23` (2026-12-11); CI `fmt`, `check`,
  `clippy`, `test`, and `native` all passed.
- Remaining gate: owner QA on the merged `development` build.

## QA / Next Steps

1. On a `development` build at or after `a9d4d79`, confirm the normal DeepSeek
   path still replies over `/chat/completions` (for example the `deepseek`
   provider with `deepseek/deepseek-flash`).
2. Run the same prompt with `DEEPSEEK_TRANSPORT=anthropic`; it must behave
   identically because the environment variable is no longer read and no
   alternate DeepSeek transport exists.
3. Re-run `cargo test -p opencode-provider --lib`; the two `test_find_up_*`
   failures in `opencode-session` are pre-existing and unrelated.
4. After owner QA, move `REFACTOR-002` to `done`.
5. Include `REFACTOR-002` and the `FEAT-093` effort-parity fix in the next
   `development -> main` release (for example `v0.1.15`), then re-run the
   `FEAT-093` QA steps on that released build.
