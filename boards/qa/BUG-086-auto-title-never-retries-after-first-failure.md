---
id: "BUG-086"
title: "Auto-title never retries after the first title attempt fails, stranding the placeholder"
priority: "P1"
type: "bug"
area: "BUG"
spec: "docs/opencode-session.md"
status: "qa"
created: "2026-12-05"
---

# Auto-title never retries after the first title attempt fails

## Intake

- Source: owner report (2026-12-05). Two live ORT sessions created after the
  v0.1.7 deploy were still titled `New session - <rfc3339>`.
- Severity: `P1` (the owner refuses manual rename; auto-rename is a daily-driver
  behavior).
- Product: `opencode-modded-rust` (session title lifecycle).

## Reproduction

1. Launch ORT with a launch-time model that the provider rejects (this host:
   `tui --model novita-ai/deepseek/deepseek-r1-0528`, which returns
   `403 ACCESS_DENY`).
2. Send the first prompt. The turn and the auto-title request both fail with
   403; the session keeps the `New session - <ts>` placeholder.
3. Switch to a working model and send a second prompt (`continue`).
4. Expected: a readable title is generated from the first user message.
   Actual: the title stays `New session - <ts>` forever.

Evidence: sessions `ses_a9c5…` (port 3188) and `ses_0575…` (port 3189) on
`matrillobase1`, both titled with the creation placeholder; `server.log` shows the
first prompt's `403 ACCESS_DENY` on `deepseek/deepseek-r1-0528`.

## Root cause

`session_title_source` required **exactly one** non-empty user message
(`crates/opencode-session/src/prompt.rs`, previous `:4104-4107`). The title is
only attempted while that held. Once the first attempt failed, the user's next
message made the count two, so the guard returned `None` on every later prompt
and the placeholder could never be upgraded. This contradicts FEAT-076's
"failed title stays retryable" guarantee.

Two secondary gaps made the failure worse:

- Title generation runs at the start of the prompt loop and inherited the
  session's (denied) model, so the same 403 hit it.
- Title stream consumption had no timeout, so a stalled provider could park the
  whole turn.

## Fix

- `session_title_source` now gates only on session shape
  (`parent_id.is_none()` and `should_generate_title()`) and always derives the
  source from the **first** non-empty user message, regardless of how many user
  messages exist. A manual rename clears `should_generate_title`, so retries
  never clobber a user title.
- Title request establishment and stream consumption are bounded
  (`SESSION_TITLE_REQUEST_TIMEOUT` 30s, `SESSION_TITLE_STREAM_TIMEOUT` 60s); on
  timeout the placeholder is kept and retried on a later prompt instead of
  wedging the turn.

## Verification

- `cargo test -p opencode-session --lib` -> 192 passed, including the rewritten
  `ensure_title_retries_multiple_user_message_session_from_first_message_only`
  (title source is the first message and a successful retry finalizes the title).
- `cargo test -p opencode-server --lib` -> 82 passed.
- Offline only; live verification is: next prompt on a session whose first title
  attempt failed must upgrade the placeholder.

## Non-goals

- Manual rename UX (BUG-015) is unchanged.
- Whether the launch-time model should be rejected before the first prompt is
  BUG-081 (default-model control); this card only guarantees the title
  self-heals once a working model is in use.

## Related

- `FEAT-076` Session title generation parity with vanilla OpenCode (the
  retryable-placeholder promise this card restores)
- `BUG-081` default-model control (the 403 launch-model trigger)
- `BUG-015` immediate rename surface refresh
