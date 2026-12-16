# Message Queuing Invariants

Status: **Approved / binding** (2026-09-21, via `GATE-001`). The invariants below are binding. The
pre-implementation snapshot, proposed design, and decision list are retained as historical rationale;
the current implemented behavior is summarized here and in `wiki/cli-surface.md`.

This document owns the rules for ordering and serializing prompt/message delivery to a
session. It is the authoritative queuing contract; `invariants/cli-task-targeting.md` keeps
the CLI-specific targeting rules and defers queuing semantics here.

## Scope

- Applies to any message submitted to a session that produces agent work: TUI prompts,
  CLI/`task` sends, direct HTTP/API prompt calls, and any future client.
- Covers server-side per-session acceptance, ordering, execution, status, abort, and
  persistence of queued prompts.
- Does not cover transport attach/detach, server discovery/reuse, or non-prompt operations
  (shell, command execution, fork).

Terminology:

- **Accepted**: the server has durably taken responsibility for a prompt.
- **Queued**: accepted but not yet executing.
- **Active**: the single prompt currently executing for a session.
- **Queue**: the per-session ordered set of accepted-but-not-yet-active prompts.

---

## Current Behavior

> **Implementation status (updated 2026-09-26):** The queuing invariants are implemented on the
> server, in the TUI, and in the CLI task surface (`GATE-001` queue; CLI client `CLI-001`/`CLI-006`,
> both `done` 2026-09-23). A shared per-session FIFO queue with a single drain loop, accept-time
> materialization with single ownership, a `Queued` run status, abort-active plus abort-clears-
> queued and explicit queued cancel, and `prompt_async` aliased to the queued path are all live. The one deliberate partial is
> the CLI run-footer "Manage queued prompts" surface, which is conditional on an interactive
> `opencode run` surface existing (`CLI-002`, `hold`).

### Historical Pre-implementation Baseline (pre-`GATE-001`)

### Endpoints

Registered in `crates/opencode-server/src/routes.rs:143-145`:

- `POST /session/{id}/prompt` -> `session_prompt` (`routes.rs:1710`)
- `POST /session/{id}/prompt/abort` -> `abort_prompt` -> `abort_active_session_prompt` (`routes.rs:2076`, `routes.rs:2083`)
- `POST /session/{id}/prompt_async` -> `prompt_async` (`routes.rs:2280`)

### `session_prompt` (the canonical path)

1. Derives prompt text from `message`, or from `command` + `arguments`; returns
   `BadRequest` if neither is present (`routes.rs:1715-1726`).
2. Verifies the session exists, then resolves provider/model synchronously
   (`routes.rs:1728-1739`).
3. `tokio::spawn`s the actual work and immediately returns
   `{"status":"started","model":...,"variant":...}` (`routes.rs:1747`, `routes.rs:2069-2073`).
4. Inside the spawned task:
   - clones a snapshot of the session (`routes.rs:1748-1754`),
   - sets run status `Busy` (`routes.rs:1755`),
   - resolves agentic context (agent, system prompt, tools, params),
   - builds permission and question callbacks,
   - constructs a fresh `SessionPrompt` and **overwrites**
     `ACTIVE_PROMPTS[session_id]` (`routes.rs:1983-1986`),
   - runs `prompt_with_update_hook`, streaming session snapshots through
     `state.sessions` and broadcasting `session.updated` with source `prompt.stream`.
5. On completion it removes itself from `ACTIVE_PROMPTS` only if the stored `Arc` is still
   pointer-equal (`routes.rs:2043-2050`), updates the session, broadcasts `prompt.final`,
   sets status `Idle`, and persists (`routes.rs:2053-2066`).

### Key structural facts

- `ACTIVE_PROMPTS` is `HashMap<String, Arc<SessionPrompt>>` keyed by session id: a **single
  slot with last-writer-wins**, not a queue (`routes.rs:301-302`).
- There is **no serialization**: two concurrent `/prompt` calls for the same session spawn
  two independent tasks. Each clones the session at start; both stream snapshots into shared
  state and both write the session at the end, so they can interleave, overwrite, and
  reorder history.
- `SESSION_RUN_STATUS` (`routes.rs:298`) has only `Idle`, `Busy`, `Retry`; there is no
  `queued` state. `Busy` is set when execution begins, not when a request is accepted.
