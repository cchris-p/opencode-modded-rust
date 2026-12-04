# Queued Message State Machine — TLA+ Study

Status: model checked; **invariants verified against the corrected model only**. The
current product code is modelled as `Mode = "current"` and violates them. No product
code has been changed by this study.

- Owner card: `BUG-079` (queued message marker orphaned, permanent `will be considered`).
- Related: `FEAT-083` (acknowledgement footer), `BUG-073` (queued render order),
  `BUG-054` (queued-row stability), `GATE-001` (queue contract).
- Spec: `proofs/QueuedMessageState.tla`
- Configs: `QueuedMessageState.current*.cfg`, `QueuedMessageState.fixed.cfg`
- Raw TLC output: `QueuedMessageState.*.tlc.out`

## Scope and audit (2026-12-04)

Owner clarification: this study is about **state handling and overall correctness only**.
Styling/formatting/placement of the queued row is explicitly out of scope and has its own
card (`BUG-080`, on hold).

What the model actually claims, separated by confidence:

- **Confirmed real defects (match the owner report):**
  - `QueuedOwned` violated by accept -> pop -> abort (the marker orphans after ownership is
    dropped) and by accept -> restart (persisted metadata survives, the volatile queue does
    not).
  - `IdleNoQueued` violated at the same settled-idle orphan state.
  These are why one queued row can show `will be considered` forever.
- **Secondary state inconsistency (not the reported bug):** `StatusSane` can be violated
  while a run is still active after the last *waiting* prompt is cancelled (status reads
  `queued` with an empty queue until the run finishes). This is a real but transient
  status-accuracy issue, covered by fix-plan item 4; it is not the permanent stuck-marker
  defect.
- **Not modelled / not required:** rendering, footer styling, transcript ordering, and the
  "pinned at the bottom" placement. The model abstracts rendering and requests **no**
  styling change. The hoisting that pins an orphan at the bottom is `BUG-080` (on hold).

Model assumptions re-checked against the code: abort drops the owner without clearing the
marker; restart loses `SESSION_QUEUES` while message metadata persists; `Consume` clears the
marker; `Pop` transfers ownership. The core `QueuedOwned`/`IdleNoQueued` findings therefore
reflect the actual state machine, not a modelling artifact.

## Tooling

- `tla2tools.jar` (standards vendor): TLC **2.19 of 08 August 2024**.
- Java: `1.8.0_514`.
- Raw TLA+ (no PlusCal), matching the existing `proofs/` convention in this fleet.
- The `tla-*` shell wrappers were not on this non-interactive `PATH`; TLC/SANY were
  invoked with the pinned jar directly. The resolved jar is the standards default
  `~/standards/vendor/tlaplus-tooling/tla2tools.jar`.

## Study Target

The per-session prompt queue and the `queued_pending` message marker that drives the
TUI `QUEUED` badge and the `✓ acknowledged · will be considered` footer.

Observed defect: while several prompts are queued, one prompt can remain
`queued_pending = true` with no queue entry and no active runner. It renders
`will be considered` forever and, because the snapshot merge re-appends every queued
message to the end of the transcript on each update, it stays pinned at the bottom of
the conversation (next to/below the input area) instead of draining.

## Runtime Entities And Enabling Predicates

