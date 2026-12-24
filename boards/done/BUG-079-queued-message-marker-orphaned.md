---
id: "BUG-079"
title: "Queued prompt marker can be orphaned and show 'will be considered' forever"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "done"
created: "2026-12-04"
updated: "2026-12-24"
---

# Queued prompt marker can be orphaned and show `will be considered` forever

## Intake

- Source: owner report (2026-12-04): "one of the queued messages in a stack ... gets stuck
  below the input box and stays there forever stating 'will be considered'".
- Severity: `P2` (persistent, misleading queue state; no data loss, but the queue cannot be
  trusted and the row is pinned at the bottom of the transcript).
- Product: `opencode-modded-rust` (server queue ownership + TUI queued rendering).
- Related: `FEAT-083` (acknowledgement footer), `BUG-078` (queued render order),
  `BUG-073` (queued presentation), `BUG-054` (queued-row stability), `GATE-001`
  (queue contract), `invariants/message-queuing.md`.

## Reproduction

1. Start a turn and queue two or more prompts so the transcript shows several rows with
   `QUEUED` + `✓ acknowledged · will be considered`.
2. Cause ownership to be dropped before the runner consumes a prompt:
   - abort/interrupt while a queued prompt has been popped but not yet consumed, or
   - quit/restart `ort` (a fresh TUI server per launch) while prompts are still queued, or
   - a run panic/timeout/early return before `create_user_message`.
3. Observed: one queued row keeps `will be considered` forever. It has no queue entry and
   no active owner, so the drain loop can never clear it. On every snapshot merge it is
   re-appended to the end of the transcript, so it stays pinned at the bottom near the
   input area.
4. Expected: a prompt either executes, is explicitly cancelled, or is reconciled on restart.
   `will be considered` must never outlive queue/runner ownership.

## Root Cause

The `queued_pending` marker is an independent flag, not derived from queue/runner
ownership. Its lifecycle is split across paths:

- Accept sets it and enqueues the prompt: `routes.rs:2904-2985` (marker `:2937`).
- The drain pops the head out of `queue` and owns it: `routes.rs:3086-3110`.
- The marker is cleared only deep inside the runner, after ownership moved:
  `crates/opencode-session/src/prompt.rs:410-421` (`:420`).
- Abort drops the run and the owner without clearing the marker:
  `routes.rs:4922-4974`.
- Panic/timeout/early return follows the same drop path without consumption:
  `routes.rs:3153-3180`, `routes.rs:4263-4288`.
- `SESSION_QUEUES` is in-memory (`routes.rs:418-428`), but message `metadata` (including
  `queued_pending`) persists and reloads (`crates/opencode-storage/src/repository.rs:582-624,
  733-744`). There is no startup reconciliation, so every prompt queued at restart becomes
  permanently queued.
- `merge_session_snapshot` hoists every `queued_pending` message and re-appends it after run
  progress on each snapshot (`routes.rs:3293-3326`), which is why an orphan stays at the
  bottom of the transcript. This hoisting is placement only and has no dedicated card; it is
  not the state defect and must not be changed as part of this card.

Explicit cancel cannot repair this: `cancel_queued_prompt` only finds prompts still in
`queue.pending` (`routes.rs:4981-5028`); a prompt popped into the active owner is no longer
there and its message is left marked queued.

## Queue ingestion timing (2026-12-05 observation)

A second, distinct facet of the queue's trust problem, added from a live owner report during
a session on 2026-12-05. It is about **when** an already-owned queued prompt is drained, not
whether ownership is tracked.

### Observed

- A queued prompt submitted while a turn was running stayed `queued` for the entire remainder
  of that turn - through every reasoning/thinking segment and every tool/command call - and
  became active only after the whole multi-step turn had finished.
- Because a turn's length is unbounded (tool loops, long commands, subagents), the owner has
  no deterministic point at which they can predict the queued prompt will be ingested. In the
  reported case it lingered across subsequent user turns before it was picked up.
- Expected by the owner: handle a queued prompt at the next opportunity - ideally when the
  current reasoning/thinking step stops, or between tool calls - "just ASAP", rather than
  deferring it to the end of an entire multi-step turn.

### Why it happens (evidence)

- `drain_session_queue` is a strictly serial loop: it pops the next pending prompt only after
  `run_prompt_turn(...)` returns (`crates/opencode-server/src/routes.rs:3086-3181`).
  `run_prompt_turn` runs one `SessionPrompt` to a terminal finish, including the full
  `loop_inner` multi-step loop and all tool calls
  (`crates/opencode-session/src/prompt.rs:1293-1881`; the loop `continue`s after tool
  execution at `prompt.rs:1838-1863`, and only breaks when the assistant turn is finished).
