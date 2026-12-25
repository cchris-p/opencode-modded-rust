---
id: "BUG-078"
title: "Queued prompt sent while the agent is thinking renders above the thinking block"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/message-queuing.md"
status: "done"
created: "2026-12-02"
updated: "2026-12-24"
---

# Queued prompt sent while the agent is thinking renders above the thinking block

## Intake

- Source: owner report (2026-12-02).
- Severity: `P3` (presentation/ordering only; no data or execution loss).
- Product: `opencode-modded-rust` (TUI queued-message rendering).
- Related: `FEAT-083` (queued-prompt acknowledgement footer), `BUG-073` (queued prompts were
  reordered above the live turn), `GATE-001` (queue contract and vanilla `QUEUED` badge).

## Summary

While the agent is thinking (a live assistant message with a `Reasoning` part), a prompt the user
submits during that turn is rendered **above** the thinking block. The owner expects the queued
message to appear **below** the thinking block, still carrying the `QUEUED` badge, until the run
consumes it.

The TUI currently reorders pending queued user messages ahead of the live assistant turn
(`render_order`). Because the thinking block is the first part of that live assistant message, the
queued prompt lands above the thinking block.

## Reproduction

1. Start a turn that produces a reasoning/thinking block.
2. While the assistant is thinking, submit a second prompt from the TUI.
3. Observed: the queued prompt renders above the thinking block.
4. Expected: the queued prompt renders below the thinking block (natural transcript position) with
   the `QUEUED` badge and the `FEAT-083` acknowledgement footer, until the run consumes it.

## Root Cause

`crates/opencode-tui/src/components/session.rs` `render_order` lifts every pending queued user
message out of transcript order and places it before the last assistant message (the live turn),
then renders that live assistant message last. This was introduced by `BUG-073` to keep a queued
prompt from looking ingested. Since then the server exposes an explicit `queued` marker and the TUI
renders the `QUEUED` badge and `FEAT-083` footer from it, so the reorder is no longer needed to
disambiguate the pending state.

The frozen vanilla reference does **not** reorder queued messages: it computes `queued` per message
index (`packages/tui/src/routes/session/index.tsx`, `queued = pending !== undefined && index >
pending`) and renders the badge in the message's natural transcript position. The Rust reorder is a
deviation.

## Fix

- `render_order` preserves natural transcript order for every message (queued and ingested alike).
  Queued messages therefore render below the live assistant turn, including its thinking block, and
  are still visually distinct because the explicit `queued` marker drives the `QUEUED` badge and the
  `FEAT-083` acknowledgement footer.
- Call sites drop the now-unused `pending_assistant_idx` argument; the badge boundary still uses it.
- Update the ordering tests to assert queued rows render **below** the live assistant text and add a
  regression test with a live `Reasoning` part asserting the thinking block renders above the queued
  prompt.
- Update `invariants/message-queuing.md` invariant 7 and decision 7 to record natural transcript
  order instead of the `BUG-073` above-live-turn reorder.

## Verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib components::session`
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui`
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-tui --all-targets`
- Regression tests:
  - `queued_messages_render_below_the_live_assistant_turn`
  - `queued_message_stays_below_a_finalized_tool_call_turn`
  - `queued_message_renders_below_a_live_thinking_block`

## Implementation - 2026-12-02

`crates/opencode-tui/src/components/session.rs`:

- `render_order` now returns natural transcript order. The `BUG-073` lift that moved queued
  user messages ahead of the last assistant message (and therefore ahead of its thinking block)
  is removed. Queued messages stay below the live assistant turn and are still identified by the
  explicit `queued` marker, which drives the `QUEUED` badge and the `FEAT-083` footer.
- Both call sites (`render_messages` and `message_first_line`) use the new signature.
- Tests flipped from "above" to "below" and a new regression test renders a live `Reasoning`
  part and asserts the thinking text row precedes the queued prompt row while the `QUEUED` badge
  remains.

`invariants/message-queuing.md`:

- Invariant 7 and decision 7 now record natural transcript order (queued below the live
  assistant turn, including its thinking block) instead of the above-live-turn reorder, and note
  the alignment with vanilla's in-place queued rendering.

## Verification - 2026-12-02 (agent-run)

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib components::session`:
  **63 passed, 0 failed** (includes the three ordering tests above).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib`: **257 passed, 0 failed**.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui`: **pass**.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-tui --all-targets`: pass; only
  pre-existing warnings, none from `components/session.rs`.

## QA (owner, pending)

- Visual check: start a turn that shows a thinking block, queue a prompt while it thinks, and
  confirm the queued prompt renders below the thinking block with the `QUEUED` badge and the
  acknowledgement footer until the run consumes it.

## QA pass (2026-12-24) — PASSED

- Owner live QA confirmed queued-message rendering/order works correctly.
- Automated: `cargo test -p opencode-tui --lib queued` passed (12/12),
  including `queued_message_renders_below_a_live_thinking_block`,
  `queued_messages_render_below_the_live_assistant_turn`, and
  `queued_message_stays_below_a_finalized_tool_call_turn`.
- Queue/lifecycle integration: `scripts/qa/ort-qa.sh interrupt-queue` and
  `scripts/qa/ort-qa.sh tui-interrupt-queue` passed; server queue tests passed
  (21/21).
- Accepted as done.