| Entity | Where | Enabling / meaning |
| --- | --- | --- |
| `SESSION_QUEUES[session].pending` | `crates/opencode-server/src/routes.rs:418-428` | Volatile in-memory FIFO of accepted-but-not-active prompts. Not rebuilt on startup. |
| `queue.active` | same | True while a drain loop owns the session. |
| `queue.run_cancel` | same | Cancellation token for the current turn. |
| `queued_pending` message metadata | set at `routes.rs:2937`; cleared only at `crates/opencode-session/src/prompt.rs:420` | The only source of the DTO `queued` flag (`routes.rs:1148`) and therefore the TUI badge/footer. |
| `admitted_seq` metadata | `routes.rs:2940` | Monotonic per-session acceptance order. |
| `SessionRunStatus` | `routes.rs` (`Busy` / `Queued{position,depth}` / `Idle`) | Exposed status; updated on accept, pop, finish, abort, idle. |
| `ACTIVE_PROMPTS` | `routes.rs:394` | Active-run registry used by abort. |
| Assistant completion | TUI `compute_pending_assistant_idx` `crates/opencode-tui/src/components/session.rs:1187` | Legacy queued-boundary fallback; explicit marker is authoritative. |
| `Message.queued` / `Message.acknowledged` | `crates/opencode-tui/src/context/session_context.rs:39-45` | `queued` mirrors the server marker; `acknowledged` is a sticky TUI-only transition. |
| Footer rendering | `crates/opencode-tui/src/components/session_message.rs:71-111` | `queued` → `will be considered`; `acknowledged` → `now being considered`. |
| Snapshot merge queued hoist | `crates/opencode-server/src/routes.rs:3293-3326` | Extracts every `queued_pending` message and re-appends it after run progress on every merge. |

## Transition Inventory

| Transition | Code | Model action | Marker effect |
| --- | --- | --- | --- |
| Accept | `accept_prompt_with_parts` `routes.rs:2904-2985`; marker `:2937`, seq `:2940`, enqueue `:2943-2952` | `Accept(p)` | sets `queued` |
| Start drain / pop head | `drain_session_queue` `routes.rs:3086-3110` | `Pop` | current: unchanged; fixed: clears to `active` |
| Consume in runner | `create_user_message` `prompt.rs:410-421` | `Consume` | clears `queued_pending` |
| Finish turn | `drain_session_queue` loop `routes.rs:3086-3180` | `Finish` | sets `finished` (already non-queued) |
| Abort active run | `abort_active_session_prompt` `routes.rs:4922-4974` | `Abort` | current: unchanged; fixed: `cancelled` |
| Panic / timeout / early return before consume | `drain_session_queue` outcome handling `routes.rs:3153-3180`; early return at `run_prompt_turn` `routes.rs:4263-4288` | `Abort` | current: unchanged; fixed: `cancelled` |
| Explicit cancel of waiting prompt | `cancel_queued_prompt` `routes.rs:4981-5028` | `Cancel(p)` | `cancelled` + removed from queue |
| Drain observes empty queue | `routes.rs:3090-3102` | `DrainIdle` | unchanged; status idle |
| Process restart | `SESSION_QUEUES` is in-memory (`routes.rs:418-428`); messages persist `metadata` (`crates/opencode-storage/src/repository.rs:582-624,733-744`) and reload it | `Restart` | current: unchanged (orphan); fixed: `unstarted` |
| End-of-run auto-sweep (proposed, rejected) | not in code; `AutoSweep` in the model only | `AutoSweep` | re-admits an orphan; re-runs aborted work |

Grep evidence for the restart gap: `queued_pending` appears only in
`opencode-session/src/prompt.rs` and `opencode-server/src/routes.rs`; there is no
load/startup reconciliation for it, and `SESSION_QUEUES` is only read/written by
accept, drain, abort, and cancel.

## Candidate Invariants

Safety:

1. **`QueuedOwned` (core).** A message with `queued_pending = true` is either waiting
   in `queue` or held as the active `owner`. No orphan marker state exists.
2. **`IdleNoQueued`.** When the session status is `idle`, no message is still marked
   queued. (A settled session never leaves a permanent footer.)
3. **`QueueSane`.** Queue entries are unique, every queue entry is marked queued, and
   every queue entry was admitted.
4. **`Fifo`.** Queue order is a subsequence of acceptance order.
5. **`OwnerSane`.** At most one owner; owner is `none` iff phase is `idle`; an owner
   was admitted.
6. **`StatusSane`.** `idle` iff not draining, no owner, and an empty queue; `queued`
   implies a non-empty waiting queue.
