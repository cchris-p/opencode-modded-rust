---
id: "BUG-138"
title: "Auto-title still strands root sessions on the creation placeholder across machines"
priority: "P1"
type: "bug"
area: "BUG"
spec: "docs/opencode-session.md"
status: "qa"
created: "2026-12-25"
---

# Auto-title still strands root sessions on the creation placeholder across machines

## Intake

- Source: owner report (2026-12-25), fleet-wide. ORT sessions on registered
  machines are "not auto-titling themselves"; this was working "until recent
  releases" and the owner cannot pin the release.
- Severity: `P1` (daily-driver session identity; the owner refuses manual
  rename and relies on generated titles in the TUI, session list, and Watchdog).
- Product: `opencode-modded-rust` (session title lifecycle).
- This is a **recurrence** of the auto-title defect class already addressed by
  `BUG-086` (retry after first failure) and `FEAT-076` (vanilla title parity).

## What is confirmed

Auto-title is not fully broken: most sessions do get a generated title. The
failure is intermittent and leaves some root sessions permanently on the
`New session - <rfc3339>` placeholder, even after many prompts.

Evidence from this machine's ORT store
(`~/Library/Application Support/opencode-ort/opencode.db`, read-only queries):

- 15 of 145 stored sessions still carry a `New session - <ts>` title.
- Among the 17 sessions created since 2026-12-17, 3 are placeholders:
  - `ses_21fe1eadc43e4abbb313915adddf7154` — `/Users/cchrisleepyles/apps/watchdog-dev`,
    model `opencode-go/iceman-contributor-free`, 8 user messages / 183 total
    messages, created 2026-12-25T21:01Z, still receiving prompts at
    2026-12-26T01:48Z, never titled.
  - `ses_85501b0263ed4046bdc3190c1a56f7c6` — same directory/model, 8 user
    messages / 213 total messages, created 2026-12-25T03:44Z, never titled.
  - `ses_0bff5e9cc7df45e3a6badea631d3e838` — created 2026-12-17, zero messages.
- Control: `ses_a3a03282482143b0ac9d3b36fe453498` (created 2026-12-26T01:47Z,
  same `opencode-go/iceman-contributor-free` model) did get a generated title.
  So the same model can title; the failure is conditional/intermittent, not a
  blanket model outage.
- The two stuck sessions each already have `metadata.summary_title` set on their
  first user message (produced by `summarize_session` ->
  `summarize_message_for_session`, `crates/opencode-session/src/summary.rs:359`)
  while the session-level title is still the placeholder. That proves a working
  title string was available in-process but was never promoted to the session
  title.

## Why the placeholder can persist (code path)

Title generation is attempted only from inside a prompt turn:

- `SessionPrompt::prompt_with_update_hook` calls `ensure_title` only when
  `session.should_generate_title()` (`crates/opencode-session/src/prompt.rs:1626`,
  implementation at `:3457`).
- `should_generate_title` is true only for a default placeholder or a still
  pending auto title (`crates/opencode-session/src/session.rs:445`).
- `session_title_source` always uses the first non-empty user message
  (`crates/opencode-session/src/prompt.rs:4549`), so the source is available on
  every later prompt.
- On any failure (`None`) the placeholder is kept and the only retry trigger is
  the user sending another prompt. There is no hook that retries or backfills
  outside a prompt turn, and `FEAT-076` explicitly dropped the old synchronous
  fallback and made backfilling existing sessions a non-goal.
- The durable fallback API `Session::set_auto_title`
  (`crates/opencode-session/src/session.rs:451`, stores `title_auto=true` so a
  later LLM pass may still upgrade it) has **zero production call sites** - only
  tests reference it.

So sessions that are not prompted again, or whose every in-turn title attempt
keeps failing, stay on the placeholder indefinitely. This matches the owner's
"some state doesn't trigger the auto name" observation.

## Root-cause candidates to investigate

Not yet isolated. Ordered by current evidence:

1. **Title-model resolution on `opencode-go`.** `resolve_title_model`
   (`crates/opencode-server/src/routes.rs:286`) returns `None` when
   `get_small_model` finds no candidate; `get_small_model` forces
   `["gpt-5-nano"]` for any `opencode*` provider
   (`crates/opencode-provider/src/provider.rs:445`). If `opencode-go` has no
   `gpt-5-nano`, title generation silently inherits the session model (here a
   free/rate-limited `iceman-contributor-free` model), and the auxiliary title
   request at turn start can lose a quota/rate-limit race that the main turn
   itself wins. Verify what `get_small_model("opencode-go", None)` returns at
   runtime and whether the resulting title request errors.
2. **Failure is swallowed at `warn!` with no operator-visible signal.** Request
   timeout, stream timeout, provider error, and empty output all `return None`
   (`crates/opencode-session/src/prompt.rs:4692` and nearby). If ORT's log level
   filters warnings, a permanently failing title path is invisible. There is no
   counter/event surfaced to the TUI or Watchdog.
3. **Prompt-entrypoint coverage.** `/prompt` (`run_prompt_turn`, routes.rs:5506)
   wires the title model at `:5920` and goes through `ensure_title`; `/stream`
   uses `spawn_title_upgrade`; `/prompt/async` and child-task paths also need
   verification. Confirm the Watchdog-relayed prompt path really lands on
   `run_prompt_turn` for these sessions and is not an untested entrypoint.
4. **Generated title lost after generation.** Multi-server/multi-writer
   persistence and `merge_session_snapshot` (routes.rs:4436) could revert a
   generated title to the placeholder on a stale freshness comparison. Check
   whether a title was ever written then overwritten for the two stuck sessions
   (needs a log or an instrumented run).

## Test-coverage finding (requested)

Lack of coverage is a real reason this can regress unnoticed, but it is a
contributing factor, not the proven root cause:

- The title tests that exist are unit-level with a scripted provider:
  `ensure_title_titles_tool_first_session_from_first_user_message`,
  `..._never_overwrites_user_rename`, `..._upgrades_pending_fallback...`,
  `..._keeps_default_title_when_generation_fails`, `..._rejects_verbatim_echo`,
  `..._retries_multiple_user_message_session_from_first_message_only`
  (`crates/opencode-session/src/prompt.rs:5401+`). All pass:
  `cargo test -p opencode-session --lib ensure_title` -> 6 passed.
- Server coverage is missing the load-bearing path. `routes.rs:11303`
  (`accepted_prompt_keeps_default_title_until_generation`) deliberately pins the
  queue active so no turn runs and only asserts the title stays default. There is
  **no test that drives a prompt turn end to end and asserts a generated title is
  applied and persisted**. Test providers special-case the title prompt to return
  an empty stream (e.g. `routes.rs:2750`), so such a test must be written
  deliberately.
- No test covers title-model resolution returning `None`, a rate-limited/free
  session model, a `/prompt/async` or Watchdog-relayed prompt, restart
  persistence of a generated title, or backfill of an already-stuck session.
- No QA script covers auto-title (no `scripts/qa/*title*`); the fallback tool
  `scripts/rename-ort-sessions.py` bulk-renames existing sessions instead.

## Acceptance / disposition for this card

This card is the investigation + fix entry for the recurrence. It is complete
when:

- The exact state that skips/fails title generation is reproduced on the real
  prompt path (with a live provider, not only a scripted one), and recorded here.
- Automated coverage exists for that state (prompt entrypoint -> generated title
  applied and persisted; failure leaves a retryable/durable state).
- The fix either removes the stranding state or is superseded by `FEAT-108`
  (durable hook/backfill) with the reproduction still recorded.
- The two stuck sessions above are recoverable through the shipped mechanism.

Do not close this as "by design" without an explicit owner decision, because the
owner's stated expectation is that a session titles itself without manual rename.

## Next Agent Instructions

