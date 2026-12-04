---
id: "BUG-079"
title: "Queued prompt marker can be orphaned and show 'will be considered' forever"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "todo"
created: "2026-12-04"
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

## Non-goals

- Mid-turn steer injection; durable-resume of queued work (V1 remains no-resume).
- Redesigning the queued badge/footer or the transcript ordering.
- Rendering performance work.
- Styling of the queued row (that is `BUG-080`, on hold: orange strip + grey background).
  This card is state handling and correctness only.

## Done When

- The TLA+ `fixed` model remains the implementation contract, and the Rust code satisfies
  SM-1..SM-8 (debug assertion in place).
- No sequence of accept/abort/panic/restart/cancel can leave a message with
  `queued_pending = true` and no queue/owner.
- Quitting with queued prompts and relaunching renders them as explicit unanswered turns,
  never as permanent `will be considered` rows.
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
