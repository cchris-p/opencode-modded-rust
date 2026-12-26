---
id: "BUG-134"
title: "Session compacted header shows a disclosure arrow but is not expandable"
priority: "P3"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-25"
updated: "2026-12-25"
---

# `▸ Session compacted` implies an expandable block but has no expand/collapse behavior

## Summary

After a manual `/compact`, the transcript renders a `▸ Session compacted` header.
The `▸` marker reads as a disclosure/dropdown control, so the user expects
clicking it to expand and reveal the compacted content. It is inert: no toggle
hit target is registered for the compaction part, so clicking the header falls
through to the normal message-click path (Message Actions) and nothing expands
or collapses.

## Reported behavior

- Run `/compact` in a session.
- The transcript shows `▸ Session compacted` next to the compaction marker.
- Clicking the arrow/header does not expand anything, and there is no visible
  state change.

## Evidence

- `crates/opencode-tui/src/components/session.rs:2028-2081` renders the
  compaction part as a static header: `Span::styled("▸ ", ...)` followed by bold
  `"Session compacted"`, then the summary text (if non-empty) rendered inline.
- The same file only registers toggle hit targets for reasoning blocks
  (`ThinkingToggleHit`), concealed code blocks (`ThinkingCodeToggleHit`), and
  tool runs (`ToolToggleHit`). The compaction render path registers none of them.
- `crates/opencode-tui/src/components/session.rs:1040-1095` handles a transcript
  click by checking only `tool_toggle_hits`, `thinking_code_toggle_hits`, and
  `thinking_toggle_hits`; otherwise it records a message click for Message
  Actions. A click on the compaction header therefore cannot toggle it.
- The `▸` marker is also used for file/image parts, where it is a bullet rather
  than a toggle; on the bold `Session compacted` header it reads as a collapsed
  disclosure arrow.

## What content is (and is not) available

- The UI renders the summary inline whenever it is non-empty, so there is no
  hidden body behind the arrow today.
- The summary is not the compaction request sent to a model.
  `SessionPrompt::compact_history` (`crates/opencode-session/src/prompt.rs:3758-3817`,
  summary built at `:3782`) constructs it locally as
  `Compacted {N} messages. Summary: {first 500 chars of text parts}...`.
- The full compacted history and any summarization prompt are not stored on the
  `Compaction` part (`MessagePart::Compaction { summary }` only;
  `crates/opencode-tui/src/context/session_context.rs:88-94`), so an expander
  could only show this generated summary unless the data model is extended.

## Fix direction

Pick one:

1. Make it a real collapsible block: persist a collapsed/expanded state, use a
   chevron that reflects it (`▾` when open, `▸` when closed), register a toggle
   hit target, and show/hide the summary body. Default to expanded (today's
   behavior) or collapsed; either is fine as long as the glyph and click
   behavior agree.
2. If the block is not meant to be collapsible, remove the disclosure-style `▸`
   and render a non-interactive label (for example a horizontal rule or a plain
   `Session compacted` line) so it does not imply an expand action.

If the intent is to let users inspect the actual compaction input/output, extend
the stored compaction metadata and expose it via the expander; do not imply it
exists with an inert arrow.

## Acceptance criteria

- Clicking the `Session compacted` header (or its chevron) produces a visible
  expand/collapse state change, or the header no longer shows a disclosure arrow.
- The chevron glyph matches the state when a collapsible design is chosen.
- A test covers the chosen interaction: click toggles visibility and re-click
  restores it; no regression to adjacent reasoning/tool toggles.
- An empty-summary compaction (header only) does not show a misleading
  open/closed indicator.

## Verification

- `cargo fmt -p opencode-tui -- --check`
- `cargo check -p opencode-tui`
- `cargo test -p opencode-tui`

## Dev Notes

Confirmed against source on 2026-12-25. Resolved by the BUG-135
implementation: `Session compacted` now renders a real `▸`/`▾` disclosure
with header/footer click targets, and empty summaries render a non-disclosure
bullet instead of a misleading arrow.
Resolved by BUG-135, merged to `development` in PR #320 (`42a42ae`) on
2026-12-25. Awaiting QA on the merged `development` build.

Released in `v0.1.29` (main merge `0abe10a`) and deployed to the fleet on
2026-12-26. QA on the `0.1.29` build.
