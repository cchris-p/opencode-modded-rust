---
id: "FEAT-083"
title: "Acknowledge queued prompts so ingestion into the running agent is unambiguous"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "invariants/message-queuing.md"
status: "done"
created: "2026-11-30"
updated: "2026-12-24"
---

# Acknowledge queued prompts so ingestion into the running agent is unambiguous

## Summary

While a task is running, a prompt submitted from the TUI is accepted into the per-session queue and
only rendered with a `QUEUED` badge. The user had no positive signal that the queued prompt had been
reliably ingested by the agent and would be considered, so it was ambiguous whether the message was
sent later, dropped, or already in play.

This adds an acknowledgement footer directly below queued user messages:

- While still queued: `QUEUED` badge plus `✓ acknowledged · will be considered`.
- Once a run consumes the prompt: `✓ acknowledged · now being considered`.

Only queued (and previously queued) messages get the footer; normal prompts sent from idle are
unchanged. Because the server already exposes an explicit `queued` marker, queued and normal
messages are distinguishable and no indicator is shown for ordinary prompts.

## Intake

- Source: owner report / UX debugging request (2026-11-30).
- Severity: `P3` (cosmetic/observability; no data or execution loss).
- Product: `opencode-modded-rust` (TUI queued-message rendering).
- Related: `BUG-073` (queued prompts render above the live turn), `BUG-054` (queued row jitter),
  `GATE-001` (queue contract / `QUEUED` badge).

## Reproduction

1. Start a turn that runs for a while (e.g. a multi-step task).
2. While it runs, submit a second prompt from the TUI.
3. Before: the message showed only `QUEUED`; there was no confirmation it had been ingested or was
   going to be considered, so the user could not tell whether it was "sent later".
4. After: the message shows the acknowledgement footer while queued and again (as "now being
   considered") once the run consumes it.

## Root Cause

- The server already carries an explicit `queued` marker on user messages and clears it when a run
  consumes the prompt (`crates/opencode-server/src/routes.rs`, `is_queued_pending`), and the TUI
  mapped it into `Message::queued`.
- The TUI only used that flag for ordering and the `QUEUED` badge. It discarded the transition from
  queued to consumed, so there was no way to show "ingested / being considered" after the fact.

## Fix

- `Message` gains `acknowledged: bool` (`crates/opencode-tui/src/context/session_context.rs`).
  `SessionContext::set_messages` derives it across snapshots: a message observed `queued` and now
  un-queued becomes acknowledged, stays sticky for the in-memory session, and an optimistic
  `local_user_*` queued message whose server id differs is reconciled by content when the run
  consumed it before the first sync.
- `render_user_message_with_code` takes the flag and renders the footer
  (`crates/opencode-tui/src/components/session_message.rs`): queued messages append
  `✓ acknowledged · will be considered`; ingested queued messages replace the timestamp row with
  `✓ acknowledged · now being considered`. Normal prompts are unchanged.
- `session.rs` passes `msg.acknowledged` and includes it in the render signature so the footer
  repaints when the transition happens.
- `invariants/message-queuing.md` decision 7 updated to record the acknowledgement footer.

## Verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui`: **pass**.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib`: **249 passed, 0 failed**.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-tui --all-targets`: no new warnings from
  these files (remaining warnings are pre-existing).
- New tests:
  - `session_message::tests::queued_message_shows_acknowledgement_footer`
  - `session_message::tests::ingested_message_shows_now_being_considered_footer`
  - `session_context::tests::queued_snapshot_then_ingest_marks_acknowledged`
  - `session_context::tests::normal_prompt_is_not_acknowledged`
  - `session_context::tests::optimistic_queued_prompt_reconciled_by_content`

## QA (owner, pending)

- TUI visual check: send a prompt during a running turn and confirm the queued footer, then confirm
  it flips to "now being considered" when the run picks it up. Card remains in `qa` until owner
  confirms.

## QA pass (2026-12-24) — PASSED

- Owner live QA confirmed the queued-prompt acknowledgement indicator and
  ingestion transition work correctly.
- Automated: `cargo test -p opencode-tui --lib queued` passed (12/12),
  including `queued_message_shows_acknowledgement_footer`,
  `queued_snapshot_then_ingest_marks_acknowledged`,
  `optimistic_queued_prompt_reconciled_by_content`, and
  `normal_prompt_is_not_acknowledged`.
- Integrated queue checks `scripts/qa/ort-qa.sh interrupt-queue` and
  `scripts/qa/ort-qa.sh tui-interrupt-queue` passed.
- Accepted as done.
