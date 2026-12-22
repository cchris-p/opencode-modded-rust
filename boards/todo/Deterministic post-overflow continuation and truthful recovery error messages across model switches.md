---
id: "BUG-127"
title: "Deterministic post-overflow continuation and truthful recovery error messages across model switches"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "todo"
created: "2026-12-21"
updated: "2026-12-21"
---

# Deterministic post-overflow continuation and truthful recovery errors

## Intake

- Investigation: `BUG-125` (session `ses_9daeadc8d3544a90ba2299706a680b54`).
- Owner requirement: when the driver model stops or switches, the new active
  model (deepseek-flash or any other) must always be able to finish the task;
  the observed next-prompt recovery must not depend on accidental message
  ordering, and the overflow error must tell the truth about recovery.
- Product: `opencode-modded-rust` (prompt loop, session sync/persistence, TUI/
  CLI error surfacing).

## Evidence

- `compact_history` inserts the marker before the newest `User` message
  (`crates/opencode-session/src/prompt.rs:3800-3852`) so the same-turn retry
  retains the overflowing current-turn tail (root cause handled in `BUG-114`).
- After the run ended, `merge_session_snapshot`
  (`crates/opencode-server/src/routes.rs:4435-4512`) appended the unseen
  compaction message at the end of the shared session, and persistence orders
  messages by `created_at ASC, id ASC`
  (`crates/opencode-storage/src/repository.rs:852-863`). The marker therefore
  ended up after the 2.95 MB tool result; the next prompt's
  `filter_compacted_messages` (`prompt.rs:3242-3252`) dropped the tail and
  succeeded at 22,584 prompt tokens. This was accidental, not an enforced
  contract.
- Error text currently says `Context overflow persisted after compaction;
  start a new session` (`prompt.rs:1716-1718`) and `...no older messages could
  be compacted; start a new session` (`prompt.rs:1709-1711`), the first of
  which is misleading when the session can continue on the next prompt.
- Model switching shares session history; only the active model's declared
  window is resolved by `resolve_model_limits` (`prompt.rs:3293-3329`). The
  error was deepseek's own limit, not a model-isolated qwen error.

## Scope

1. **Deterministic compaction-marker ordering.**
   - Choose and document one ordering rule for the compaction marker relative
     to the pending user prompt and current-turn tail.
   - Make in-memory `compact_history`, `filter_compacted_messages`, shared
     `merge_session_snapshot`, and storage load/sync agree; the marker must not
     depend on append-by-new-ID or timestamps to land correctly.
   - Preserve newest user prompt, message ordering, and paired
     tool-call/tool-result provider validity across merge/persistence/reload.
2. **Guaranteed post-overflow continuation.**
   - After a terminal overflow (even when the same-turn retry cannot shrink
     enough), the next prompt on the same session must start from compacted
     history without the oversized failed-turn tail and succeed on the active
     model, including after a provider/model switch.
   - `BUG-114` supplies the compaction/tail-pruning kernel; this card owns the
     recovery contract across snapshot merge, persistence, reload, next-prompt
     filtering, and model switching.
   - Do not rely on the 500-char compaction summary or transcript as durable
     wrap-up state: document/ensure handoff data is on disk
     (boards/handoffs) when continuing after compaction.
3. **Truthful, actionable error UX.**
   - Distinguish (a) reactive overflow recovered after compaction (log/notice,
     not fatal), (b) overflow persisted after retry with a recoverable next
     prompt, and (c) genuinely unrecoverable no-prior-history overflow.
   - Include active provider/model, declared limits, approximate request size,
     what compaction did (messages dropped / tail dropped or retained), and the
     real recovery action (e.g. send a short follow-up like `continue`) rather
     than blindly saying "start a new session".
   - Surface structured error kinds so TUI/CLI can render recovery without
     parsing the provider JSON; preserve the original provider error details.
   - For blocked/omitted oversized tool output, coordinate with `BUG-126` so
     the notice says what was omitted and what alternative to use.
4. **Model-switch semantics.**
   - Verify and document that switching models keeps the same session history
     and per-active-model limits; switching must not break resumability or
     require context isolation.

## Dependencies / ordering

- Requires `BUG-114` compaction kernel fixes (implement `BUG-114` first).
- Coordinates with `BUG-126` (tool-result bounds/notices); can implement
  before or after `BUG-126`, but keep `prompt.rs` changes sequential or
  owner-disjoint across worktrees.

## Acceptance criteria

- [ ] ~~Unit/integration test: a provider overflow triggers reactive compaction;
      retry shrinks the request and succeeds when enough tail is droppable.~~
      Superseded by BUG-128: automatic compaction is forbidden; overflow must end
      with an actionable terminal error (`/compact` or new session) and no history
      mutation.
- [ ] Test: when a turn still ends with the overflow error, the next prompt on
      the same session succeeds from compacted history with a small token
      count and without the oversized failed-turn tail.
- [ ] Test: model A produces an oversized tool result/overflow, then the owner
      switches to model B on the same session; a wrap-up prompt writes the
      board/handoff update successfully.
- [ ] Compaction marker survives `merge_session_snapshot` and a DB
      reload/sync round trip in the correct order; no accidental
      append/timestamp dependency.
- [ ] Tool-call/tool-result pairing remains provider-valid after compaction,
      failed-turn drop, merge, and reload.
- [ ] Terminal overflow error text is accurate and actionable; no misleading
      "start a new session" when a follow-up prompt can resume.
- [ ] Tests cover both error branches and model-switch recovery.

## Related

- Investigation: `BUG-125`
- Compaction kernel: `BUG-114`
- Bounded binary/tool results + notices: `BUG-126`
- Reactive overflow recognition: `BUG-076`
- Handoff: `H-034`

## BUG-128 reconciliation (2026-12-22)

Compaction is exclusively user-initiated via `/compact`; automatic compaction is
forbidden for any reason (BUG-128, owner invariant). This supersedes the automatic
compaction/retry assumptions in Scope items 1-3 and the first acceptance criterion:
- A provider overflow must NOT trigger reactive compaction, mutate history, insert a
  compaction marker, or retry automatically. It must return a clear terminal overflow
  error telling the user to run `/compact` or start a new session, preserving the
  original provider error detail.
- Deterministic marker ordering remains relevant only for manual `/compact`
  (`compact_session_history`); there is no automatic marker creation to order.
- The truthful recovery-error work remains, but the recovery action is manual
  `/compact` (or a new session), not automatic compaction.
- Model-switch semantics and persistence/reload marker ordering for manual
  compaction remain valid.