- `GET /session/status` merges session lifecycle status with run status and exposes
  `status`, `idle`, `busy`, `attempt`, `message`, `next` (`routes.rs:331-369`).

### `prompt_async` (misleading stub)

`prompt_async` (`routes.rs:2280`) appends a user message and an empty assistant message to
the session, persists, and returns `{"status":"queued","message_id":...,"model":...}`
(`routes.rs:2296-2313`). It never creates a `SessionPrompt`, never calls a provider, and
never executes. The result is a persisted unanswered assistant turn. This is the only code
that claims to "queue" a prompt, and it does not queue or execute anything.

### Abort

`abort_active_session_prompt` (`routes.rs:2083`) looks up `ACTIVE_PROMPTS[session_id]`,
cancels that runner, and sets `Idle`. Only the currently tracked runner can be cancelled;
orphaned concurrent runners and accepted-but-unstarted prompts cannot be found or cancelled
because they are not represented anywhere.

### Clients

- TUI submits through `ApiClient::send_prompt` -> `POST /session/{id}/prompt`
  (`crates/opencode-tui/src/api.rs:533`).
- TUI `submit_prompt` (`crates/opencode-tui/src/app/app.rs:2297`) has **no busy guard**; a
  user can press Enter while a prompt is running and fire a second `/prompt`.
- The `opencode task` CLI surface (`new`/`send`/`view`/`status`) submits through the canonical
  `/session/{id}/prompt` path and reports `started`/`queued` with queue position/depth
  (`CLI-001`/`CLI-006`, `done`; `crates/opencode-cli/src/main.rs:2942-2975`).
- The TUI prompt stash (`crates/opencode-tui/src/components/prompt.rs:659`) and the server's
  `TUI_REQUEST_QUEUE` (`routes.rs:4260`) are unrelated to prompt queuing (draft storage and
  server-to-TUI control injection respectively).

### Observed gaps

1. Concurrent prompts to one session race and can corrupt or reorder history.
2. `prompt_async` reports `queued` but never runs, leaving a dangling assistant turn.
3. Status cannot express "queued" or queue depth.
4. Abort cannot reach accepted-but-unstarted work.
5. No client can tell whether its send started or is waiting.
6. Restart loses any in-flight/queue intent because none is durably represented.

---

## Binding Invariants

Approved 2026-09-21 via `GATE-001`. Implementation status: 1-9, 11, and 12 are implemented; 10 is
partially implemented (in-memory queue plus transcript persistence, no resume); 13 holds (no
lifecycle changes); 14 (deterministic next-opportunity ingestion) is **not** implemented - the
drain loop consumes the next prompt only after the whole current turn completes.

As of 2026-12-04 the marker/ownership state machine does **not** satisfy the derived
state-machine invariants below: abort, failure, or a process restart can orphan a
`queued_pending` marker, and the TUI then shows `will be considered` forever. See
`BUG-079`, `proofs/QueuedMessageState.tla`, and `proofs/queued-message-notes.md`.

As of 2026-12-05 the drain scheduling also does **not** satisfy invariant 14: a queued prompt
waits for the entire multi-step active turn (all reasoning and tool calls) instead of being
consumed at the next boundary. See `BUG-079` "Queue ingestion timing".

1. **One active run per session.** A session executes at most one agentic prompt at a time.
   Concurrency across different sessions is allowed and independent.

2. **Every accepted prompt is ordered FIFO per session.** Ordering is by server acceptance
   order, not client wall-clock send order. There is no cross-session ordering guarantee.

3. **Acceptance is explicit and lossless.** A prompt is either accepted (started or queued)
   or rejected with a clear error. Acceptance must never silently drop, replace, or
   overwrite another accepted prompt.

4. **One canonical path.** TUI, CLI, and API all deliver prompts through the same canonical
   server/session prompt path and the same `SessionPrompt` runtime. No parallel executor and
   no endpoint may fake queueing by appending messages without execution.

5. **Queue-aware acceptance response.** Every prompt endpoint returns whether the request is
   `started` or `queued`, with a stable request/message identifier and, when queued, its
   position or queue depth. `prompt_async` must become a real queued execution path or be
   removed/aliased; it must never remain a message-append stub.

