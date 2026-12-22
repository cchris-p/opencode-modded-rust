---
id: "BUG-114"
title: "Context overflow persists after reactive compaction because compaction keeps the entire current-turn tail"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "qa"
created: "2026-12-16"
updated: "2026-12-21"
---

# Context overflow persists after compaction on a long agentic turn

## Intake

- Source: owner report (live ORT session error)
- Severity: P2 — the turn fails with a terminal error; progress is preserved on disk
  and the workaround is to start a new session or send a small follow-up prompt.
- Reported: 2026-12-16
- Product: `opencode-modded-rust` (ORT session runtime / prompt loop)

## Reproduction / evidence

A live session produced this terminal error:

```text
Provider error: Context overflow persisted after compaction; start a new session.
Original error: API error: 400 Bad Request: {"error":{"message":"This model's maximum
context length is 1048576 tokens. However, you requested 3967490 tokens (3959298 in the
messages, 8192 in the completion). Please reduce the length of the messages or
completion. (request_id: a90424b4-d5bf-4bf9-8ca4-2ee3b7cffae5)","type":"invalid_request_error",
"param":null,"code":"invalid_request_error"}}
```

The request was ~3.96M tokens against a 1,048,576-token window even after ORT's
one reactive compact-and-retry. Trigger: a long single agentic turn whose
assistant/tool-call/tool-result tail grew past the provider limit.

## Impact

A turn that crosses the model context window during tool use cannot be recovered
in place: reactive compaction runs, the retry is still over the window, and the
turn terminates with "Context overflow persisted after compaction; start a new
session." The transcript is not lost, but the in-flight work requires a fresh
session (or a follow-up prompt to move the compaction boundary).

## Root cause

1. **Compaction never drops the current-turn tail.** `compact_history`
   (`crates/opencode-session/src/prompt.rs:3791-3843`) finds the last
   `User`-role message and inserts its compaction marker immediately before it.
   Tool results are stored on `Assistant`-role messages
   (`prompt.rs:2568-2603`), and `filter_compacted_messages`
   (`prompt.rs:3233-3243`) keeps everything from the compaction marker onward.
   So all assistant, tool-call, and tool-result messages produced after the last
   user prompt survive compaction; one long tool-use turn can accumulate
   millions of tokens that the reactive path cannot drop.
2. **Proactive compaction misses large tool output.** `should_compact`
   (`prompt.rs:3382-3400`) only counts `PartType::Text` bytes for its 200k-char
   threshold (`3389-3396`), excluding `ToolResult` content. Its provider-usage
   check via `token_usage_from_messages` (`prompt.rs:3245-3278`) reads metadata
   keys `tokens_input`/`tokens_output`/`tokens_cache_read`/`tokens_cache_write`,
   but the streaming path stores usage under `"usage"` (`prompt.rs:1996-2004`),
   so `usage.total` stays 0. Large streaming tool results therefore do not trip
   proactive compaction before the provider's 400.
3. **Proactive compaction uses a stale snapshot.** After `trigger_compaction`
   mutates `session.messages` (`prompt.rs:1592-1609`), the same iteration still
   builds its request from the pre-compaction `filtered_messages`
   (`prompt.rs:1526`, `1623-1635`); the marker only affects a later step.
4. `prune_after_loop` (`prompt.rs:2286`, `3690`) runs only after the loop exits,
   so it cannot rescue an in-progress overflowing turn.

This is the terminal branch of the BUG-076 reactive safety net
(`prompt.rs:1679-1710`); BUG-076's tests cover preserving the pending user
prompt but not a huge current-turn tool tail.

## Suggested fix

- Avoid retaining a gigantic current-turn tool tail across compaction (prune or
  truncate older tool results inside the turn before re-sending, or bound a
  single turn's accumulated tool-output tokens).
- Count `ToolResult` content in the compaction estimate and read the actual
  streaming usage metadata (`"usage"` / `msg.usage`).
- Re-filter `filtered_messages` immediately after proactive compaction so the
  marker applies to the same step's request.
- Add a regression test for a long tool-result turn that exceeds the declared
  context window and must shrink before retry.

## Disposition

Open — carded for normal board workflow. No code changes yet.

## Investigation / implementation links (2026-12-21)

- Live-session confirmation and continuation-safety findings: **BUG-125**
  (`ses_9daeadc8d3544a90ba2299706a680b54` — a 2.95 MB base64 `read` tool
  result on `/tmp/moldavite-screen.png` produced a 2.19M-token retry after
  reactive compaction retained the tail).
- Handoff: **H-034** (`handoffs/H-034-overflow-continuation-and-bounded-tool-results-handoff.md`),
  first item in sequence.
- Related implementation cards: **BUG-127** (deterministic next-prompt
  recovery/marker ordering/error UX), **BUG-126** (bounded binary/tool
  results and safe image path). This card remains the prerequisite compaction
  kernel; coordinate the tool-result size estimate with `BUG-126` and marker
  ordering with `BUG-127`.

## Implementation evidence (2026-12-21)

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/307 (merged to `development`, commit `a4f34f9`).
- `crates/opencode-session/src/prompt.rs`:
  - `token_usage_from_messages` reads the streaming `metadata.usage` object
    (`prompt_tokens`/`completion_tokens`/`cache_*`) with fallback to persisted
    `MessageUsage` and legacy `tokens_*` metadata keys.
  - `should_compact` counts `ToolResult` content (plus text, reasoning,
    compaction, file URL) so large tool output trips compaction.
  - Proactive compaction re-filters `filtered_messages` immediately so the
    same step sends the post-compaction history.
  - `compact_history`/reactive compaction trims the current-turn tool-result
    tail (per-result and total char budgets) while preserving the pending user
    prompt and paired `tool_call_id` results; the no-older-history tail case
    is covered.
  - Deterministic timestamp normalization added for marker ordering (used by
    BUG-127).
- Regression tests added in `prompt.rs`: streaming-usage trigger,
  tool-result scan trigger, proactive same-step re-filter, reactive tail trim
  with pairing preservation, and tail-only fallback.
- Verification: `cargo fmt --all --check`; `cargo test -p opencode-session`;
  `cargo test -p opencode-server`; `cargo clippy -p opencode-session
  --all-targets` (pre-existing warnings only). Moved to `qa`.

## BUG-128 reconciliation (2026-12-22)

Compaction is manual-only and ORT never compacts automatically (owner invariant,
BUG-128). The proactive `should_compact`/`trigger_compaction` path, the reactive
overflow compact-and-retry path, and automatic `prune_after_loop` tool-result
rewriting described above have been removed. The compaction kernel
(`compact_history` plus current-turn tail trimming and timestamp normalization)
remains and is reachable only through manual `POST /session/{id}/compaction` ->
`compact_session_history`. A provider overflow now returns a terminal actionable
error directing the user to run `/compact` or start a new session, with history
left intact. BUG-114's automatic-trigger tests were updated to assert the
manual-only invariant; the manual compaction tests retain the tail-trim and
pairing coverage.
