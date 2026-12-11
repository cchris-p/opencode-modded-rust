
## Dev Notes

- Added `crates/opencode-tool/src/shims.rs`: the three shim identifiers, full registry records (owner, trigger, cost per firing, kill switch, retirement, board link, related item), process firing counters, env kill switches, the `qwen*` model-class predicate, `ShimActivation`, and the top-level union flattener.
- `qwen*` gates `skill-schema-flatten` and `tool-call-repair`; `repetition-guard` is universal. Activation is resolved once per live turn in `prompt.rs` and per executor turn in `opencode-agent`.
- The live prompt loop applies the schema-flatten pass to resolved tool definitions when active and records its firing; the `skill` tool reads the repair flag from `ToolContext.extra` and falls back to an actionable error listing names + example when the shim is inactive.
- The repetition guard keeps the operator kill switch and now records its firing through the shim registry (`repetition_guard_trips()` reads the same counter).
- Documented the registry and kill switches in `wiki/harness-substrate.md`, `README.md`, `invariants/providers.md`, and `invariants/future-proofing.md`, with the explicit `qwen*` -> capability-profile migration note (`FUTURE-PROOFING-003`/`-015`).

### Verification

- `cargo test -p opencode-tool` — 94 passed (predicate, kill switch, counter, registry completeness, flatten, gated repair).
- `cargo test -p opencode-session` — 197 lib passed.
- `cargo test -p opencode-agent` — 22 passed.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` — clean (warnings only, no errors).
- `cargo fmt --all` — clean.