6. **Status distinguishes queued from busy.** Run status exposes at least `idle`, `busy`, and
   `queued` (with queue depth/position). Transitions are broadcast as `session.status`
   events and readable from `GET /session/status`.

7. **Shared observable state.** Queued prompts and their results are visible to every client
   through normal session state (`session.updated` / transcript). A queued user message
   appears immediately and is marked pending until it becomes active. In the TUI, a pending
   queued message stays in its natural transcript position (below the live assistant turn,
   including its thinking block) and is marked by an orange left strip plus the
   acknowledgement footer rather than being lifted above the live turn; when the server
   consumes a prompt it clears the pending marker and the message becomes a normal ingested
   turn. TUI and CLI observe the same ordering and results.

8. **Abort and cancel are complete.** The runtime can cancel the active run and can
   explicitly remove queued prompts. Cancelled items are represented as cancelled turns and
   are never left as unresolved pending work. Abort must not be limited to whichever runner
   happens to be tracked.

9. **Failure isolation.** A provider/tool error in one prompt fails only that prompt and
   records an explicit error turn; it does not corrupt ordering, and the next queued prompt
   proceeds.

10. **Durable ordering intent.** Accepted prompt intent is persisted such that restart cannot
    silently reorder or lose it. On startup, queued-but-unstarted work is either resumed or
    explicitly marked cancelled/unstarted; silent loss is forbidden. The exact resume policy
    is decided below.

11. **Bounded queues with backpressure.** Each session has a defined queue bound. Overflow is
    rejected explicitly (never dropped silently) and does not affect already-accepted work.

12. **Client honesty.** A client that cannot stream queued work must report queued status
    rather than implying execution. `--stream` semantics for a queued request are defined
    explicitly (follow on start, or report unavailable-while-queued).

13. **No lifecycle side effects.** Queuing must not change `ort` TUI launch/attach/detach or
    same-workspace server reuse behavior; those remain owned by their own board items.

14. **Deterministic next-opportunity ingestion (step-boundary steering).** A queued prompt is
    consumed by steering it into the running turn at the first boundary where the current
    model step has finished generating and no tool is mid-execution (before the next provider
    request, which includes the gap between tool calls) - rather than only when an entire
    multi-step turn completes. Steering appends the prompt as a user message to the running
    conversation and clears its pending marker; it does not start a new run or preempt the
    active one, and a prompt whose model/agent/variant differs from the active run defers to
    the next turn. The boundary must be deterministic so a client can predict when a queued
    prompt becomes active, and the queue must not sit idle at a boundary while the session
    keeps working. This is a promptness/scheduling rule: it constrains *when* an already-owned
    prompt drains and does not change the ownership state machine (SM-1..SM-8) or add a TLA+
    proof obligation. Implementation currently drains only at turn completion
    (`crates/opencode-server/src/routes.rs:3086-3181`); see `BUG-079`.

### State-Machine Invariants (TLA+ model, 2026-12-04)

Status: **Canonical / binding (model-verified 2026-12-04; implementation pending).** These are
the required product behavior; the current implementation violates SM-1, SM-2, and SM-6
(`BUG-079`). The TLA+ study is complete and is the canonical model
(`proofs/QueuedMessageState.tla`, `Mode = "fixed"`; traces in
`proofs/queued-message-notes.md`). **No further TLA+ modelling is required**; the remaining
work is the Rust implementation in `BUG-079`.

The `queued_pending` marker is a **derived ownership fact**, not an independent flag:

- **SM-1 (`QueuedOwned`).** A user message with `queued_pending = true` is either in the
  per-session waiting queue or held as the single active owner. No orphan marker state may
  exist.
- **SM-2 (`IdleNoQueued`).** An `idle` session has no message marked queued.
- **SM-3 (`QueueSane`).** Waiting entries are unique, marked queued, and admitted.
- **SM-4 (`Fifo`).** Waiting order is a subsequence of acceptance order.
- **SM-5 (`OwnerSane`).** At most one owner; owner is `none` iff the runner phase is `idle`.
- **SM-6 (`StatusSane`).** `idle` iff there is no drain, no owner, and an empty queue;
  `queued` implies a non-empty waiting queue. This is a state-accuracy invariant
  (fix-plan item 4), secondary to the core orphan-marker defect; it is not a
  styling/placement requirement (`BUG-080`, on hold).