7. **`CancelRemoved`.** A cancelled prompt is no longer in the waiting queue.
8. **`AbortedNotRequeued`.** A prompt the user aborted is never re-admitted to the
   waiting queue automatically. This is the invariant the rejected end-of-run
   auto-sweep violates.

Liveness (under `WF_vars(Next)` on the whole state machine):

9. **`EventuallyNotQueued`.** For every admitted prompt,
   `<> (msg[p] # "queued")` — a queued prompt must eventually stop advertising
   `will be considered`, whether by execution, cancellation, abort finalization, or
   restart reconciliation.

Fairness assumption: the drain task is continuously scheduled in the server, so the state
machine cannot stutter forever while a transition is enabled — this is modelled as
`WF_vars(Next)`. Abort and Restart are treated as adversarial environment actions and are
**not** assumed fair; the corrected model still clears the marker on each of them.

The model abstracts rendering; `EventuallyNotQueued` is the state-level statement of
"the footer does not stay forever".

## TLC Results

### Current implementation (`Mode = "current"`)

| Config | Property | Result |
| --- | --- | --- |
| `current-abort.cfg` | `QueuedOwned` | **VIOLATED** (exit 12) — Accept → Pop → Abort |
| `current-restart.cfg` | `QueuedOwned` | **VIOLATED** (exit 12) — Accept → Restart |
| `current-idle.cfg` | `IdleNoQueued` | **VIOLATED** (exit 12) — Accept → Restart, status idle with marker set |
| `current-status.cfg` | `StatusSane` | **VIOLATED** (exit 12) — cancel drains the queue but leaves status `queued` |
| `current.cfg` (combined) | first violation | `QueuedOwned` (10 states, depth 3) |

Abort counterexample (annotated):

```
Accept p1   queue=<<p1>>     msg[p1]=queued
Pop         queue=<<>>       owner=p1, phase=resolving, msg[p1]=queued
Abort       queue=<<>>       owner=none,  phase=idle,      msg[p1]=queued   <-- orphan
```

After that state, `p1` is not in the queue and has no owner, so nothing can ever clear
it. `IdleNoQueued` fails at the same state once status settles to `idle`.

Restart counterexample:

```
Accept p1   queue=<<p1>>     msg[p1]=queued
Restart     queue=<<>>       msg[p1]=queued   <-- persisted metadata survives, queue does not
```

Status counterexample:

```
Accept p1, p2        queue=<<p1,p2>>   status=queued
Cancel p1, Cancel p2 queue=<<>>        status=queued   <-- queued with empty queue
```

### Corrected model (`Mode = "fixed"`)

`fixed.cfg` runs all nine safety invariants (including `AbortedNotRequeued`) plus the
liveness property under `FairSpec = Spec /\ WF_vars(Next)`:

```
Model checking completed. No error has been found.
4733 states generated, 1969 distinct states found, 0 states left on queue.
Checking 3 branches of temporal properties ... Finished checking temporal properties.
```

A 4-prompt stress variant (`QueuedMessageState.fixed4.cfg`, `Prompts = {p1..p4}`,
`QueueLimit = 4`) also passes: 101,822 states generated, 40,869 distinct, no error.

The state counts rose from the earlier 3,368 / 60,994 because the model now also
tracks the bounded `aborted` set (below).

### Alternative studied: end-of-run auto-sweep

The owner asked whether a "final processing at the very end" that auto-triggers
ingestion of leftover queued messages would be the only fix needed. It is modelled
as `AutoSweep` (guarded by `EnableAutoSweep`) and **rejected**:

| Config | Checked | Result |
| --- | --- | --- |
| `sweep-orphan.cfg` | `QueuedOwned` | **VIOLATED** (exit 12) — Accept → Pop → Abort still creates the orphan before any sweep can fire |
| `sweep-rerun.cfg` | `AbortedNotRequeued` | **VIOLATED** (exit 12) — Accept → Pop → Abort → AutoSweep re-admits and re-executes the aborted prompt |
| `fixed-sweep.cfg` | all safety + `AbortedNotRequeued` + liveness | passes with the **same** state space as `fixed.cfg` (4,733 / 1,969) — the sweep never fires |

