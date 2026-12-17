---
id: "BUG-113"
title: "Queued prompts are sent twice instead of once when steered into the running turn"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "done"
created: "2026-12-16"
updated: "2026-12-17"
---

# Queued prompts are sent twice instead of once when steered into the running turn

## Intake

- Source: owner report (2026-12-16): queued messages are sent twice instead of once.
- Severity: `P2` — the queued prompt is duplicated in shared session state and is sent twice to
  the model on later/subsequent turns; a workaround exists (wait for the active turn to finish
  before sending), but queued steering is the default next-opportunity path and produces wrong
  conversation history.
- Product: `opencode-modded-rust` (session runner steering + server queue/snapshot merge).
- Duplicate search: checked all `boards/` lanes for queued/steer/duplicate cards. Related but
  distinct: `BUG-079` (queued marker ownership + steering), `FEAT-083` (ack footer),
  `BUG-078` (queued render order), `GATE-001` (queue contract). No existing card covers
  duplicated prompt text on steering.

## Summary

When a prompt is queued during a running turn, `BUG-079` step-boundary steering pops it from
the per-session queue and appends it to the running turn. The server already materialized the
queued user message into shared session state at accept time, but the active runner holds a
private `Session` clone taken before the queued prompt existed. On steering, the runner calls
`create_user_message` with the materialized message id; because its local clone lacks that
message, it creates a **second** user message with a fresh text part id and then overwrites
its id to the queued message id. When the runner snapshot is merged back into shared state,
both the original accept-time text part and the runner-created text part are kept (parts merge
by part id), so the queued message contains its prompt text twice. `get_text()` concatenates
the parts and provider content joins them with a newline, so the prompt is sent to the model
twice and rendered twice in the transcript.

There is also a duplicated step-boundary handoff block inside the prompt loop (introduced in
the same `BUG-079` commit `c178d23`) that can consume two queued prompts in one step boundary
and should be consolidated while fixing this code path.

## Reproduction

1. Start a multi-step turn (e.g. a tool-calling turn) so the prompt loop runs at least one
   step boundary after the first model step.
2. While that turn is running, queue a second prompt `Q` from the TUI/API.
3. Let the active run reach the step boundary so `take_queued_prompt_for_steering` pops `Q`
   and the prompt loop steers it into the running turn.
4. Observe the session (TUI transcript and persisted/shared session): the queued user message
   body appears twice (`Q\nQ` in provider/TUI content, `QQ` from `SessionMessage::get_text()`),
   and subsequent turns send `Q` twice in the same user message.
5. Unit/regression shape: simulate an active run whose runner session clone does not contain
   the queued message, accept/materialize `Q` in shared state, steer `Q`, apply the runner
   snapshot to shared state, then assert the shared session has one user message with one text
   part containing `Q` exactly once and the next provider request contains `Q` once.

## Impact

- Queued prompts are duplicated in the transcript and sent twice to the provider, consuming
  extra tokens and potentially changing model behavior (the model sees the same instruction
  twice).
- Persisted session state carries the duplicated part.
- Any fix must keep exactly-once acceptance/materialization (`GATE-001` constraint 1) and
  queue ownership (`SM-1`..`SM-8`).

## Evidence / Root Cause (confirmed in code on `development` @ `8f61b93`)

1. **Accept-time materialization.** `accept_prompt_with_parts` adds the user message with a
   stable id and `queued_pending = true` to shared session state
   (`crates/opencode-server/src/routes.rs:3243-3255`).
2. **Runner owns a stale clone.** `run_prompt_turn` clones the shared session and retains only
   the active prompt plus non-queued messages, stripping the newly queued prompt from its
   local clone (`crates/opencode-server/src/routes.rs:4826-4837`). The runner never reloads the
   queued message from shared state.
3. **Steering pops from queue and clears the marker.** `take_queued_prompt_for_steering` pops
   the candidate from `queue.pending`, clears its `queued_pending` marker in shared state, and
   returns `SteerInput { message_id, parts, ... }`
   (`crates/opencode-server/src/routes.rs:3621-3705`; `SteerInput` at
   `crates/opencode-session/src/prompt.rs:224-231`).
4. **Duplicate steering call sites.** The prompt loop calls `queue_handoff` in two nearly
   identical blocks at `crates/opencode-session/src/prompt.rs:1457-1487` and
   `crates/opencode-session/src/prompt.rs:1552-1591`; on a single step boundary both run, so
   up to two queued prompts can be steered per boundary (invariant 14 expects the next queued
   prompt at a boundary).
