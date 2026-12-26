---
id: "BUG-135"
title: "Compaction leaks synthetic ScopeMux reminders and hides the full injected context"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-25"
updated: "2026-12-25"
---

# Compaction hides the injected context and leaks synthetic ScopeMux reminders

## Summary

The manual `/compact` marker currently shows a single 500-character,
locally-concatenated snippet. That snippet is not a useful description of what
the next model will receive: it is polluted by synthetic ScopeMux retrieval
reminders and it cuts off before any real summary can form.

Conversely, the user cannot inspect the actual compaction injection (the text
that replaces the dropped history), cannot see the post-compaction context
size, and cannot tell what survived. This card covers both the content leak and
the missing visibility.

## Locked requirements (2026-12-25)

1. **No ScopeMux output on compact.** The compact view must not display
   ScopeMux retrieval reminders, `<system-reminder>` markup, or any other
   synthetic context. This applies to the collapsed header, the brief summary,
   and the expanded injection view.
2. **Show the full injected compaction content.** Do not truncate the displayed
   summary to 500 characters. The text shown must be exactly what is injected
   into the model as the compaction payload, behind an expand/collapse
   affordance.
3. **Show the post-compaction context numbers.** For that session, show the
   token count the next model request will work with (summary + retained
   messages + pending prompt) and the selected model's context window/percent.
   Label it as an estimate when exact provider usage is not available.
4. **Show a brief summary of what is included.** More than one sentence: for
   example, how many messages were compacted, that the compaction summary is
   retained, whether the pending user prompt is retained, and how many
   current-turn messages/tool results survive. The brief summary must also be
   ScopeMux-free.
5. **Collapsible for UX.** Keep the metadata/brief summary visible by default;
   put the full injection behind an expand/collapse control. The disclosure
   affordance and state must agree with the click behavior (see related
   `BUG-134`).

## Evidence of the current defect

- Summary generation concatenates every `PartType::Text` before the newest user
  prompt and truncates the result to 500 chars
  (`crates/opencode-session/src/prompt.rs:3772-3789`). The match uses `..` and
  therefore ignores the `synthetic` and `ignored` flags.
- ScopeMux retrieval context is injected as a synthetic `<system-reminder>` on
  the user message (`crates/opencode-session/src/retrieval.rs:182-252`, via
  `push_synthetic_reminder` at `crates/opencode-session/src/prompt.rs:4368-4378`,
  which sets `synthetic: Some(true)`).
- Synthetic parts are deliberately hidden from the transcript
  (`crates/opencode-tui/src/app/app.rs:6638-6647`;
  `crates/opencode-tui/src/components/session_message.rs:493-501`). The
  compaction summary is a single visible text blob, so the reminder text
  escapes that filtering.
- The summary is injected into the model verbatim as assistant text
  (`crates/opencode-session/src/prompt.rs:3030-3036`), so the displayed text is
  the actual payload, not a paraphrase.
- The 500-character cap plus the ScopeMux reminder is why a short first prompt
  produces a topic sentence followed by internal reminder text that cuts off.
- Token/context helpers already exist: `CompactionEngine::estimate_tokens`
  (`crates/opencode-session/src/compaction.rs:232-235`),
  `model_context_limit` and `context_usage`
  (`crates/opencode-tui/src/components/context_usage.rs:53-88`). The current
  footer usage is derived from the last assistant message, which is stale
  immediately after compaction and does not describe the compacted input.

## Repair / implementation direction

- Filter `synthetic == Some(true)` and `ignored == Some(true)` when collecting
  summary text; strip or skip legacy `<system-reminder>...</system-reminder>`
  blocks as a fallback.
- Stop capping the summary at 500 chars. Build a real continuation summary
  from user/assistant text (or wire the existing model-generated engine at
  `crates/opencode-session/src/compaction.rs:237-266` / `run_compaction` at
  `:904` if that becomes the intended design). The exact text that
  `parts_to_content` will inject must be the text shown in the expanded view.
