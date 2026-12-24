---
id: "BUG-057"
title: "Interrupt still does not stop a running session; deepseek keeps thinking after Esc"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-09-30"
updated: "2026-12-24"
---

# Interrupt still does not stop a running session; deepseek keeps thinking after Esc

## Summary

Recurrence of the long-running interrupt defect. On the default `deepseek/deepseek-flash` model,
pressing `Esc` (the documented interrupt gesture) does not stop the turn: the model keeps producing
reasoning / the session keeps running, and the user cannot regain control. This is the same class of
user-facing control failure tracked and previously "fixed" by `BUG-019`, `BUG-029`, and `BUG-043`,
which together claimed the server abort path, the TUI confirmation state machine, and the guaranteed
terminal-state/interrupt contract.

The code path that is *supposed* to satisfy `invariants/coding-session-behavior.md` ("Abort must
interrupt the in-flight run even when it is parked on an await that does not observe the prompt
token; the run is cancelled and finalized rather than left wedged") is present in `development`
(`6898e0b`). Since the symptom still reproduces, this card exists to force a live, evidence-backed
answer to *which stage of the interrupt path actually fails*, rather than a fourth code-only guess.

## Reported behavior (user, 2026-09-30)

- "interrupt still doesn't interrupt the session. deepseek keeps thinking."
- The turn does not stop after the interrupt gesture; the model continues `thinking` / streaming.
- Reported as a **major bug** and a persistent source of frustration on the primary daily-driver
  surface.

## Why this matters

Stopping a runaway or wrong generation is the one safety valve for an agent loop that spends tokens
and mutates the workspace. `BUG-019` already argued this. If the interrupt still does nothing on the
product's default model, the product cannot be trusted for daily driving, and three prior fixes
have not closed it.

## Associated board items (pulled in)

Interrupt lineage (the fixes this card may be a regression of, or a gap between):

- `BUG-019` Escape does not interrupt the running session (done) - server abort was a stub; added
  the active-prompt registry, real cancellation, idle broadcast, and provider-valid aborted turns
  (PRs #48, #54). This is the direct ancestor of the current symptom.
- `BUG-029` Esc cannot interrupt a thinking turn; the interrupt hint toggles between states (done) -
  TUI `InterruptConfirmation` state machine (Idle/Armed/Pending) plus a session-side
  `tokio::select!` on the cancel token while the stream is quiet (PR #66). Explicitly left
  unconfirmed against live reproduction.
- `BUG-043` A session run can end without a terminal state, leaving it stuck busy and uninterruptible
  (done) - `run_cancel` token selected in `drain_session_queue`, run future dropped on abort,
  `finalize_run_without_terminal`, plus the monotonic `merge_session_snapshot` fix and durable
  terminal metadata (PRs #118, #127). This is the strongest current abort guarantee.
- `BUG-051` Interrupt-then-continue continuation prompt flashes / never settles (done) - confirmed
  the abort + continuation runs were progressing and fixed the stale-snapshot display clobber
  (PR #127); established that observed `deepseek` runs were slow, not wedged.

Thinking / stream liveliness (candidate amplifiers of "keeps thinking"):

- `BUG-027` Session keeps freezing during thinking mode (done) - full-session synchronous refetch
  storm during reasoning; bounded to ~5 refetches/s. A still-starved event loop can delay or swallow
  the interrupt keypress.
- `BUG-038` DeepSeek reasoning turn stalls mid-turn and never completes (done) - added the 90s
  provider stream idle timeout.
- `BUG-046` A provider stream without idle gaps is unbounded (done) - added the per-step stream
  budget (`OPENCODE_STREAM_BUDGET_MS`, default 15 min). A long reasoning stream is bounded only by
  this budget, not by abort if the cancel token is not observed.
- `BUG-040` Grep tool blocks the async runtime and wedges the server and TUI (done) - async
  starvation can freeze the whole server, including the abort handler.
- `BUG-045` Server runtime errors hidden by /dev/null stdio (done) - captured the server log now used
  to classify live failures.

Continuation / state counterparts:

- `BUG-044` Continuing a session resumes from an earlier user prompt (done).
- `BUG-047` Assistant turn progress not persisted until the run completes (done).
- `FEAT-035` Resume an interrupted session from where it left off (done) - depends on a clean
  interrupted state.
- `BUG-052` Local servers share DB lock contention (done) - multiple servers over one DB can make
  the abort target ambiguous if the TUI is not talking to the server running the turn.

## Current code path (development `6898e0b`) - appears correct on paper

- TUI interrupt: `crates/opencode-tui/src/app/app.rs:571-628`. Gated on non-`Idle` **local**
  session status; second press within the confirmation window calls `client.abort_session`.
- Abort route: `crates/opencode-server/src/routes.rs:4681` -> `abort_active_session_prompt`
  (`:4583`). Cancels the active `SessionPrompt` token (`:4596`), cancels the run-scoped
  `run_cancel` (`:4605-4610`), rejects pending questions (`:4615`).
- Drain/run guarantee: `drain_session_queue` (`:2790`) selects the run future against
  `run_cancel.cancelled()` (`:2833`, `:2841`), drops the run future, and calls
  `finalize_run_without_terminal` (`:2861`).
- Session stream loop: `crates/opencode-session/src/prompt.rs:1334` selects
  `token.cancelled()` against each stream event; the whole-step budget wrapper is at `:1296`.

Because every one of these is present, a fourth code-only fix is not justified. The failure must be
localized with live evidence.

## Candidate failure points (must be narrowed by live capture)

- **C1 - The abort request is never sent.** TUI `Esc` is swallowed or gated: local status already
  `Idle` (server/local desync), confirmation state expired, shell-mode branch, or event-loop
  starvation delaying the second keypress past the confirmation window. The user then sees the
  model "keep thinking" while the client did nothing.
- **C2 - Abort is sent but the server returns `aborted:false`.** `ACTIVE_PROMPTS` does not hold the
  session (different server instance for this port/workspace, run handled by a path other than
  `run_prompt_turn`, or a registration race). The TUI would show "Nothing to interrupt".
- **C3 - Abort fires but the provider stream is not actually dropped.** The run is parked before
  the select (e.g. `provider.chat_stream(request).await`, `ensure_title`) and neither token is
  observed; or the reasoning stream is being drained by a detached task. The model keeps generating
  server-side and the transcript keeps growing.
- **C4 - The run stops but the session never reports idle.** The TUI keeps showing a running /
  thinking state, so the user concludes interrupt failed even though generation stopped. Candidate:
  `update_task` / snapshot merge re-asserting a running snapshot, or the status broadcast being
  missed.

These are not mutually exclusive; the live capture must name which one (or combination) applies.

## Investigation - 2026-09-30 (headless abort probes)

Tested the real binary (`target/debug/opencode`, built 2026-09-30 20:24, from `development` at
`6898e0b`) against `deepseek/deepseek-flash`, using an isolated HOME/DB (never the operator's DB) and
driving the HTTP API directly. Three probes:

1. **Abort during provider connect / pre-token phase.** `prompt_async`, then abort ~4s in while the
   session was `busy` and no content had been emitted. `POST /session/{id}/prompt/abort` returned
   `{"aborted": true}`; `GET /session/status` returned `busy=false`/`idle=true` within ~1s; no
   further content growth.
2. **Abort during the quiet thinking phase.** `deepseek-flash` emitted nothing for 45s (status stayed
   `busy` — the "keeps thinking" experience). Aborting at 45s again returned `{"aborted": true}` and
   the status went idle; content never grew after abort.
3. **Abort during active streaming.** With a reliable streaming prompt, waited until 203 chars of
   assistant text were streaming, then aborted. Peak content before abort `203`, after abort `203`
   (`grew_after_abort=false`), idle within ~1s.

**Result: the server-side abort path works in every phase tested (connect, quiet thinking, active
streaming): the request cancels the run, stops content growth, and returns the session to idle.** This
directly clears candidate **C2** (server returns `aborted:false`) and **C3** (stream not dropped) for
these phases, and rules out a simple server-side regression of `BUG-019`/`BUG-043`.

Consequences for the remaining candidates:

- **C1 (abort never sent) is now the leading candidate.** If the TUI does not issue the request, the
  server never gets a chance to stop the turn, matching "keeps thinking". The static read of the TUI
  path did not reveal an obvious gate bug, so this needs a live capture from the TUI process
  (whether `POST /session/{id}/abort` is received and what it returns).
- **C4 (stops but never shows idle)** remains possible but is not supported by the server probes,
  which show idle broadcasts promptly.
- **Stale binary** must be excluded: several long-lived `opencode serve` processes were observed on
  ports 3187-3192 started between 2026-09-29 17:03 and 2026-09-30 21:24. A TUI attached to a server
  started before the current build would not have the latest interrupt fixes. Record which server the
  failing session used.

### How to complete the localization (needs the live TUI)

The remaining step is a focused capture on the TUI side, not more server probing:

1. Confirm the failing run's server was started from the current `target/debug/opencode` (rebuilt via
   `ort-build`), e.g. `opencode debug paths` / process start time.
2. During a `deepseek` thinking turn, press `Esc` twice and capture whether the TUI actually issues
   `POST /session/{id}/abort` and what the response is (`aborted:true|false`, or a toast like
   "Cannot interrupt" / "Nothing to interrupt").
3. Read `…/traces/server.log` (and the isolated trace if enabled) around the abort.

## Evidence needed (evidence-first)

1. Reproduce on the actual binary the user was running (`ort-build`, then `ort`), on
   `deepseek/deepseek-flash`, during a thinking turn.
2. Confirm whether the TUI issued `POST /session/{id}/abort` and what it returned
   (`aborted:true|false`), plus the timing of the two `Esc` presses relative to the confirmation
   window.
3. Read `…/traces/server.log` (BUG-045) around the abort: cancellation logged
   (`Stream cancelled` / `Prompt loop cancelled`), `finalize_run_without_terminal`, panics, or
   nothing at all.
4. Poll `GET /session/{id}/status` before/after abort and inspect the persisted assistant message
   for a terminal record.
5. Identify the exact process/port/workspace (`lsof`, `pgrep`) so the abort target is unambiguous
   (guards C2 and the shared-DB ambiguity from `BUG-052`).

## Scope

- Localize the failing stage of the interrupt path with live evidence (TUI -> route -> cancel ->
  terminal state -> status broadcast).
- Fix the confirmed stage so `Esc` reliably stops a running `deepseek` thinking turn.
- Add a regression test at the confirmed failure point (not only at an existing guard).
- Ensure the interrupt gesture leaves a provider-valid, resumable session (`BUG-019` contract).
- Update this card with the confirmed root cause and evidence.

## Non-goals

- Changing the `Esc` double-press semantics or keybinding unless evidence shows it is the defect.
- Re-fixing `BUG-027`/`BUG-038`/`BUG-046` stream-response behavior unless evidence shows it blocks
  cancellation.
- Provider transport rewrites beyond the confirmed cause.
- Broad TUI event-loop redesign.

## Done when

- There is an evidence-backed explanation of which stage fails and why, naming the artifacts
  (server log lines, request/response, status transitions) that show it.
- Pressing `Esc` twice during a `deepseek` thinking turn stops generation and returns the session
  to `idle` with a durable terminal record.
- A regression test covers the confirmed failure mode and fails before the fix.
- `cargo check` and `cargo test` pass for the touched crates.

## Recommended verification

- `ort-build`, then `ort`; start a long reasoning turn on `deepseek/deepseek-flash`; press `Esc`
  twice; confirm streaming stops and status returns to idle within a bounded time.
- Confirm a subsequent prompt in the same session works.
- `cargo test -p opencode-tui interrupt`; `cargo test -p opencode-server`;
  `cargo test -p opencode-session`.
- Live HTTP probe: `POST /session/{id}/abort` during a streaming turn and assert
  `GET /session/{id}/status` -> `busy=false`.

## Notes

- Created 2026-09-30 from the user's report; treated as the recurrence of the interrupt defect
  after `BUG-019`/`BUG-029`/`BUG-043` were all closed.
- The three prior cards shipped code-only fixes; `BUG-029` was explicitly merged **without** live
  reproduction and its root cause was never confirmed. This card deliberately starts from live
  evidence before changing code.
- Relevant files: `crates/opencode-tui/src/app/app.rs`,
  `crates/opencode-tui/src/components/prompt.rs`, `crates/opencode-server/src/routes.rs`,
  `crates/opencode-session/src/prompt.rs`, `crates/opencode-provider/src/stream.rs`.
- Runtime bounds and server-log locations are documented in `README.md` and `docs/`.

## Dev Notes - 2026-09-30 (TUI gate hardening)

Probes (above) cleared the server side, so the TUI client path was hardened as the leading candidate
C1.

- `crates/opencode-tui/src/app/app.rs` (`session_interrupt` handler): removed the gate that skipped
  the abort whenever the TUI's cached local `SessionStatus` was `Idle`. The handler now always
  registers the confirmation and issues `POST /session/{id}/abort`; the server is authoritative and
  answers `aborted:false` when nothing ran, which the TUI surfaces as "Nothing to interrupt".
- Added `interrupt_ignores_cached_status` as a named policy seam so a local-status gate cannot be
  silently re-introduced, and `interpret_abort_response` to classify the server response (missing
  field latches, explicit `false` reports nothing to interrupt).
- Added a `trace::line` diagnostic on every issued abort (session id + cached status) so future live
  captures show whether the TUI sent the request.
- Behavior kept: the confirmation stays latched after a fired abort until the session status changes,
  and the "no server connection" / request-error toasts are unchanged.

This is a robustness fix, not a proven root-cause fix: it removes a real way the interrupt can be
silently dropped (cached status desync) but the live TUI reproduction of C1 was not captured. The
remaining live check (does the request reach the server during a stuck/thinking turn?) still applies.

## Verification - 2026-09-30

- `cargo check -p opencode-tui` clean.
- `cargo test -p opencode-tui interrupt` -> new
  `interrupt_is_not_gated_by_cached_local_status`, `abort_response_missing_field_latches_confirmation`,
  `abort_response_explicit_false_reports_nothing_to_interrupt` pass (6 passed).
- `cargo test -p opencode-tui` -> 179 passed, 0 failed.
- Not run: live `ort` reproduction (needs the user's TUI; see the live-localization steps above).

## Related Items

- `BUG-019`, `BUG-029`, `BUG-043`, `BUG-051` - the interrupt/terminal-state fixes this card may be
  a regression of; see the "Associated board items" section above.
- `BUG-027`, `BUG-038`, `BUG-040`, `BUG-046` - thinking/stream/runtime-starvation amplifiers.
- `BUG-044`, `BUG-047`, `FEAT-035` - continuation and interrupted-state counterparts.
- `BUG-052` - shared-DB / multi-server ambiguity that can make the abort target wrong.

## Closeout - 2026-10-07

- Landed the TUI gate hardening (removed the cached-status gate in the `session_interrupt` handler,
  added `interrupt_ignores_cached_status` / `interpret_abort_response` and the abort trace line)
  directly on `development` (no PR), per user direction.
- Card marked `done` at user request. Residual: still a robustness fix for candidate C1, not a
  proven root cause; the one open live check is pressing `Esc` twice during a `deepseek` thinking
  turn and confirming `POST /session/{id}/abort` is issued and returns `aborted:true`.

## Recurrence - 2026-10-14 (reopened to `hold`)

- User reports interrupt is **still unreliable in `ort`**: the agent keeps thinking / keeps running
  after the interrupt gesture. This is the same defect the `2026-10-07` closeout marked `done`
  without ever completing the live TUI check.
- Per user expectation, re-raising the issue updates this card rather than spawning a duplicate;
  the card is reopened and placed in `hold` instead of left `done`.
- Required outcome is now absolute: **interrupt must always be reliable** - there is no case where
  the agent should be allowed to continue thinking or running after the user intends to interrupt.
- Not yet re-localized. Next step is the evidence-first live capture from the `2026-10-07` residual
  (confirm the TUI issues `POST /session/{id}/abort` during a `deepseek` thinking turn and that it
  returns `aborted:true`), then fix the confirmed stage.
## Recurrence - 2026-12-04 (reopened `hold` -> `doing`)

- User reports the defect again: pressing `Esc` to interrupt does **not** stop generation, the model
  keeps thinking, and the only workaround is to end the session and start a new one. Reported as
  roughly the 20th time this has been addressed (hyperbolically "the 2000th"), i.e. the prior
  code-only fixes have never actually closed it.
- New hard requirement from the user: the fix must work for **all models**, not only the default
  `deepseek` model. The abort path must be provider-agnostic and must stop any in-flight model
  stream, reasoning or otherwise.
- This confirms the earlier cards treated a symptom. Root cause still not localized against a live
  TUI capture; the `2026-10-14` residual (does the TUI issue `POST /session/{id}/abort` during a
  thinking turn, and what does it return?) remains the next evidence step before any code change.
- Status: reopened and in `doing`.

## Localization - 2026-12-04 (ORT self-QA suite, `QA-003`)

Built the missing ORT self-QA suite (`QA-003`) and used it to localize the
interrupt path headlessly against a deterministic mock provider (model-agnostic).

- **Server-side abort works.** `scripts/qa/ort-qa-interrupt.sh` aborts during a
  continuous reasoning stream and during a quiet thinking phase (no output). In
  both, the session returns to idle, a durable aborted terminal record is
  persisted, and the mock provider **observes its HTTP connection close** -
  proving generation actually stopped, not just that the session view flipped.
- **The TUI client path works when two `Esc` presses land.** 
  `scripts/qa/ort-qa-tui-interrupt.sh` attaches the real TUI in a tmux pty,
  sends `Esc Esc`, and the mock connection closes.
- **A single `Esc` does nothing (by design).** Negative control
  `QA_ESC_PRESSES=1` fails: the first `Esc` only arms a 5-second confirmation;
  generation keeps running until a second `Esc`. This exactly matches the
  operator phrasing "when I esc to interrupt ... thinking still goes on."

Leading hypothesis after this localization: the recurring complaint is the
double-`Esc` confirmation UX - a single `Esc` never interrupts, and if the second
press is missed, late, or swallowed under load, the turn keeps running and the
operator experiences it as "interrupt is broken." The next step is to decide
whether to make a single `Esc` interrupt (and what to do about accidental
interrupts), then re-run `QA-003` as the regression gate.

The residual from the 2026-10-14 reopen (does the TUI issue
`POST /session/{id}/abort`?) is now answered: yes, on the confirmed second press.

## Fix - 2026-12-04 (Option 2: keep double-Esc, make it obvious and robust)

Operator decision: keep the two-press confirmation (to avoid accidental
interrupts) and fix the ways it fails in practice rather than making a single
`Esc` interrupt.

Changes (`crates/opencode-tui`):

- `components/prompt.rs`: interrupt confirmation window raised 5s -> 10s
  (`INTERRUPT_CONFIRM_WINDOW_SECS`), documented against the real reaction gap
  (press, watch the model keep thinking, press again) plus UI latency. The
  running-status hint now reads `thinking  press esc again to interrupt`.
- `app/app.rs`: the first `Esc` that arms the confirmation now shows a warning
  toast, `Press <key> again to interrupt`, for the full confirmation window, so
  the required second press is unmistakable instead of only a small status-line
  hint.
- Added `interrupt_deliberate_second_press_at_eight_seconds_still_confirms`.

Verification:

- `cargo test -p opencode-tui`: 262 passed (incl. all 8 interrupt tests).
- `cargo build -p opencode-cli` clean; rebuilt binary used for QA.
- `scripts/qa/ort-qa.sh all`: PASSED (server abort + TUI abort).
- Realistic-timing repro: `QA_ESC_DELAY_MS=8000 scripts/qa/ort-qa-tui-interrupt.sh`
  now PASSES. Under the old 5s window an 8s gap re-armed instead of confirming;
  the pane after the first press shows `thinking  press esc again to interrupt`.
- Heavy-load repro (visible text streaming at ~50 deltas/s):
  `QA_TUI_SCENARIO=text_stream MOCK_DELTA_MS=20 QA_ESC_DELAY_MS=8000
  scripts/qa/ort-qa-tui-interrupt.sh` PASSES - the second press is not swallowed
  under an active update stream.
- Negative control `QA_ESC_PRESSES=1` still FAILS (a single `Esc` only arms), as
  intended.

Residual: interrupting still requires two presses by design. If the operator
still experiences "one `Esc` should stop it," the separate Option 1 (single
`Esc` interrupts) remains available; this fix targets missed/late second presses.
## Verification - 2026-12-04 (ORT self-QA: development build vs installed v0.1.6)

Ran the `QA-003` suite on an isolated HOME/DB against the deterministic mock
provider, first on a fresh `development` build and then on the installed release
binary that a bare `ort` resolves on this host.

- Development build: `target/debug/opencode-modded-rust` built from `development`
  (`188c181`), including `8f1cfec`.
- Installed binary: `~/.local/share/ort/bin/current/opencode-modded-rust` ->
  `88e050209e5ba587c15e761d8b7183f066acd2d7` (`v0.1.6`, the `main` release).

### Development build (has 8f1cfec)

- `scripts/qa/ort-qa.sh interrupt` -> PASS both scenarios
  (`reasoning_stream`, `reasoning_quiet`): abort -> idle, durable terminal
  record, mock provider observed its HTTP connection close (generation actually
  stopped), no post-abort growth.
- `scripts/qa/ort-qa.sh tui-interrupt` (2x `Esc`, 300 ms) -> PASS.
- `QA_ESC_DELAY_MS=8000 scripts/qa/ort-qa.sh tui-interrupt` -> **PASS**: the
  widened 10 s confirmation window confirms an 8 s deliberate second press.
- Negative control `QA_ESC_PRESSES=1` -> FAIL as designed (one `Esc` only arms).

### Installed v0.1.6 (what a bare `ort` runs here)

- `scripts/qa/ort-qa.sh interrupt` -> PASS both scenarios.
- `scripts/qa/ort-qa.sh tui-interrupt` (2x `Esc`, 300 ms) -> PASS.
- `QA_ESC_DELAY_MS=8000 scripts/qa/ort-qa.sh tui-interrupt` -> **FAIL**
  (`session did not return to idle after Esc Esc`). The installed release still
  has the old 5 s confirmation window, so a second press slower than 5 s re-arms
  instead of confirming.
- `8f1cfec` is on `development` but **not on `main`**; `origin/main` is `88e0502`
  and does not contain it.

### Conclusion

`Esc` does stop generation on the current `development` build: two presses within
10 s, with the `press <key> again to interrupt` warning toast and the
`thinking  press esc again to interrupt` hint. The live `ort` on this machine
uses the installed `v0.1.6` binary, whose 5 s window is why the operator still
experiences "Esc does not stop it" when the second press is late. The widened
window/toast reaches the live daily driver only through the next
`development -> main` release (or by running a `development` build / setting
`OPENCODE_RUST_USE_CHECKOUT=1`).

This card stays in `qa`; the code fix is delivered on `development` and the
release is the remaining gate.

## Release - 2026-12-04 (v0.1.7 shipped; installed binary verified)

- `8f1cfec` shipped in `v0.1.7` (release PR #223, merge `6dc24cb`) and deployed
  to all active machines.
- Post-deploy QA on the installed `v0.1.7` binary:
  - `scripts/qa/ort-qa.sh all` -> ALL CHECKS PASSED.
  - `QA_ESC_DELAY_MS=8000 scripts/qa/ort-qa.sh tui-interrupt` -> PASS (an 8s
    second press now confirms). This FAILED on the previous installed `v0.1.6`.
- The installed `ort` on this host is now `0.1.7` (`6dc24cb`). Card stays in
  `qa` for owner live confirmation.

## Regression - 2026-12-06 (streaming deltas appended after interrupt)

Owner report on the `BUG-087` incremental-streaming build: after the interrupt is
accepted and the UI already shows the session halted, "thinking" keeps getting
appended to the transcript. This is a display/append regression introduced by
`BUG-087`'s `message.part.delta` path, not a failure of the server abort itself
(the session does return to idle and generation stops).

Root cause (two-part):

- `run_prompt_turn` runs its snapshot/delta forwarder in a detached `update_task`.
  The hard-cancel abort path (BUG-043) drops the run future, which detaches that
  task; deltas already buffered in the unbounded channel were then broadcast
  **after** `finalize_run_without_terminal` and the idle transition.
- The TUI applied every `message.part.delta` to the trailing text/reasoning part
  with no terminal check. After abort, `mark_finished` appends a fallback text
  part, so a late reasoning delta still finds the earlier reasoning part and
  appends to it — visible "thinking" after the halt.

Fix:

- `crates/opencode-server/src/routes.rs`: `run_prompt_turn` now receives the
  run-scoped cancel token; the update task drops buffered deltas once the run is
  cancelled instead of forwarding them to a halted session.
- `crates/opencode-tui/src/context/session_context.rs`: `append_part_delta`
  treats a message that already carries a terminal record (`finish`/`error`) as
  immutable and ignores the delta (no append, no refetch).

Verification: new `part_delta_ignored_after_message_finished` test;
`cargo test -p opencode-tui --lib` (275 passed), `opencode-server` lib (82
passed), existing abort tests pass; `cargo clippy` has no new errors.

- Regression source: `BUG-087` (incremental `message.part.delta` streaming).
- Not the same as `BUG-064` (detached process escaping); here generation does
  stop, only stale deltas were replayed to the view after the halt.
- Delivery: PR #230 into `development` (three commits; BUG-057 commit also
  compile-checked standalone).
- QA (PR #230 branch binary, mock provider):
  `scripts/qa/ort-qa.sh interrupt` PASS (reasoning_stream, reasoning_quiet:
  abort stopped generation, session idle with terminal record) and
  `scripts/qa/ort-qa.sh tui-interrupt` PASS (`Esc Esc` stopped generation via
  the TUI). The specific post-halt append is covered by the
  `part_delta_ignored_after_message_finished` unit test; the live `ort` visual
  check is the remaining owner step.
- CI on PR #230: clippy, check, test, fmt, native all green.

## Release (2026-12-06)

- Shipped in **v0.1.9** (release PR #231, merge `aa30164`).
- Fleet deploy verified at `aa30164` on all active machines (incl. xp-farmer
  after a transient SSH-unreachable retry).
- Remaining gate: live QA on the released build — after accepting an interrupt,
  reasoning/text must stop immediately with no further appends.
- Policy (2026-12-06): live gate on shipped v0.1.9. Per
  `invariants/qa/README.md` (90-day shipped-unverified auto-close), if no defect
  is reported by **2027-03-06**, move to `done` (Fixed) with the ship/deploy
  evidence unless a harness check closes it sooner.

## Investigation + fix - 2026-12-16 (complete stop: queue race, tool cancellation, TUI latch)

Live evidence (this host, installed v0.1.19, shared `opencode-ort/opencode.db`):

- A live session on the local server had a queued follow-up prompt while the
  active turn was running a slow `grep`/bash tool batch. An abort request
  cancelled the active turn, and the queued follow-up immediately started the
  next assistant turn. The transcript showed the old assistant message
  `finish=aborted` ("interrupted") while a new assistant message kept
  thinking/streaming; this matches the operator report exactly.
- Reproduced deterministically in isolation with a queued follow-up prompt:
  after `Esc Esc`, the UI showed `▣ Default · interrupted` and at the same time
  `thinking  esc interrupt` for the queued turn (which then had to be stopped
  separately).
- Root causes confirmed in code:
  1. **Queue handoff race with abort grace.** `abort_active_session_prompt`
     cancelled the cooperative prompt token and slept 250 ms before the hard
     `run_cancel`. The cooperative run finished inside the grace; the drain loop
     saw `RunOutcome::Completed` and popped/started the queued prompt before
     abort cleared anything. Even a later queue clear could not stop the new
     turn. The original contract preserved queued prompts on abort, so "stop"
     could never stop the whole session.
  2. **TUI latch ignored repeated Esc.** `InterruptConfirmation::press_at`
     returned `false` while `Pending`, so spam-Esc after the first confirmed
     abort did nothing until a status change. On `aborted:false`
     ("Nothing to interrupt") the TUI cleared the latch but left cached
     `Running` status/spinner and transcript stale.
  3. **Cancelled tool batch kept executing.** `execute_tool_calls` looped over
     all tool calls even after `ctx.abort` was cancelled; blockers like
     `grep`/`code_search` used `spawn_blocking` without observing abort, and
     `glob`/`ls` had no cancellation check. A stopped turn could keep doing
     work/scanning.
  4. **Post-cancel stream updates.** The server `update_task` dropped deltas
     after cancel but still applied stale snapshots to shared state; hard
     cancel now breaks the update loop immediately.

Fix:

- `crates/opencode-server/src/routes.rs`:
  - `SessionQueue` now has a `stopping` flag. `abort_active_session_prompt`
    atomically (under the queue lock) marks the drain stopping, drains all
    waiting queued prompts, captures the active `run_cancel`, and removes the
    queued user messages BEFORE cancelling the active run. The drain loop sees
    `stopping`, discards any prompt that arrived during abort, and settles
    idle. `run_cancel` is registered in the same lock as the pop so abort can
    never miss the currently active token.
  - abort response includes `cleared_queued`; queued prompts are no longer
    auto-started after stop.
  - `update_task` breaks immediately once the hard cancel token is set.
- `crates/opencode-session/src/prompt.rs`: `execute_tool_calls` checks
  `ctx.is_cancelled()` before every tool call; cancelled/unstarted calls get
  `Tool execution aborted` instead of running.
- `crates/opencode-tool/src/{grep_tool,code_search_tool,glob_tool,ls,read}.rs`:
  cooperative cancellation checks during blocking scans / walks / reads.
- `crates/opencode-tui/src/components/prompt.rs`: pressing the interrupt key
  while `Pending` re-issues the abort instead of ignoring it.
- `crates/opencode-tui/src/app/app.rs`: after `aborted:false` reconcile status
  to `Idle` and refetch transcript; after any abort response refresh session
  status so a settled stop never leaves the spinner running.
- `invariants/message-queuing.md`: Decision 3 updated - abort stops the active
  run and clears queued prompts; explicit cancel remains for one queued item.
- QA: added `interrupt-queue` (server) and `tui-interrupt-queue` (real TUI) to
  `scripts/qa/ort-qa.sh`; mock now finishes non-conversation title requests in
  streaming scenarios and interrupt checks wait for the real tool-bearing
  conversation step before aborting.

Verification:

- `cargo test -p opencode-server --lib` -> 102 passed (updated abort queue
  contract tests).
- `cargo test -p opencode-tool --lib` -> 94 passed.
- `cargo test -p opencode-tui --lib` -> 327 passed (updated pending reissue test).
- `cargo test -p opencode-session --lib` -> 194 passed; 2 pre-existing
  `instruction::tests::test_find_up_*` failures unrelated to this change.
- `scripts/qa/ort-qa.sh all` -> ALL CHECKS PASSED, including new
  `interrupt-queue` and `tui-interrupt-queue` and existing `interrupt` /
  `tui-interrupt`.
- Note: local default-feature CLI build in this checkout fails on a missing
  `third_party/scopemux-core` native pin from the unrelated BUG-112 merge; QA
  binary was built with `cargo build -p opencode-cli --no-default-features`.

Disposition: Fixed on `development` via PR #285 (merge `ec87cfb`); card in `qa`
for merged-build verification.

## QA pass (2026-12-24) — PASSED

- Owner live QA confirmed interrupt during thinking stops the session.
- Automated:
  - `scripts/qa/ort-qa.sh interrupt` PASSED for both `reasoning_stream` and
    `reasoning_quiet`: abort returns idle, persists a durable terminal record,
    the mock observed provider connection close, and content stops growing.
  - `scripts/qa/ort-qa.sh tui-interrupt` PASSED: real TUI `Esc Esc` stopped
    generation on the quiet-thinking scenario.
  - `scripts/qa/ort-qa.sh interrupt-queue` and `tui-interrupt-queue` PASSED:
    Esc Esc also cleared the queued follow-up with no second provider step.
  - `cargo test -p opencode-tui --lib interrupt` passed (8/8).
- Accepted as done.