**Current state:** Durability floor landed on `development` (`bdc526a`, PRs
#322/#323); both cards are in `qa`. The original in-turn title failure was NOT
root-caused.
**Start here:** this card's "Root-cause candidates" section, then
`crates/opencode-session/src/prompt.rs` (`ensure_title`,
`generate_session_title_llm`) and `crates/opencode-server/src/routes.rs`
(`resolve_title_model`).
**Verify:** `cargo test -p opencode-storage --lib`; `cargo test -p
opencode-server --lib`; `cargo test -p opencode-session --lib -- promotion
summary_title ensure_title`. Live check: start ORT, create a session, send a
prompt on a model whose title call fails, and confirm the title becomes readable
after the first step and upgrades on a later prompt.
**Known issues:** two unrelated `instruction::test_find_up_*` failures in this
macOS env; no provider/model was captured for the original two stuck sessions
before they were healed.
**Gates:** owner QA on merged `development`; a decision on whether the durable
fallback satisfies the owner or the title-model policy must also change.
**Do not:** merge to `main` or promote either card to `done` without QA
evidence/owner direction.
**References:** `FEAT-108`, `FEAT-076`, `BUG-086`,
`crates/opencode-session/src/summary.rs`.

## QA handoff

Landed on `development` via PR #322; the legacy-store migration test landed in PR #323.

Verify on merged `development`:

- `cargo test -p opencode-storage --lib`, `cargo test -p opencode-server --lib`,
  and the session title tests all pass.
- Create a new session and send a prompt where the dedicated title call fails.
  After the first completed step the title must be readable (not
  `New session - <ts>`) and must still upgrade on a later prompt.
- Restart the server and confirm the promoted title survives and remains
  upgradeable (not frozen as if user-owned).
- The two stuck sessions from the evidence section should leave the placeholder
  on the next server start or when loaded.
- Rename a session manually and confirm neither the promotion nor the backfill
  overwrites it.

## Related

- `BUG-086` Auto-title never retries after first title attempt fails (prior fix
  of the "exactly one user message" stranding bug; this card is its recurrence)
- `FEAT-076` Session title generation parity with vanilla OpenCode (removed the
  synchronous fallback; made backfill a non-goal)
- `BUG-026` Save session title after new session creation (original durability
  intent)
- `FEAT-108` Durable auto-title hook and backfill (linked durability fix)
- `FEAT-029` Learn how manual session rename works end to end

## Dev Notes

- Correlated the recurrence window with `FEAT-078` (v0.1.28 "set product default
  to Iceman Contributor Free", commit `90fbb2e`). The two stuck sessions found
  here both ran `opencode-go/iceman-contributor-free`, and the failures started
  after that default change. This is consistent with a title attempt that
  inherits a free/rate-limited session model when no small model resolves, but it
  is not yet proven; the provider/model + reason is now logged on every title
  failure so the next occurrence is diagnosable.
- Shipped the durability half in `FEAT-108`: a readable title already persisted
  on the first user message (`summary_title`) is promoted to a durable,
  still-upgradeable session title after the first step (and lazily on hydrate /
  startup backfill), and the pending marker now persists via a `title_auto`
  session column. This removes the permanent-placeholder state for sessions that
  complete at least one step.
- Remaining for this card: reproduce the failing in-turn title request itself on
  a live provider (is it resolution, rate limit, request shape, or persistence
  overwrite?) and decide whether the durable fallback fully satisfies the owner
  or the dedicated title model also needs a policy change.
- Verification run: `cargo test -p opencode-storage --lib` (16 passed),
  `cargo test -p opencode-server --lib` (117 passed), and the session title
  tests (`cargo test -p opencode-session --lib -- promotion ensure_title`, 7
  passed). Two unrelated `instruction` tests fail in this environment
  (`test_find_up_*`, macOS temp-path prefix); `instruction.rs` is untouched.



Released in `v0.1.30` (main merge `f2d45dc`) and deployed to the fleet on
2026-12-26; deploy poller state `v0.1.30 f2d45dc…`, all active machines verified. QA on the `0.1.30` build.