- The `queued_pending` marker is cleared only when that next run begins consuming the prompt
  (`crates/opencode-session/src/prompt.rs:420`); until the previous run ends, every later
  prompt stays marked queued.
- There is no hand-off/injection hook at a reasoning-step or tool-call boundary. Searching
  `opencode-session` and `opencode-server` for steering / mid-turn injection finds no such
  mechanism.

### Chosen behavior (2026-12-05): step-boundary steering

Owner decision: consume queued prompts at the next step boundary by **steering into the
running turn** (not preempting it, not waiting for the whole turn).

- **Boundary.** At the first point where the current model step has finished generating and
  no tool is mid-execution - before the next provider request, which includes the gap
  between tool calls.
- **Action.** Pop the next queued prompt in FIFO order, append it as a normal user message to
  the running conversation, clear its `queued_pending` marker, and continue the same run. No
  new run and no preemption.
- **Context guard.** If the queued prompt specified a different model/agent/variant than the
  active run, defer it to the next turn boundary (deterministic fallback) instead of
  switching context mid-run.
- **Abort/cancel.** Abort still cancels the active run; individual queued-cancel is unchanged.
- **Observability.** Status stays `queued { position, depth }` until the prompt is steered;
  the steer is the deterministic, observable `queued -> consumed` transition.
- **Preserve** FIFO ordering and SM-1..SM-8 (no orphan marker).

### Scope note

- This facet does not change the TLA+ model (SM-1..SM-8) and adds no proof obligation; it is a
  promptness/scheduling rule assessed against the Rust code.
- The earlier "mid-turn steer injection" non-goal is overridden: step-boundary steering is the
  chosen mechanism (see "Chosen behavior").

## Formal Model (complete)

The state machine was studied with TLA+ before any code change, per the TLA+ workflow.

- Spec: `proofs/QueuedMessageState.tla`
- Configs: `proofs/QueuedMessageState.current*.cfg`, `QueuedMessageState.fixed*.cfg`,
  `QueuedMessageState.sweep-*.cfg`
- Notes + traces: `proofs/queued-message-notes.md`
- Tooling: TLC 2.19 (2024-08-08), standards `tla2tools.jar`, Java 8.

Result:

- `Mode = "current"` (today): `QueuedOwned` violated by Accept→Pop→Abort and by
  Accept→Restart; `IdleNoQueued` violated by a settled session with a queued marker;
  `StatusSane` violated by cancel leaving `status = queued` with an empty queue.
- `Mode = "fixed"` (corrected design): all safety invariants plus liveness
  (`EventuallyNotQueued`) hold; 4,733 states generated, 1,969 distinct, no error. The
  4-prompt stress variant passes at 101,822 generated / 40,869 distinct.

### Auto-sweep alternative (modelled, rejected)

The owner asked whether a "final processing at the very end" that auto-triggers
ingestion of leftover queued messages would be the only fix needed. It is modelled as
`AutoSweep` (constant `EnableAutoSweep`) and rejected:

- `sweep-orphan.cfg` (current + sweep): `QueuedOwned` is **still violated** at the
  Accept→Pop→Abort orphan state. The sweep fires only after the orphan exists, so it
  does not prevent the defect.
- `sweep-rerun.cfg` (current + sweep): violates `AbortedNotRequeued` — an aborted
  prompt is re-admitted and re-executed. Prompts are user intent, not a retryable job
  queue; auto-running them also risks breaking acceptance order.
- `fixed-sweep.cfg` (fixed + sweep): passes with the **same** state space as
  `fixed.cfg` (4,733 / 1,969) because the sweep never fires once ownership is
  authoritative. It is redundant.

Decision: the safe "final processing" is **reconciliation, not auto-run** — on startup
clear a persisted `queued_pending` marker with no volatile queue entry and mark the turn
explicitly unstarted (do not delete, do not run). This is fix-plan item 3 and preserves
the V1 no-resume contract.

Derived invariants are now recorded under "State-Machine Invariants" in
`invariants/message-queuing.md` (SM-1..SM-8). **They are verified for the model, not yet for
the implementation.**

## Fix Plan (gated on the model)

1. Make ownership the source of truth: clear `queued_pending` atomically when the drain pops
   the prompt out of the waiting queue (or define it to mean exactly "waiting in queue").
2. Finalize every unpromoted exit (abort, panic, timeout, provider-setup failure, early
   return) as a terminal non-queued turn; never drop an owner while its marker is set.
3. Reconcile on startup: any persisted `queued_pending` message with no volatile queue entry
   gets its marker cleared and is marked explicitly unstarted (V1 no-resume); do not delete
   or auto-run it. If resume is later adopted, rebuild the queue from `admitted_seq`.
4. Recompute run status when the last waiting prompt is cancelled while a run is active, so
   `queued` never outlives queue membership.
