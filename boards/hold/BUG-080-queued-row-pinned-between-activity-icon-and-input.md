---
id: "BUG-080"
title: "Queued prompt rows are pinned between the activity indicator and the input box"
priority: "P3"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "hold"
created: "2026-12-04"
---

# Queued prompt rows are pinned between the activity indicator and the input box

## Intake

- Source: owner report (2026-12-04): the queued row "appears between build icon and input
  text prompt ... to me this is ugly ... I want a card dedicated for better placement."
- Severity: `P3` (cosmetic/presentation only; no data or execution loss).
- Product: `opencode-modded-rust` (TUI transcript/queued rendering).
- Related: `BUG-079` (orphaned marker shows `will be considered` forever - the correctness
  bug; this card is only about **where** the row is drawn), `BUG-078` (queued row rendered
  above the thinking block), `BUG-073`/`BUG-054` (queued presentation and stability),
  `FEAT-083` (acknowledgement footer), `GATE-001` (queue contract).

## Summary

A queued user prompt is not drawn in its natural position in the transcript. It is hoisted
to the end of the conversation on every snapshot merge, so it renders immediately above the
prompt input - in practice sandwiched between the transcript's activity/spinner
("build") indicator and the input text box. The owner finds the placement ugly and wants a
dedicated card to decide better placement.

This is intentionally separated from `BUG-079`. That bug is about a marker that never clears
(`will be considered` forever). This card assumes the marker lifecycle is correct and asks
only where a legitimately-waiting prompt should be drawn.

## Observed placement

- The queued row appears at the bottom of the transcript, directly above the input box,
  after the activity/spinner line, rather than at the point in the conversation where the
  user submitted it.
- Because the row is re-appended on each merge, it can jump/pin as run progress streams in.

## Why It Happens

- `merge_session_snapshot` pulls every `queued_pending` message out of the existing
  transcript and re-appends it after run progress (`crates/opencode-server/src/routes.rs`,
  `merge_session_snapshot` queued-hoist block). This guarantees the queued row stays at the
  end, adjacent to the live turn, instead of at its submission point.
- The footer/badge is rendered by the message itself
  (`crates/opencode-tui/src/components/session_message.rs:71-99`), so wherever the message is
  ordered, the `QUEUED` badge and `will be considered` footer follow it.
- The prompt widget draws input, continuation/agent row, spinner ("build") icon, and status
  line in that vertical order (`crates/opencode-tui/src/components/prompt.rs:443-490`); the
  hoisted transcript row lands just above that stack.

## Desired Behavior (decision needed)

Pick and record one placement contract before implementation:

1. **In place.** Render a queued prompt at its true chronological position in the transcript
   (vanilla-like), with the `QUEUED` badge/footer marking it pending. No hoisting.
2. **Dedicated queue region.** Keep queued prompts out of the transcript and draw them in a
   clearly separated "up next" area (e.g. immediately above the prompt block with its own
   border/label), never interleaved with the activity indicator.
3. **Hybrid.** In-place row in the transcript plus a compact count/summary near the input.

Whichever is chosen must keep the badge/footer contract (`GATE-001`, `FEAT-083`) and must not
regress the `BUG-078` ordering fix.

## Non-goals

- Fixing the orphaned-marker correctness bug (that is `BUG-079`).
- Mid-turn steer injection or durable resume.
- Redesigning the `QUEUED` badge text/colors.

## Done When

- A placement contract is recorded here.
- The queued row no longer sits between the activity indicator and the input by accident; it
  is either in its transcript position or in an explicitly separated queue region.
- Snapshot merges do not reorder a stable queued row (no jump/pin), consistent with
  `BUG-054`/`BUG-078`.
- Existing queued footer/order tests still pass, plus a new placement test.

## Notes

- Created 2026-12-04 from the owner report. Deferred: the owner said "we deal with it for
  now"; this is documentation of an important but non-blocking detail.
- `BUG-079` should be fixed first; a stable marker lifecycle makes the placement decision
  simpler because the row will no longer linger indefinitely.

## Scope / Status (2026-12-04)

- This card is **presentation only**: where the queued row is drawn and how it looks. It is
  **on hold** (`boards/hold/`) and explicitly out of scope for `BUG-079`.
- The owner has stated no styling/formatting change is requested now. Do not fold any
  placement, badge, footer, or styling change into the `BUG-079` state-handling fix.
- Resume this card only after `BUG-079` (state correctness) is done and the owner asks for
  a placement decision.
