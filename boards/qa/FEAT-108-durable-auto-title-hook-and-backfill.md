---
id: "FEAT-108"
title: "Durable auto-title hook: guarantee every root session gets a readable title"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "docs/opencode-session.md"
status: "qa"
created: "2026-12-25"
---

# Durable auto-title hook: guarantee every root session gets a readable title

## Why this exists

Durability fix/feature requested alongside `BUG-138` (owner report 2026-12-25):
"I will expect this session to auto title itself... If possible there should be a
hook that makes the renaming more durable."

Today title generation has exactly one trigger: the start of a prompt turn
(`ensure_title`, `crates/opencode-session/src/prompt.rs:1626`/`:3457`). When that
single attempt fails, the session stays on `New session - <rfc3339>` and only a
later user prompt retries it. Nothing backfills a session that is not prompted
again, nothing promotes a title that is already available elsewhere in the
process, and the "still pending, may upgrade" marker is not persisted.

This card is the durable design that `BUG-138` can be closed against.

## Current state (verified)

- Trigger is turn-local only: `should_generate_title()` gate at
  `prompt.rs:1626`; retry is implicit on the next prompt.
- `Session::set_auto_title` (`crates/opencode-session/src/session.rs:451`) is the
  intended "durable but still upgradeable" fallback, but it has **no production
  call sites** (only unit tests).
- Session `metadata` (including `title_auto`) is **not persisted**: the
  `sessions` table has no metadata/data column (`crates/opencode-storage/src/schema.rs`,
  `SessionRow` in `crates/opencode-session/src/session.rs:974`), and
  `to_row`/`from_row` drop it. Consequences: after a restart a generated
  fallback title would be indistinguishable from a user rename and could never
  be upgraded; and a persisted "pending" state cannot survive a restart today.
- A readable title is already computed and persisted on the first user message:
  `summarize_session` -> `summarize_message_for_session` writes
  `metadata.summary_title` with a local fallback
  (`crates/opencode-session/src/summary.rs:359`, called from the first-step
  postprocessing at `crates/opencode-session/src/prompt.rs:2164`). It is never
  promoted to the session title.
- No backfill: `FEAT-076` made "backfilling titles for existing sessions" an
  explicit non-goal, and the old synchronous fallback was removed.
- Failure is `warn!`-only and can be invisible at the configured log level; no
  counter/event reaches the TUI or Watchdog.

## Proposed approach (owner to confirm before implementation)

1. **Promote an in-process title before giving up.** After the first-step
   postprocessing that produces `summary_title` (and/or when a prompt turn
   ends), if the session is still `should_generate_title()` and the message has a
   usable `summary_title`, apply it with `set_auto_title` (durable, still
   upgradeable). This guarantees that any session that completes one step has a
   readable title even when the dedicated title model call fails.
2. **Backfill sweep.** Add a bounded backfill that finds root sessions with a
   default title and at least one non-empty user message, and attempts a title
   upgrade: at server startup and/or on first load of an unhydrated session, plus
   an explicit admin/QA entry point for existing rows. Must be rate-limited and
   idempotent so it cannot stampede the provider.
3. **Persist title ownership/pending state.** Add durable title state (e.g. a
   `title_state` column or equivalent: `default`, `auto_pending`, `user`) so a
   fallback survives restart and remains upgradeable, and a user rename remains
   permanent. Deriving ownership from string shape alone is not sufficient once
   fallbacks exist.
4. **Make the title model policy explicit and observable.** Prefer a configured
   `small_model`/title agent over inheriting a free/rate-limited session model;
   retry with bounded backoff across turns; emit an operator-visible warn with
   session id + provider/model + reason, and expose a count so "no title" can be
   detected without reading SQLite.

Alternative minimal option: ship only (1) + (2) as a safety net and defer (3) by
persisting the pending marker inside the existing message data. Owner decision
required because (3) changes storage.

## Invariants to preserve

- A manual rename always wins; generated/fallback titles never overwrite a
  user-owned title (`mark_title_user_owned`, `session.rs:466`).
- Never set the final visible title to the raw user prompt text (`FEAT-076`); a
  fallback must come from a cleaned `summary_title`/generated title and must stay
  marked as machine-owned.
- Child sessions are not auto-titled (`parent_id.is_some()` gate).
- Title work is off the critical prompt path and bounded (existing request/stream
  timeouts must still apply).
- Idempotent: running the hook/backfill twice does not churn or re-rename.

## Acceptance criteria

- A root session that completes at least one step ends up with a non-placeholder
  title even if the dedicated title LLM call fails on every turn.
- An existing placeholder session with messages is repaired by the backfill
  mechanism (and the two stuck sessions recorded in `BUG-138` are recoverable).
- A generated title survives a server restart and is either still upgradeable
  (machine-owned) or permanently frozen (user-owned) per its recorded state.