5. **Second message creation on steer.** Both blocks pass `message_id: Some(steer.message_id)`
   to `create_user_message`. `create_user_message` only reuses an existing message when the
   runner's local `session` already has that id (`crates/opencode-session/src/prompt.rs:495-503`).
   Because the local clone did not contain `Q`, it takes the `None` branch, creates a new user
   message with a fresh text part id via `session.add_user_message`, and then overwrites
   `created.id = input.message_id` (`crates/opencode-session/src/prompt.rs:510-521`).
6. **Snapshot merge unions parts by id.** `merge_message_progress` matches parts by `part.id`
   and appends any unknown part (`crates/opencode-server/src/routes.rs:3766-3791`). Shared `Q`
   has accept-time part `P0`; the runner snapshot's `Q` has part `P1`; merge keeps both.
   `merge_session_snapshot` merges by message id (`routes.rs:3801-3844`), so the result is one
   user message with two duplicate text parts.
7. **Duplication is observable to model and UI.** `SessionMessage::get_text()` concatenates
   parts (`crates/opencode-session/src/message.rs:261-270`);
   `session_parts_to_provider_content` joins parts with `\n`
   (`crates/opencode-server/src/routes.rs:1166-1182`); TUI `map_api_message` joins part text
   with `\n` (`crates/opencode-tui/src/app/app.rs:6092-6111`).

## Required Changes

1. **Steer must consume the canonical materialized message.** Ensure the runner reuses the
   exact accept-time message and part ids from shared state when steering a queued prompt
   (e.g. include the materialized message/parts in `SteerInput` or load the canonical message
   from shared state and append it to the runner session before `create_user_message`). Do not
   create a second user message with new part ids for a steered prompt.
2. **Keep non-text parts exactly once.** Resolved file/agent/subtask parts applied at steer
   time must be appended once to the canonical message; no duplicate text or file parts may
   result.
3. **Consolidate the duplicated handoff block.** One step boundary steers at most the next
   compatible queued prompt in FIFO order; remove the second duplicate call site (or extract a
   single helper called once per boundary) without changing the `BUG-079` boundary semantics.
4. **Guard the merge path.** If snapshot merge can still see a runner-created message with the
   same id as an accept-time materialized message, it must not duplicate identical parts;
   regression tests must prove exactly-once text in shared state after steer + snapshot merge.
5. **Preserve queue ownership invariants.** `queued_pending` marker ownership (`SM-1`..`SM-8`),
   FIFO order, `BUG-057` complete-stop behavior, and `GATE-001` exactly-once acceptance must
   remain intact for both steered and non-steered (drain) queued prompts.

## Scope

- In scope: `crates/opencode-session/src/prompt.rs` steering/`create_user_message` path and
  duplicate handoff block; `SteerInput`/handoff payload; `crates/opencode-server/src/routes.rs`
  `take_queued_prompt_for_steering`, `run_prompt_turn` queued-message ownership, and snapshot
  merge dedupe if required; targeted tests.
- Non-goals: redesigning the queue (FIFO/drained at turn end), `BUG-057` abort semantics,
  `FEAT-083` acknowledgement UI, `BUG-078` render ordering, restart reconciliation, or broad
  snapshot-merge changes unrelated to queued message materialization.

## Acceptance Criteria

- Steering a queued prompt produces exactly one user message in shared and runner state with
  the accept-time `message_id` and exactly one copy of the prompt text (single text part per
  original text; `get_text()` equals the prompt once).
- A subsequent provider request after steering contains the queued prompt text exactly once.
- Applying a steered runner snapshot to shared session state does not duplicate parts.
- Each step boundary consumes at most the next compatible queued prompt (single handoff call
  site; no second prompt consumed at the same boundary).
- Existing queue tests (`opencode-session` step-boundary steering /
  `create_user_message_reuses_materialized_message_exactly_once` and
  `opencode-server` `session_queue_tests`, including started/queued FIFO, cancel, abort,
  snapshot preservation) continue to pass.

## Verification

- Add a regression test that exercises: active runner session snapshot without `Q` ->
  materialize/accept `Q` in shared state -> steer `Q` -> merge runner snapshot into shared
  state -> assert one user message `Q`, one text part, prompt text once; and assert the next
  chat request contains `Q` once.
- Add/extend a `opencode-session` test for steering with a canonical materialized message to
  prove no new text part id is created.
- Add/extend a test asserting one queued prompt is consumed per step boundary when two are
  queued (after removing the duplicate block).
- Run `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session` and
  `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-server`; run `cargo clippy` on touched
  crates and `cargo fmt --all --check`.
- Live QA: queue a prompt during a tool-calling turn and confirm the transcript shows the
  queued message once and the model is asked it once (no doubled text).