- **SM-7 (`CancelRemoved`).** A cancelled prompt is not still waiting.
- **SM-8 (`EventuallyNotQueued`).** Every admitted prompt eventually stops advertising
  `will be considered`, whether by execution, cancellation, abort finalization, or startup
  reconciliation (liveness under weak fairness of the state machine).

Corrected lifecycle rules that make these inductive:

1. Clear `queued_pending` atomically when ownership leaves the waiting queue (drain pop), or
   define it to mean exactly "in the waiting queue". A message must never be marked queued
   while owned by the active runner.
2. Every exit before consumption (abort, panic, timeout, provider-setup failure, early
   return) finalizes the owned prompt as a terminal non-queued turn.
3. Startup reconciles persisted `queued_pending` messages: after restart there is no queue
   entry, so clear the marker and mark the turn explicitly unstarted (V1 no-resume), or
   durably rebuild the queue if resume is adopted.
4. Recompute run status when the last waiting prompt is cancelled so `queued` never outlives
   queue membership.

An end-of-run auto-sweep that re-executes orphaned markers is explicitly **rejected**
(`BUG-079`, `EnableAutoSweep` in the model): it fires only after the orphan exists, it
re-runs prompts the user aborted, and it is redundant once ownership is authoritative.
Recovery is reconciliation (clear the marker, mark the turn unstarted); it never
auto-runs a prompt, preserving the V1 no-resume contract.

---

## Implemented Design Shape (`GATE-001`)

This is the shape implemented by `GATE-001`; exact types are implementation detail.

- **Per-session queue state.** Replace the last-writer-wins `ACTIVE_PROMPTS` slot with:
  - an active-runner handle (single slot, guarded), and
  - a per-session `VecDeque<PendingPrompt>` (ordered), behind a per-session lock or owned by
    a dedicated per-session drain task.
- **Enqueue path.** The HTTP handler validates input, persists the user message with a
  `queued` marker, pushes a `PendingPrompt`, and returns `started` (if it took the active
  slot) or `queued` with position. A drain loop then executes prompts strictly in FIFO order,
  keeping `busy` while the queue is non-empty and transitioning to `idle` only when drained.
- **Drain scheduling.** The drain acts at the deterministic next-opportunity boundary: before
  the next provider request, once the current model step has finished and no tool is
  mid-execution (including between tool calls). It steers the next queued prompt into the
  running turn rather than waiting for whole-turn completion or preempting the run; a queued
  item's status/queue position reflects it until it is steered.
- **Active vs queued status.** `SESSION_RUN_STATUS` gains a `queued { position, depth }`
  variant (or equivalent), and `session_status` surfaces it.
- **Callbacks.** Permission/question callbacks are created per active prompt as today; queued
  prompts must not register callbacks until they become active.
- **Abort contract.** Define two operations: cancel-active (cancel current runner) and
  clear-queued (drop pending items as cancelled). Decide whether `abort` does one or both
  (see open decisions). Both must be able to address every accepted item.
- **Persistence.** Persist queued user messages (and a queued marker) via the existing
  session store. Do not add a separate queue store.
- **Bound.** A configurable per-session maximum (proposed default 32) rejects new sends with
  a clear "queue full" error once reached.

## Client Behavior

The TUI and CLI behavior below is implemented; the API item is implemented through the queue-aware
`/prompt` endpoint and the `prompt_async` alias.

- **TUI.** May keep its optimistic user message; a queued message renders as pending and is
  reconciled when `session.updated`/status shows it active or complete. The TUI may also
  queue locally before the server ack, but the server queue is authoritative.
- **CLI.** `task send`/`task new` return target session plus `started`/`queued` and queue
  position. `task view`/status show queued entries. `--stream` follows the request when it
  starts; while queued it reports queued status instead of pretending to stream. Implemented by
  `CLI-001`/`CLI-006` (`done`); evidence `crates/opencode-cli/src/main.rs:2942-2975`, `:3011-3046`.
- **API.** `/session/{id}/prompt` is queue-aware. `prompt_async` is aliased to the canonical queued
  path and executes for real; the old message-append stub is gone
  (`crates/opencode-server/src/routes.rs:4579-4632`).

---