Conclusions:

1. The sweep is **not sufficient**: it runs only after the orphan exists, so the
   safety invariant is still violated in the intervening idle state, and the loop can
   never be shown correct while the marker lifecycle is wrong.
2. If it re-admits orphaned markers, it **auto-executes work the user aborted**, and
   can reorder work relative to acceptance order (`Fifo`). Prompts are user intent,
   not a recoverable job queue.
3. The sweep is **not necessary**: once ownership is the single source of truth
   (`fixed`), no orphan `queued` state is reachable and the sweep is dead code.

The safe "final processing" is therefore **reconciliation, not auto-run**: at startup
clear any persisted `queued_pending` marker whose prompt has no volatile queue entry and
mark it explicitly unstarted (do not delete, do not run). That is fix-plan item 3 in
`BUG-079`; it preserves the V1 no-resume contract and does not re-execute anything.

## Corrected Design (modelled, not yet implemented)

Make queue/runner ownership the single source of truth for the marker, instead of a
separate flag whose lifetime is patched in each exit path:

1. **Clear at ownership transfer.** When the drain pops the head into the active
   runner (`Pop`), clear `queued_pending` atomically. A message is `queued` exactly
   while it is waiting in `queue`, never while it is owned by a runner.
2. **Finalize every unpromoted exit.** Abort, panic, timeout, provider-setup failure,
   or any early return before the runner consumes the message must finalize the owned
   prompt as `cancelled` (marker cleared). No exit path may drop ownership while the
   marker is still set.
3. **Reconcile on startup.** On load, any persisted `queued_pending` message has no
   volatile queue entry. Since V1 does not resume queued work, clear the marker and
   mark the turn explicitly unstarted (do not delete it, do not auto-run it). If
   resume is ever adopted, rebuild `SESSION_QUEUES` from `admitted_seq` instead.
4. **Recompute status on cancel.** Cancelling the last waiting prompt while a run is
   active must move the exposed status off `queued` (to `busy`/`idle`), so `queued`
   never outlives queue membership.
5. **Assert the invariant in code.** Add a debug assertion / periodic reconciliation:
   `queued_pending(p) ⇒ p ∈ queue ∨ p = owner` after every queue transition.

Explicitly **not** part of the corrected design: an end-of-run auto-sweep that
re-executes orphaned markers. The model shows it is late (does not prevent the orphan),
harmful (re-runs aborted prompts), and redundant once ownership is authoritative. See
"Alternative studied: end-of-run auto-sweep" above.

## Assumptions And Gaps

- Single session modelled; cross-session isolation is assumed and not re-proven.
- The queue bound is modelled (`QueueLimit`) but overflow rejection is not the studied
  behavior.
- Rendering, streaming, provider failures, and tool execution are abstracted into
  `Consume` / `Finish` / `Abort`; the model proves the marker/ownership contract, not
  token or provider behavior.
- The TUI `acknowledged` sticky flag is not modelled separately; it is a pure function
  of observing `queued → not queued`, so `EventuallyNotQueued` covers its permanent
  "will be considered" state.
- `Restart` models a process/server restart, which is the normal `ort` launch path
  (a fresh TUI server per workspace per `AGENTS.md`). Persisted sessions reload message
  metadata while `SESSION_QUEUES` starts empty.
- The TUI's legacy positional fallback (`is_queue_message`,
  `crates/opencode-tui/src/components/session.rs:1206-1209`) can still treat a message as
  queued while a live assistant turn sits before it, even after the server clears the
  explicit marker. It is not modelled because it cannot orphan exactly one message
  permanently, but the implementation should make the explicit marker authoritative and
  keep the fallback only for older snapshots.