## Related Items

- `BUG-079` — ownership-accurate queued markers + step-boundary steering (introduced the
  duplicated handoff blocks and this duplicate-materialization path).
- `GATE-001` — prompt queue gate; constraint 1 requires exactly one user message per accepted
  prompt.
- `FEAT-083` — queued prompt acknowledgement footer.
- `BUG-078` — queued prompt render order.
- `invariants/message-queuing.md` — queue/ownership invariants (SM-1..SM-8, item 14).

## Dev Notes (2026-12-16, implementation)

Root cause fixed at the ownership boundary: the server now hands the runner the canonical
accept-time materialized message when steering, and the runner adopts it (same message id and
part ids) before `create_user_message` runs.

- `crates/opencode-server/src/routes.rs`:
  - `take_queued_prompt_for_steering` clears the queued marker and clones the canonical shared
    user message into `SteerInput.materialized` in the same lock transition that pops the queue
    entry. If the canonical message is absent it returns `None` without popping.
  - Added end-to-end regression test `steered_queued_prompt_is_materialized_once_and_sent_once`
    (gated first tool-call step -> queued prompt steered -> asserts one user message, one text
    part, exact text once, and prompt text once in the steered provider request).
  - Strengthened `pop_for_steering_clears_marker_and_removes_queue_entry` to assert the
    canonical message id/text/part id and cleared marker.
- `crates/opencode-session/src/prompt.rs`:
  - `SteerInput` carries the canonical materialized `SessionMessage`.
  - Extracted `SessionPrompt::steer_queued_prompt` and removed the duplicated second
    step-boundary handoff block (one boundary now consumes at most the next queued prompt).
  - The helper adopts the canonical message into the runner's stale session clone when absent,
    so `create_user_message` takes the existing-message branch and never creates a duplicate
    text part.
  - Strengthened `step_boundary_handoff_steers_queued_prompt_into_running_turn` (exact text,
    single text part, preserved materialized part id) and added
    `step_boundary_steers_at_most_one_queued_prompt_per_boundary` (handoff called once at a
    boundary; second queued prompt stays unsteered for the next boundary).

Verification:

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-server --lib`: **103 passed, 0 failed**.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session --lib step_boundary`: **2 passed**.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session --lib`: 194 passed, 2 failed —
  both are the pre-existing environmental `/private/var` path failures in
  `instruction::tests::test_find_up_walks_parents` and
  `instruction::tests::test_find_up_stops_at_stop_dir` (noted earlier in `GATE-001`).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-session -p opencode-server --all-targets`:
  compiles clean; only pre-existing warnings remain.
- `cargo fmt --all` applied.


## Merge Closeout (2026-12-16)

- PR #287 (`bug/BUG-113-queued-prompts-sent-twice-on-steer`) merged into `development`
  at merge commit `3ff2215`.
- Local verification passed before merge (server 103/103 tests including the new steer+merge
  regression test; steering unit tests 2/2; clippy clean for touched crates).
- Card remains in `qa` pending owner QA on the merged `development` build: queue a prompt during
  a tool-calling turn and confirm it renders once and is sent to the model once.

## QA Pass — 2026-12-17 (live merged-development)

- Built `opencode-modded-rust 0.1.21` from `development` at `221a799`
  (`target/debug/opencode-modded-rust`) and ran an isolated live QA scenario with
  the deterministic mock provider (`permission_call` scenario -> tool-calling
  turn) and the real server HTTP path:
  - first prompt started a turn and produced a pending permission ask
    `perm_ca2df1b0b53d429bb6aaacf40428ec14` (session
    `ses_faf72661b7224c389994f2dea0ec79ab`);
  - while that tool-calling turn was active, a second prompt (`QA113 queued
    steer marker unique-7f3a`) was accepted as `status=queued` (`position=1`,
    `depth=1`, message `msg_64b646ee-c211-4fbe-9039-7bf0f30e5ae9`);
  - replying `once` to the permission resumed the tool and steered the queued
    prompt at the step boundary; turn drained to idle.
- Transcript assertion: `users=2`, `matched_marker_messages=1`, queued message id
  matches the accept-time id, `text_parts=1`, marker occurrences in message = 1,
  `queued_pending` marker cleared.
- Provider assertion (mock request log): `conversation_requests=2`,
  `marker_occurrences_per_request=[0, 1]`, **total marker occurrences = 1** —
  the model was asked the queued prompt exactly once.
- Result: PASS. This plus the merged unit/integration regression tests closes the
  card; promotion `qa -> done` recorded 2026-12-17.