## Decisions (resolved by `GATE-001`)

1. **Endpoint shape:** `/prompt` is queue-aware and returns `started` or `queued`; the stub is deprecated.
2. **`prompt_async` fate:** aliased to the queue-aware path; it never reports `queued` without enqueuing execution.
3. **Abort semantics:** abort cancels the active run and clears any waiting queued prompts (`BUG-057`, complete stop); a separate `POST /session/{id}/prompt/cancel` removes one waiting prompt explicitly.
4. **Cancelled-turn representation:** an explicit cancel removes the queued prompt and its materialized user message; no cancelled turn is retained.
5. **Restart policy:** the queue is in-memory; accepted-but-unstarted messages persist in the transcript and are never auto-executed or silently deleted. No resume in V1.
6. **Queue bound and overflow:** per-session default 32 with an explicit `queue is full` rejection.
7. **TUI queued-message rendering:** pending queued messages show an orange left strip (the
   standard build indicator orange) flush against the transcript frame and the
   acknowledgement footer, plus explicit cancel; queued messages keep their natural transcript
   position below the live assistant turn (including its thinking block) and are distinguished
   by the strip/footer, not by reordering (updated 2026-12-02 from the 2026-11-11 "above the
   live assistant turn" reorder, which put a queued prompt above the thinking block; vanilla
   renders queued messages in place). Since 2026-11-30 (`FEAT-083`) queued and
   previously-queued prompts also carry an acknowledgement footer (`✓ acknowledged · will be
   considered` while queued, `✓ acknowledged · now being considered` once a run consumes it);
   ordinary prompts sent from idle are unchanged. The separate `QUEUED` badge was removed on
   2026-12-07 (`BUG-080`); the acknowledgement footer is the pending indicator.
8. **`--stream` while queued:** return queued immediately (session, message id, position); `--stream` follows once active. Implemented in `CLI-001` (`done`).
9. **Status vocabulary:** `idle | busy | queued` with position/depth; `retry` retained.

---

## Relationship To Other Artifacts

- **Board items (queuing-related):**
  - `GATE-001` Gate: prompt queuing and queue display must match vanilla OpenCode exactly
    (primary and sole owner; `done` - implemented the per-session queue and the vanilla `QUEUED` badge).
  - `CLI-007` Add default task target selection for CLI sends (routing into the queue; `done` 2026-09-23,
    PR #37; the target input consumed by `CLI-001`).
  - `CLI-001` Copy Cline-style CLI task send conventions (`done` 2026-09-23; PR #80, post-merge fix
    `BUG-036` PR #82; canonical CLI task send surface).
  - `CLI-006` Add CLI status visibility for tasks and background sessions (`done` 2026-09-23; PR #81,
    post-merge fix `BUG-036` PR #82; surfaces queued state).
  - `CLI-008` Queue CLI task sends while TUI session is open (archived 2026-09-21; queue delivered by `GATE-001`).
  - `FEAT-007` Add advanced coding-session polling (waiting on session state; related but distinct)
  - `FEAT-036` Persist and recall typed input-box messages (hold; local drafts, not a queue)
- **Handoffs:** `handoffs/archive/2026-09-21-session-prompt-queue-gate-handoff.md` (`H-004`, closed and
  archived 2026-09-22; satisfied by `GATE-001`). The reactivated `CLI-001`/`CLI-006` were delivered by
  `H-006` (`handoffs/archive/2026-09-22-cli-task-surface-and-status-handoff.md`, `complete`); its
  deferred CLI dependents (`CLI-002`, `CLI-009`, `CLI-010`) have no follow-up handoff yet
  (`CLI-005` was resolved no-go on 2026-09-26 and needs no implementation handoff).
  `handoffs/archive/2026-09-16-cli-task-targeting-handoff.md` (`H-003`) is superseded and folded into
  `H-004` (2026-09-22).
- **Canonical behavior doc:** `wiki/cli-surface.md` (current + target CLI task and TUI lifecycle behavior).
- **Existing invariants:** `invariants/cli-task-targeting.md` (targeting rules; its enqueue
  rule references this doc), `invariants/coding-session-behavior.md` (canonical session path),
  `invariants/runtime-lifecycle.md` (no lifecycle changes).
- **Index:** listed in `invariants/README.md`.
