---
id: "BUG-087"
title: "Stream incremental output deltas for token-rate rendering parity with vanilla"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-06"
updated: "2026-12-13"
---

# Stream incremental output deltas for token-rate rendering parity with vanilla

## Summary

Assistant output appears in the TUI as chunky ~200ms steps and feels significantly slower than
vanilla OpenCode for the same model and provider. The cause is architectural: ORT renders streamed
text by refetching the whole session on a timer instead of consuming incremental part deltas, so the
user sees ~5 updates/second rather than token-rate output. This card adds vanilla-style
`message.part.delta` streaming so text, reasoning, and tool output appear continuously.

## Reported behavior

- Assistant text visibly arrives in blocks roughly five times per second, not smoothly per token.
- The same prompt/model/provider completes at the same wall-clock time as vanilla but *looks* much
  slower because the transcript updates in large jumps.
- The effect is most obvious on long answers and during reasoning.

## Root cause

The streaming path was built around full-session snapshots, and BUG-027 reduced the resulting
freeze by coalescing the TUI's refetch cadence rather than by streaming deltas:

- The prompt loop appends streamed text/reasoning to the in-memory session and emits a full-session
  snapshot at most every 50ms (`crates/opencode-session/src/prompt.rs`, `maybe_emit_session_update`).
- The server applied each snapshot and broadcast a payload-less `session.updated`
  (`crates/opencode-server/src/routes.rs`, `run_prompt_turn` update task).
- The TUI answered each `session.updated` with two blocking `GET`s for the whole session, but only
  every `STREAM_SYNC_MIN_INTERVAL = 200ms` (`crates/opencode-tui/src/app/app.rs`), so text is
  refreshed about five times per second.
- Vanilla instead emits a per-token `message.part.delta` (`{ sessionID, messageID, partID, field,
  delta }`) from `Session.updatePartDelta` and the client appends in place
  (`packages/opencode/src/session/processor.ts:517`, `session.ts:877`).

## Fix

- Session layer: `SessionUpdateHook` now carries `SessionUpdate::Snapshot(Box<Session>)` or
  `SessionUpdate::Delta(SessionDelta { session_id, message_id, field, offset, delta })`. The stream
  loop emits a delta on every `TextDelta`/`ReasoningDelta`, where `offset` is the byte offset at
  which the append begins (`prompt.rs`, `emit_delta` / `append_delta_part`).
- Server: forwards deltas to the event bus as `message.part.delta` and broadcasts `session.updated`
  only when the message/part **structure** changes, not when existing text merely grows
  (`routes.rs`, `run_prompt_turn`).
- TUI: handles `message.part.delta` and appends in place via
  `SessionContext::append_part_delta`. The offset makes application idempotent when a structural
  refetch races ahead: an already-covered prefix is skipped, and a real gap requests a coalesced
  resync. The periodic 2s full refetch is disabled while a turn is `Running` so it cannot roll local
  text back to an older server snapshot and drop already-rendered deltas.

## Scope

- Emit and forward incremental text/reasoning deltas during a streaming turn.
- Apply deltas in place in the TUI and keep structural updates on the existing refetch path.
- Keep the server's persisted/in-memory session state current via the existing snapshot path.

## Non-goals

- Provider transport changes (SSE parsing is already correct).
- Per-token rendering of tool-call argument JSON (tool calls still appear at step boundaries).
- Reworking the bounded-render work tracked by BUG-049.
- Subagent session streaming to the parent TUI (its hook is `None` today).

## Done when

- Assistant text and reasoning render continuously at token rate, not in ~200ms refetch chunks.
- Structural changes (new assistant message, new text/reasoning part, tool call, tool result) still
  appear promptly.
- No duplicate or dropped text when a structural refetch interleaves with deltas.
- `cargo check`, `cargo clippy`, and the `opencode-session`, `opencode-server`, and `opencode-tui`
  test suites pass.

## Verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace --all-targets`.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-session -p opencode-server -p opencode-tui --all-targets`.
- `cargo test -p opencode-session --lib`, `cargo test -p opencode-server --lib`,
  `cargo test -p opencode-tui --lib`.
