---
id: "BUG-096"
title: "Add a live repetition guard and a non-zero default backstop for unbounded agent loops"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-12-11"
---

# Add a live repetition guard and a non-zero default backstop for unbounded agent loops

## Summary

The live agent loop in `crates/opencode-session/src/prompt.rs` has no repetition
guard, and the default `build` agent is unbounded (`max_steps: None`,
`crates/opencode-agent/src/agent.rs:207`) while `OPENCODE_RUN_TIMEOUT_MS` is
disabled by default (vanilla parity). A model that repeats an identical failing
tool call can therefore run unbounded. The recorded session produced **161
identical `skill` calls and 5.6M input tokens in a single turn**.

The only doom-loop detector that exists —
`StreamProcessor::record_tool_call_for_doom_loop`
(`crates/opencode-session/src/llm.rs:262`, threshold 3 at `llm.rs:22`) — is
**dead for the live path**: `StreamProcessor` is not constructed by the
server/prompt loop (only inside `llm.rs` and its tests). The live path check
`blocked` (`llm.rs:376`) never runs for real turns.

This is the **repetition-guard shim**. The empty-arguments root cause is
`BUG-095`; activation and shim-registry records are `FUTURE-PROOFING-019`.

## Scope

1. **Cross-step repetition guard in the live loop.** In
   `crates/opencode-session/src/prompt.rs` (step counter at `:1336`,
   `step += 1` at `:1530`, tool batch at `:2398`), keep a rolling window of
   completed `(tool_name, canonical_json(input))` pairs and trip at **3
   identical** consecutive calls. On trip, finalize the turn via
   `finalize_incomplete_turn` with a clear, user-visible terminal message and
   stop issuing provider requests. Also cover the identical-tool-result-error
   case.
2. **Non-zero default backstop for `build`.** Set the unbounded `build` agent's
   `max_steps` to a bounded default of **200** (≈4× the general agent's 50 and
   far above normal turns) as defense-in-depth, and document it under "Runtime
   bounds" in `README.md` plus the `AGENTS.md` runtime-bounds note as an
   intentional deviation from vanilla parity. The repetition guard is the
   primary protection; this ceiling is the secondary bound.
3. **Reconcile the dead guard.** Either wire `StreamProcessor` into the live
   path or remove/relabel its doom-loop code so it no longer implies protection
   that is not wired. Do not leave two conflicting definitions of "the guard".
4. **Emit a firing signal.** Log a structured `tracing::warn!` with the repeated
   `(tool_name, input)` when the guard trips, and expose a counter for
   `FUTURE-PROOFING-019`'s shim firing metric.

## Acceptance Criteria

- Replaying the recorded pattern (N identical `(skill, {})` calls) terminates at
  the threshold with a user-visible terminal message and no unbounded token
  growth.
- Legitimate repeated tool use with **different** inputs (e.g. three distinct
  `write`s) is not blocked.
- A default-env `build` turn can no longer run an unbounded identical-call loop;
  `max_steps` is 200 unless explicitly overridden.
- Tests cover: guard trips at 3 identical calls; does not trip on distinct
  inputs; backstop bound is applied; guard firing is logged/counted.
- `cargo test` for `opencode-session`/`opencode-agent` passes;
  `cargo fmt --all -- --check` is clean.

## Non-Goals

- Fixing the empty-arguments root cause (`BUG-095`).
- Changing unrelated provider parsers.
- Re-enabling `OPENCODE_RUN_TIMEOUT_MS` as the sole backstop (the guard and the
  bounded `max_steps` are the backstops).
- General prompt-loop refactors.

## Dependencies

- Independent of `BUG-095` (can land in either order); both feed
  `FUTURE-PROOFING-019`.

## Verification

- Fixture unit test driving `prompt.rs` with N identical `(tool, {})` results.
- Bounded-`max_steps` test on the `build` agent definition.
- Manual/fixture check that three distinct `write`/`bash` calls proceed.
- `bd`/log evidence that the guard emitted the structured warning.

## Related Items

- `BUG-071` — max-steps silent session stop (the visible-terminal precedent the
  guard reuses).
- `BUG-075` — session timeout vanilla parity (why the time budget is off).
- `BUG-028` — wedged tool-call history from unresolved calls.
- `BUG-095` — skill schema/repair shims.
- `FUTURE-PROOFING-019` — Qwen shim activation and shim-registry records.
## Dev Notes

- Added a live cross-step `RepetitionGuard` in `prompt.rs`: a rolling window of `(tool_name, canonical_json(input))` that trips at **3 identical** calls in a row, finalizes the turn with `finish_reason = "repetition-guard"`, writes a visible terminal message, and stops issuing provider requests.
- Repeated calls with different inputs (three distinct `write`s) are not blocked.
- Emits a structured `tracing::warn!` on trip and increments a process-level `repetition_guard_trips()` firing counter for `FUTURE-PROOFING-019`.
- Set the `build` agent `max_steps` to **200** as an intentional parity deviation; documented under "Runtime bounds" in `README.md` and `AGENTS.md`.
- Removed the unwired `StreamProcessor` doom-loop code (`DOOM_LOOP_THRESHOLD`, `ProcessorEvent`, `take_events`, `completed_tool_parts`) so there is one guard, in the live loop.

### Verification

- `cargo test -p opencode-session` — 197 lib passed (+ integration/doc).
- `cargo test -p opencode-agent` — 22 passed.
- New tests: guard trips at 3 identical calls with a visible terminal; distinct inputs do not trip; `build.max_steps == 200`.
- `cargo fmt --all` — clean.
### PR

- PR #252 merged into `development`; awaiting QA on the merged build.

### QA evidence

- Development HEAD: `f547c00` (after PR merge); binary `target/debug/opencode-modded-rust`.
- `QA_BIN="$PWD/target/debug/opencode-modded-rust" scripts/qa/ort-qa.sh all` — `ort-qa: ALL CHECKS PASSED`.
- `cargo fmt --all -- --check` — clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` — clean (warnings only, no errors).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test --workspace --exclude opencode-cli -- --test-threads=1` — all suites passed (0 failures).
- Re-verified by agent 2026-12-13 at HEAD `58c2734`: rebuilt binary (`cargo build -p opencode-cli` with prebuilt native) + `QA_BIN=target/debug/opencode-modded-rust scripts/qa/ort-qa.sh all` — `ort-qa: ALL CHECKS PASSED`.