5. Add a debug invariant/assertion at queue transitions:
   `queued_pending(p) ⇒ p ∈ queue ∨ p = owner`.
6. Regression tests:
   - abort while the active prompt is unconsumed leaves no `queued_pending` marker;
   - server restart/load clears persisted queued markers (explicitly unstarted, not deleted);
   - cancel-last-while-active never leaves `status = queued` with an empty queue;
   - TUI never renders `will be considered` for a message whose marker is cleared.
7. Do not change the badge/footer contract (`GATE-001`, `FEAT-083`) or natural transcript
   order (`BUG-078`); this is a marker/ownership lifecycle fix.
8. Implement step-boundary steering per "Chosen behavior": before each provider request in
   `loop_inner` (after a step's generation and between tool executions), offer the next queued
   prompt to the runner, append it as a user message to the running session, and clear its
   marker. Wire this as a runner-supplied poll/hand-off callback so `opencode-session` stays
   decoupled from the server's `SESSION_QUEUES`; defer a prompt whose model/agent/variant
   differs from the active run to the next turn. Add a regression test that a prompt queued
   during a tool-calling turn is steered in before the turn ends.

## Non-goals

- Durable-resume of queued work (V1 remains no-resume).
- Redesigning the queued badge/footer or the transcript ordering.
- Rendering performance work.
- Styling of the queued row (that is `BUG-080`, on hold: orange strip + grey background).
  This card is state handling and correctness.
- Mid-turn steer injection is **in scope** as the chosen mechanism (step-boundary steering;
  see "Queue ingestion timing"). Preemption and durable resume remain out of scope.

## Done When

- The TLA+ `fixed` model remains the implementation contract, and the Rust code satisfies
  SM-1..SM-8 (debug assertion in place).
- No sequence of accept/abort/panic/restart/cancel can leave a message with
  `queued_pending = true` and no queue/owner.
- Quitting with queued prompts and relaunching renders them as explicit unanswered turns,
  never as permanent `will be considered` rows.
- A queued prompt is steered into the running turn at a deterministic, observable boundary
  (before the next provider request / between tool calls), not only when an entire multi-step
  turn completes; status/queue depth shows it pending until then.
- The four regression tests above pass, plus the existing queued-order/footer tests.

## Verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-server` and
  `-p opencode-tui --lib`.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-server -p opencode-tui`.
- Re-run `tla-tlc QueuedMessageState -config proofs/QueuedMessageState.fixed.cfg` after any
  contract change; re-run the current-model configs to confirm the defect stays captured.

## Notes

- Created 2026-12-04 from the owner report. The TLA+ study is complete; implementation has
  not started. The card is in `todo` so the fix can be taken as the next pass.
- The modelled defect is a classic duplicated-lifecycle-flag bug: a derived display flag was
  maintained separately from the ownership state it describes, and each exit path forgot it.

## Next Agent Instructions

**Current state:** TLA+ study complete; no product code changed. Card is in `todo`.
**Start here:** `proofs/queued-message-notes.md`, then SM-1..SM-8 in
`invariants/message-queuing.md`.
**Timing facet (2026-12-05):** step-boundary steering is chosen (see "Chosen behavior"); it
changes drain scheduling, not the TLA model. Implement it via a runner-supplied hand-off
callback so `opencode-session` does not depend on the server queue.
**Do not do more TLA+ work.** The model is complete, committed, and canonical (`ad347e4`);
do not re-run or extend it and do not add new proof obligations.
**Implement:** Fix Plan steps 1-7 above (clear marker at ownership transfer, finalize
unpromoted exits, reconcile on load, recompute status on cancel, debug assertion, tests).
**Verify code:**
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-server`
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib`
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-server -p opencode-tui`
**Do not:** change the `QUEUED` badge/footer contract (`GATE-001`, `FEAT-083`) or natural
transcript order (`BUG-078`); do not mark this card `done` without recorded QA.
**Styling follow-up:** `BUG-080` (on hold) adds an orange strip + grey background to a
queued message; it does not cover placement.

## Closeout (2026-12-04)

- TLA+ study, invariants, and the queued-message styling follow-up (`BUG-080`) committed and
  pushed on `development` at `ad347e4`.
- Model artifacts: `proofs/QueuedMessageState.*` and `proofs/queued-message-notes.md`.
  Derived invariants SM-1..SM-8 recorded in `invariants/message-queuing.md`.
- Verification: `current-*` configs violate `QueuedOwned` / `IdleNoQueued` / `StatusSane`;
  `fixed.cfg` (4,733 states) and `fixed4.cfg` pass safety + liveness; the end-of-run
  auto-sweep alternative is modelled and rejected (`sweep-*` configs).
- No product code changed. Remaining gate: implement Fix Plan steps 1-7; card stays `todo`.
- Study sessions retired (`ses_19ed879b` original model, `ses_538ff4` extension); this card is
  the single owner. **No more TLA+ work**; the model and invariants are committed at
  `ad347e4`.
- 2026-12-05: added "Queue ingestion timing" from a live report; binding invariant 14 added to
  `invariants/message-queuing.md`. No product code changed; card stays `todo`.
## Implementation (2026-12-05)

- **Marker ownership (fix-plan 1/2).** The drain now clears `queued_pending` atomically at the
  pop from the waiting queue, while holding the queue lock (`drain_session_queue`). The marker
  therefore means exactly "waiting in queue"; the active turn never owns a marked message, so
  abort/panic/timeout/early-return cannot orphan it. `finalize_run_without_terminal` is
  unchanged because there is no marker left to clear.
- **Startup reconciliation (fix-plan 3).** `server::reconcile_queued_markers` clears every
  persisted `queued_pending` at load (the volatile queue is empty after restart) and records
  `queue_reconciled = "unstarted"`; it never deletes or auto-runs the turn.
- **Status accuracy (fix-plan 4).** `cancel_queued_prompt` recomputes status after removing a
  waiting prompt: `Busy` when a run is active with an empty queue, `Idle` otherwise, or
  `Queued { position, depth }` while items wait.
- **Debug invariant (fix-plan 5).** `debug_assert_queue_invariant` asserts every
  `queued_pending` marker has a queue entry, called on accept, drain pop, cancel, and steer.
- **Step-boundary steering (fix-plan 8 / chosen behavior).** `opencode-session` gained
  `SteerInput` + `QueueHandoff` and a `prompt_with_update_hook_and_handoff` entry point. At the
  start of each step after the first, the runner asks the server for the next compatible
  queued prompt; the server pops it FIFO, resolves mentions, clears its marker, and the runner
  appends it as a user message and continues the same run. Incompatible model/agent/variant
  prompts are deferred to the next turn. A regression test proves the second model request
  contains the steered prompt.
- **Tests.** `opencode-session --lib` 193 passed (incl. steering test);
  `opencode-server --lib` 87 passed (incl. pop/abort no-orphan, steering pop/defer, cancel
  status, restart reconcile). `cargo fmt --check` clean; clippy no errors on both crates.
## QA Handoff (2026-12-05)

- PR `fix/BUG-079-queued-marker-ownership` open against `development`.
- QA environment: the isolated worktree at `/home/matrillo/apps/opencode-modded-rust-bug079`
  (the main checkout has unrelated in-progress work).
- Focus: queue a prompt during a tool-calling turn and confirm it is steered in before the turn
  ends; abort/restart must not leave `will be considered`; cancel the last waiting prompt while
  a run is active and confirm status leaves `queued`.

## Merge (2026-12-06)

- PR #228 merged into `development` as `166fbfa`; the task branch was cleaned up.
- Remaining gate: owner QA. Card stays in `qa` until a QA report is recorded or the owner
  explicitly completes it.
- Next agent: run `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session --lib` and
  `-p opencode-server --lib`; do not promote to `done` without QA.

## Release (2026-12-06)

- Shipped in **v0.1.9** (release PR #231, merge `aa30164`).
- Fleet deploy verified at `aa30164` on all active machines (incl. xp-farmer
  after a transient SSH-unreachable retry).
- Remaining gate: live QA on the released build — queue a prompt during a
  tool-calling turn and confirm it is steered in before the turn ends;
  abort/restart must not leave `will be considered`.
- Policy (2026-12-06): live/subjective gate on shipped v0.1.9. Per
  `invariants/qa/README.md` (90-day shipped-unverified auto-close), if no defect
  is reported by **2027-03-06**, move to `done` (Fixed) with the ship/deploy
  evidence unless a harness check closes it sooner.

## QA pass (2026-12-24) — PASSED

- Owner live QA confirmed queued-prompt acknowledgement/steering/clearing works
  correctly; no stale `will be considered` rows observed.
- Automated:
  - `cargo test -p opencode-server --lib queue` passed (21/21), including
    pop/abort no-orphan, cancel status, restart reconcile, and steered-prompt
    tests.
  - `cargo test -p opencode-server --lib steer` passed (3/3).
  - `cargo test -p opencode-session --lib steers` passed (2/2).
  - `cargo test -p opencode-tui --lib queued` passed (12/12), including
    acknowledgement-footer and optimistic reconciliation tests.
  - `scripts/qa/ort-qa.sh interrupt-queue` passed (`aborted=true`,
    `cleared_queued=1`, no second provider step).
  - `scripts/qa/ort-qa.sh tui-interrupt-queue` passed (Esc Esc cleared queued
    follow-up and no second model step ran).
- Accepted as done.