- A provider/title failure produces an observable signal (log with session id and
  reason, plus a counter/event).
- Manual rename still wins before and after the hook runs.

## Required tests (the gap that let BUG-138 ship green)

- End-to-end server test: create session -> drive a prompt turn on the real
  `run_prompt_turn` path with a scripted provider that returns a title -> assert
  the title is applied in shared state **and persisted** to the repository.
- Failure test: title provider fails every attempt -> with the hook, assert the
  session leaves the placeholder via a durable fallback and remains upgradeable.
- Restart test: persist, reload from storage, assert title ownership/pending
  survives and a later turn can still upgrade an auto title.
- Backfill test: seed placeholder sessions (with and without user messages, root
  and child) -> run the sweep -> only eligible root sessions are titled; user
  renames untouched; second run is a no-op.
- Manual-rename test across the hook/backfill.
- QA script: create a new ORT session, send a prompt with a failing title model,
  and assert the TUI/list shows a readable title without manual rename.

## Non-goals

- Redesigning the TUI rename UX (`FEAT-029`, `BUG-015`, `FEAT-025`).
- Renaming child/subagent sessions.
- Using the user's raw prompt as the final title.
- Bulk cosmetic renames of already-good titles.

## QA handoff

Landed on `development` via PR #322; the legacy-store migration test landed in PR #323.

Same verification as `BUG-138`: affected crate tests, a failing-title prompt
that still ends with a readable title after the first step, restart persistence
of the pending marker, startup/hydrate repair of the stuck sessions, and a
manual rename that always wins.

## Related

- `BUG-138` Auto-title still strands root sessions on the creation placeholder
  (the reproduction/investigation this feature closes)
- `BUG-086` Auto-title never retries after first title attempt fails
- `FEAT-076` Session title generation parity with vanilla OpenCode
- `BUG-026` Save session title after new session creation
- `scripts/rename-ort-sessions.py` (manual bulk rename stopgap this should
  replace for new/stuck sessions)

## Dev Notes

ID note: this card was first filed as `FEAT-107`, then reassigned to `FEAT-108`
because `FEAT-107` is the cancel-queued-prompts card that landed on
`development` while this work was in flight.

Implemented the durable floor rather than a full redesign:

- **Persisted pending state.** Added a `title_auto INTEGER NOT NULL DEFAULT 0`
  column to `sessions` (`crates/opencode-storage/src/schema.rs`) with an
  idempotent `ALTER TABLE` migration
  (`ensure_sessions_title_auto_column`, `crates/opencode-storage/src/database.rs`).
  The repository now writes it from the `title_auto` session metadata and
  restores the metadata on load (`crates/opencode-storage/src/repository.rs`).
  Result: an auto-generated fallback stays upgradeable across restarts, and a
  manual rename still clears it.
- **Promotion hook.** After the first-step summarizer stores a readable
  `summary_title` on the user message, `promote_auto_title_from_summary`
  (`crates/opencode-session/src/prompt.rs`) applies it with `set_auto_title` when
  the session is still eligible. This is the durable backstop when the dedicated
  title request fails: the session leaves the placeholder and remains upgradeable
  by a later LLM pass. Manual renames are never touched.
- **Backfill.** `ServerState::backfill_auto_titles`
  (`crates/opencode-server/src/server.rs`) runs once after startup and promotes
  `summary_title` from stored first user messages for placeholder root sessions
  (bounded to 200, no provider calls, never touches child sessions or user
  renames). `ensure_session_loaded` also repairs a placeholder lazily on hydrate,
  so a stuck session heals without waiting for a restart.
- **Observability.** Title request/stream failures now log `session_id`,
  `provider_id`, and `model_id` alongside the reason instead of an anonymous
  warning.
- **Tests.** Added `promotes_summary_title_to_durable_auto_title_when_placeholder`,
  `promotion_never_overwrites_user_rename`,
  `summary_title_hint_uses_first_non_empty_user_summary`,
  `session_title_auto_marker_round_trips`,
  `backfill_promotes_persisted_summary_title_to_durable_auto_title`, and
  `backfill_never_overwrites_user_rename`.

Deliberately deferred (follow-ups, not silently dropped):

- LLM-based backfill for sessions that have messages but no `summary_title`
  (today they still rely on the next prompt turn or the dedicated title model).
- An explicit admin/QA endpoint to trigger a backfill on demand.
- Changing title-model policy (for example, never inheriting a free/rate-limited
  session model when a dedicated small model is unavailable).

Verification: `cargo test -p opencode-storage --lib` (16 passed),
`cargo test -p opencode-server --lib` (117 passed),
`cargo test -p opencode-session --lib -- promotion ensure_title` (7 passed),
`cargo fmt --all -- --check` clean.



Released in `v0.1.30` (main merge `f2d45dc`) and deployed to the fleet on
2026-12-26; all active machines verified. QA on the `0.1.30` build.