- In the compact block, render:
  - a metadata line: estimated post-compaction tokens / model context window
    (and percent), clearly marked approximate;
  - a brief included-content summary (messages compacted, pending prompt kept,
    retained tail count);
  - a collapsed-by-default expander that reveals the full injected text.
- Reuse or align with the `BUG-134` collapsible-disclosure implementation so
  the chevron and click behavior match.
- ScopeMux reminders must be removed at summary-build time, not merely hidden
  at render time, so they can never re-enter the payload or the brief summary.
- The full injection view should not expose system-prompt/tool-schema
  internals; scope it to the compaction payload plus retained conversation
  context for this session.

## Acceptance criteria

- A compacted session containing a ScopeMux reminder shows no `ScopeMux`,
  `scope` heading, or `<system-reminder>` text anywhere in the compact block,
  collapsed or expanded.
- The expanded view shows the full compaction text that will be injected, not a
  500-character truncation.
- The compact block shows an estimated post-compaction token count and the
  model context window/percent for the session.
- The block shows a multi-part included-content summary (messages compacted,
  pending prompt retained, retained current-turn tail).
- The full injection is collapsible; the chevron and click behavior agree.
- Regression test: user prompt + synthetic ScopeMux reminder + assistant reply
  → compact → summary contains no ScopeMux/system-reminder text and the full
  injected text is available unchanged.
- Existing compaction tests still pass, including pending-prompt preservation
  and current-turn tail trimming.

## Verification

- `cargo fmt -p opencode-session -p opencode-tui -- --check`
- `cargo check -p opencode-session -p opencode-tui`
- `cargo test -p opencode-session -p opencode-tui`

## Dev Notes

Implemented on 2026-12-25.

- `crates/opencode-session/src/prompt.rs`: replaced the 500-char concatenation
  with `build_local_compaction_summary`. It skips synthetic/ignored text parts,
  emits `Compacted N messages. Retained: ...`, and includes `## Goal`,
  `## Recent conversation` (last 16 text messages, 1000 chars each),
  `## Tools used`, and `## Files referenced`, capped at 8000 chars total.
- `crates/opencode-tui/src/components/session.rs`: the `Session compacted`
  block is now a real disclosure. Collapsed shows the header, metadata line
  (`N messages compacted`, kept summary/pending/tail/tool results, estimated
  tokens / model context percent), and an expand hint. Expanding shows the full
  injected summary with a collapse hint; header/footer clicks toggle it.
- `crates/opencode-tui/src/context/session_context.rs`: added
  `Message::estimated_context_bytes` so the post-compaction estimate reflects
  the summary plus retained messages rather than stale assistant usage.
- Tests added: `manual_compaction_excludes_synthetic_reminders`,
  `manual_compaction_summary_is_structured_beyond_old_cap`, and
  `compaction_block_shows_metadata_and_toggles_the_full_injected_summary`.
- This also makes the `BUG-134` header arrow functional for non-empty
  summaries; empty summaries render a non-disclosure bullet.

Verification: `cargo fmt -p opencode-session -p opencode-tui -- --check`,
`cargo check -p opencode-session -p opencode-tui`,
`cargo test -p opencode-session -p opencode-tui` (221 + 360 tests passing).

Requirements locked by owner on 2026-12-25. Related: `BUG-134` (inert
`▸ Session compacted` disclosure; collapsible shell should be shared).
Merged to `development` in PR #320 (`42a42ae`) on 2026-12-25. Awaiting QA
on the merged `development` build.

Released in `v0.1.29` (main merge `0abe10a`) and deployed to the fleet on
2026-12-26. Deploy poller state is `v0.1.29 0abe10a…`; all reachable active
machines verified. `xp-farmer` remains active-but-unreachable and was skipped
with a warning. QA on the `0.1.29` build.
