---
id: "BUG-091"
title: "A provider stream that ends mid-thinking without a terminal finish is silently treated as a completed turn"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-09"
updated: "2026-12-09"
---

# A provider stream that ends mid-thinking without a terminal finish is silently treated as a completed turn

## Intake

- Source: owner report (2026-12-09).
- Severity: P1 — the default `deepseek` path can end a turn with no output and no
  error, so the user cannot tell a truncated reply from a completed one; the only
  workaround is to re-issue the prompt.
- Product: `opencode-modded-rust` (session prompt loop / provider stream handling).
- Child of `EPIC-001` (DeepSeek default-model reliability hardening), Option B
  "enforce a terminal-state / liveness invariant".

## Symptoms

- On the default `deepseek/deepseek-flash` model, a reasoning ("thinking") turn
  sometimes produces nothing visible and then simply stops. Thinking is hidden by
  default, so the user sees an empty turn with no error.
- No terminal error is recorded: the assistant message is persisted as if it
  completed normally (only `completed_at`, no `finish_reason`, no `error`).

## Parity question (vanilla vs ORT)

- Vanilla surfaces this class of failure:
  - `finish_reason: "network_error"` becomes a retryable
    `ProviderResponseStreamError` (`packages/opencode/src/session/llm/ai-sdk.ts`).
  - The native aggregate path fails with "Provider stream ended without a terminal
    finish event" (`packages/llm/src/route/client.ts`).
- Vanilla is not literally "always" an error (a clean EOF on its own streaming
  path can also end silently), but it is materially more reliable than ORT here.
- ORT had **no** `network_error` handling and treated a clean EOF
  (`stream.next() -> None`) as a normal end-of-turn.

## Reproduction

- Replay a DeepSeek SSE body that emits reasoning (and optional partial text) then
  closes with no `finish_reason` and no `[DONE]`
  (`crates/opencode-provider/tests/fixtures/deepseek/no_finish_no_done.sse`).
- Also replay a body whose last chunk carries `finish_reason: "network_error"`
  (new fixture `network_error.sse`).
- Before this fix: the loop broke on `None`, finalized the partial assistant
  message with `completed_at` only, and returned `Ok(())` — silently.

## Root cause

`crates/opencode-session/src/prompt.rs` (the live `SessionPrompt` loop used by
`run_prompt_turn` and subagent prompts):

- `Ok(StreamEvent::Done | StreamEvent::Finish) => break` and `next == None =>
  break` were indistinguishable.
- A `FinishStep` was recorded as a normal step regardless of its `finish_reason`,
  so `network_error` / `insufficient_system_resource` were persisted as clean
  stops.
- After the loop there was no "did we ever see a terminal finish?" check, so a
  truncated stream fell through to the normal finalize path.

Documented before the fix by
`crates/opencode-session/tests/deepseek_fixture_harness.rs`
(`body_close_without_finish_still_terminates`) and `EPIC-001`.

## Fix

`crates/opencode-session/src/prompt.rs`:

- Track `saw_terminal_finish` per step; set it on `Done`, `Finish`, or a
  `FinishStep` carrying a `finish_reason`.
- Map interruption finish reasons (`network_error`,
  `insufficient_system_resource`, `server_error`, `error`) to a descriptive error
  instead of a clean stop.
- After the loop, if the stream was not user-cancelled and never produced a
  terminal finish, fail the turn with a descriptive, provider-tagged error.
- Error text names the provider/model, the interrupting `finish_reason` (if any),
  and how much output arrived (`N reasoning char(s), N text char(s), N tool
  call(s)`), and tells the user to re-issue the prompt. The server's existing
  error path renders it as a visible `Provider error: ...` assistant message.
- The partial output that streamed before the close is preserved in the session.

Automatic retry of `network_error` (vanilla retries it via its retry policy) is
not included in this change; the turn now surfaces the error clearly instead of
silently succeeding. Noted as a possible follow-up.

## Verification

- `cargo check -p opencode-session --tests` clean.
- `cargo test -p opencode-session`: 196 lib + 3 fixture + 11 integration passed.
- `cargo test -p opencode-server --lib`: 87 passed.
- New fixtures/tests:
  - `network_error.sse` + `network_error_finish_reason_surfaces_a_descriptive_error`.
  - `body_close_without_finish_surfaces_a_descriptive_error` (replaces the old
    "documented gap" assertion).
  - `reasoning_text_stop_fixture_completes_with_terminal_record` still passes
    (clean stop unaffected).

## Related Items

- `EPIC-001` DeepSeek default-model reliability hardening (Option B).
- `QA-002` deterministic DeepSeek stream/loop fixture harness (owns the fixtures).
- `BUG-038` idle-timeout (mid-turn stall) — different failure (no bytes, connection
  held open); this card covers a clean close / interruption finish reason.
- `BUG-043` terminal-state guarantee for aborted/panicked runs.

## Disposition

Fixed (pending QA on `development`).

## Delivery - 2026-12-09

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/240
- Merge commit: `8c3c0dd` (into `development`).
- CI: fmt, clippy, check, test, native (ubuntu-22.04) all passed on PR #240.
- Local: `cargo test -p opencode-session` and `cargo test -p opencode-server --lib`
  passed before merge.

## QA gate (development)

Verify on a `development` build (`ort-build` then `ort`) against the default
`deepseek/deepseek-flash`:

- A normal reasoning/text turn still completes and records `finish_reason`.
- When a turn is interrupted server-side (connection drop / `network_error` /
  `insufficient_system_resource`), the transcript shows a visible
  `Provider error: Provider stream ... after N reasoning char(s), ...` message
  instead of an empty turn that silently stops.
- The partial reasoning/text streamed before the interruption is preserved.
- A user `Esc`-interrupt still reports `aborted` (not this error path).

Move to `done` (Fixed) once the live QA gate is confirmed, or per the 90-day
shipped-unverified policy in `invariants/qa/README.md`.