- Live: `ort-build && ort`, request a long answer, and confirm text flows continuously; compare
  against vanilla for the same model.
- New unit tests cover delta emission with byte offsets and idempotent/gap handling in
  `SessionContext::append_part_delta`.

## Related Items

- `BUG-027` Session keeps freezing during thinking mode - predecessor; its 200ms refetch coalescing
  removed the freeze but is the direct cause of the chunky output fixed here.
- `BUG-049` Fix long-session lag with a bounded render window - render-side cost; complementary, not
  replaced by this card.
- `BUG-022` `/thinking` toggle shows a line count instead of actual reasoning - same streaming/render
  path, reasoning display only.
- `FUTURE-PROOFING-007` Build the harness efficiency scoreboard against vanilla - this card removes an
  actual harness-caused latency/feel regression that scoreboard should reflect.
- `FUTURE-PROOFING-018` Continuous fleet-wide performance telemetry for the ORT harness - follow-up;
  this card fixes the rendering rate, that card measures and tracks the real tok/s and turn metrics
  across the fleet.

## Dev Notes

- 2026-12-06: Implemented incremental streaming across the session, server, and TUI crates.
  - `opencode-session/src/prompt.rs`: added `SessionDelta` and `SessionUpdate`; `SessionUpdateHook`
    now receives `SessionUpdate`; `append_delta_part` returns the pre-append byte offset and the
    text/reasoning arms emit offset-tagged deltas.
  - `opencode-server/src/routes.rs`: update task forwards `message.part.delta`; `session.updated`
    is emitted only on message/part count changes, tracked separately from the persistence
    fingerprint.
  - `opencode-tui/src/event.rs`, `app.rs`, `context/session_context.rs`: new `StateChange::PartDelta`,
    SSE parsing for `message.part.delta`, idempotent `append_part_delta`, and the streaming-period
    refetch guard.
  - Verification: workspace `cargo check` clean; clippy reports no new hard errors (boxing the
    snapshot avoided `large_enum_variant`); `opencode-session` 192, `opencode-server` 82, and
    `opencode-tui` 273 lib tests pass, including new delta tests.
- 2026-12-06: Opened PR #229 (base `development`); card left in `qa` for live verification of the
  streaming feel (`ort-build && ort`, long answer, compare against vanilla).
- Status: implementation complete on the PR branch; card left for QA verification of the live feel.

## Notes

- Relevant files: `crates/opencode-session/src/prompt.rs`, `crates/opencode-server/src/routes.rs`,
  `crates/opencode-tui/src/app/app.rs`, `crates/opencode-tui/src/event.rs`,
  `crates/opencode-tui/src/context/session_context.rs`.
- Vanilla reference: `$HOME/repos/opencode-modded` `dev`, pinned `f54ce313b`
  (`packages/opencode/src/session/processor.ts`, `session.ts`).

## Release (2026-12-06)

- Shipped in **v0.1.9** (release PR #231, merge `aa30164`, release `v0.1.9`).
- Fleet deploy verified at `aa30164` on all active machines: matrillobase1,
  matrillosub1/2, j8rsxy, webapps, jasper, panda-express, and xp-farmer (retried
  after a transient SSH-unreachable skip).
- Remaining gate: live QA on the released build — send a long answer in `ort`,
  confirm text/reasoning render continuously (not ~200ms refetch chunks) and
  compare the feel against vanilla. Card stays in `qa` until that is recorded.
- Policy (2026-12-06): inherently subjective live gate on shipped v0.1.9. Per
  `invariants/qa/README.md` (90-day shipped-unverified auto-close), if no defect
  is reported by **2027-03-06**, move to `done` (Fixed) with the ship/deploy
  evidence.

## QA — 2026-12-13 (owner)

- Owner: streaming is **"better but still chunky"** — improved, but output still
  does not feel fully continuous/token-rate versus vanilla.
- This is a live defect observation inside the 90-day shipped-unverified window,
  so the **2027-03-06 auto-close does not apply**. Card stays in `qa` for a
  token-rate follow-up (rendering cadence / delta delivery), not closed.