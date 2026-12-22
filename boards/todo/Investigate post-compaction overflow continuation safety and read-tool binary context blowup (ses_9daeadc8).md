---
id: "BUG-125"
title: "Investigate post-compaction overflow continuation safety and read-tool binary context blowup (ses_9daeadc8)"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "todo"
created: "2026-12-21"
updated: "2026-12-21"
---

# Post-compaction overflow continuation safety and read-tool binary context blowup

## Intake

- Source: owner request to investigate session `ses_9daeadc8d3544a90ba2299706a680b54`
  (workspace `/home/matrillo/repos/software-analysis`, ORT DB
  `~/.local/share/opencode-ort/opencode.db`, server binary
  `efa5855b8172bbe1efe19da8922cdf693387c06c` on port 3187).
- Reported: 2026-12-21.
- Question: after qwen4 stopped and the owner switched to
  `deepseek/deepseek-flash`, a `Context overflow persisted after compaction`
  error appeared. The owner hypothesised the message concerns the shared
  session context (not the new model's active context), so the new model can
  safely continue and write the full handoff/wrap-up.

## Evidence (session transcript)

The session has three user prompts: initial ANL-083 start (2026-12-20 11:23),
`continue` (20:37), and the wrap-up request (2026-12-21 00:48).

- **qwen4 stop was not a clean stopping point.** Model
  `ollama/qwen4-35b-a3b-unc-iq2xs` ran 11:23-12:59 and reached 157,101 prompt
  tokens. Its last three tool-calling attempts (12:37, 12:45, 12:52) all ended
  with `finish_reason=length` and exactly 8,192 completion tokens; the huge
  `write` of the ~30 KB `ANL-083` card came out with empty arguments (`{}`),
  producing `Invalid arguments` errors. The third identical empty `bash` call
  tripped the repetition guard at 12:59, and the run ended at 13:06. Research
  was still only in context; the card had not been written or committed.
- **Switch to deepseek at `continue` was productive.** User `continue` at
  20:37:45 ran on `deepseek/deepseek-flash` at 149,330 prompt tokens. Deepseek
  wrote the 30 KB card in one `write` call (10,226 completion tokens), then
  committed `9c3179a` (card) and `7040537` (H-015 handoff).
- **Overflow trigger was a 2.95 MB base64 image tool result in deepseek's own
  turn.** After the owner answered the source-pick question, deepseek resumed
  at 00:27 (177,038 prompt tokens) and grew steadily to 255,507 prompt tokens
  at 00:46:44. It then called `read` on `/tmp/moldavite-screen.png`
  (2,216,301-byte PNG). `read` returned the full base64 `data-url` as a tool
  result: persisted message `msg_948dbdf6-0941-49cb-9573-705064a72140` is
  2,955,470 bytes / 2,955,216 content chars. The next request asked for
  2,199,289 tokens (2,191,097 messages + 8,192 completion) against
  deepseek-flash's declared 1,048,576-token maximum.
- **Compaction ran once reactively and still overflowed in-turn.** At 00:47:03
  message `msg_644b0ac2-486c-491e-b09c-6699fe746c0e` added a `Compaction` part:
  `Compacted 85 messages. Summary: ...` (535 chars). The reactive retry in the
  same turn still included messages 86-213 (the current-turn tail, including
  the 2.95 MB image result), so at 00:47:04 message
  `msg_13b6f12d-c3e3-4fde-b816-237a080ce397` recorded the terminal error:
  `Context overflow persisted after compaction; start a new session. Original
  error: API error: 400 Bad Request: ... maximum context length is 1048576
  tokens. However, you requested 2199289 tokens (2191097 in the messages, 8192
  in the completion).`
- **Next prompt on the same model succeeded with compacted context.** User
  prompt at 00:48:31 (`park in board items and handoffs...`) produced an
  assistant turn at 22,584 prompt tokens, then 24,649 -> 48,300 by 00:55:51,
  and the turn kept running normally. It did not re-overflow.

## Findings

1. **Operationally the owner's safety conclusion holds for this session.**
   The fatal error was a one-turn terminal failure, not a session wedge. The
   very next prompt on the same `deepseek/deepseek-flash` model succeeded with
   22,584 prompt tokens (well under 1,048,576), and the wrap-up work proceeded.
   It was safe for the active model to keep going with the handoff updates,
   provided the durable state is written to board cards/handoff files (the
   compacted summary is only a 500-char text excerpt and a brand-new qwen
   session will not inherit the old context anyway).
2. **But the hypothesis framing is not accurate in general: the overflow was
   not model-independent session state.** The shared session history is shared
   across models, and the error/limit were for the active model
   (`deepseek/deepseek-flash`, 1,048,576). The 2.95 MB image tool result was
   produced by deepseek's own turn; qwen was not running then. Switching
   models neither clears nor isolates context; the active model's catalog
   window is what `resolve_model_limits`/`should_compact` use. If the same
   history had been sent to a model with a smaller window it would also
   overflow (or compact earlier).
3. **Why the next turn was safe is a compaction-ordering quirk, not model
   isolation.** `compact_history` (`crates/opencode-session/src/prompt.rs:3800`)
   inserts the compaction marker before the newest User message (`continue`,
   msg 85), which is why the same-turn retry kept the huge 86-213 tail and
   failed. After the run ended, the new compaction message was merged into the
   shared session by `merge_session_snapshot`
   (`crates/opencode-server/src/routes.rs:4435`), which appends unseen snapshot
   message IDs at the end, and persistence orders messages by
   `created_at ASC, id ASC` (`crates/opencode-storage/src/repository.rs:858`).
   The compaction marker therefore ended up *after* the 2.95 MB tool result.
   On the next prompt, `filter_compacted_messages`
   (`crates/opencode-session/src/prompt.rs:3242`) kept only from the last
   compaction marker onward (summary + error + new user), dropping the giant
   tail and yielding 22,584 prompt tokens. Fixing only the merge ordering could
   make post-error continuation fail again until BUG-114's current-turn-tail
   retention is fixed.
4. **Root cause is a new trigger for BUG-114 plus an unbounded read tool.**
   - BUG-114 already describes current-turn tool-tail retention, proactive
     compaction ignoring `ToolResult`/usage metadata, and the stale
     `filtered_messages` snapshot. All still apply in current source
     (`prompt.rs:1600-1717`, `3242-3409`, `3775-3852`).
   - New concrete trigger: `handle_binary_file` in
     `crates/opencode-tool/src/read.rs:238-268` base64-inlines any binary
     image/PDF into a `data-url` with no size cap (`truncated: false`). One
     `read` call on a 2.2 MB screenshot became a 2.95 MB text tool result
     (~2M tokens), instantly exceeding the context window.
   - At 255,507 prompt tokens the proactive path still did not compact because
     `should_compact` counts only `PartType::Text` bytes (not tool results) and
     `token_usage_from_messages` reads metadata keys (`tokens_input`, etc.)
     instead of the streaming `usage`/`prompt_tokens` metadata the turns
     actually store.

## Refinement - 2026-12-21

Owner focus: **deepseek (or any active model) must always be able to finish
the task after a model switch / overflow.** qwen's repetition-guard stop is
accepted behavior and is not the subject of this card.

### Should safe continuation be supported?

Yes, and it must be a deterministic contract, not the accidental
`merge_session_snapshot` ordering above. Contract:

- A provider overflow triggers compaction and a same-turn retry; the retry
  must drop or trim the offending current-turn tail instead of resending it
  (`BUG-114`).
- If the turn still ends with an overflow error, the **next prompt on the same
  session must succeed** from compacted history without retaining the
  oversized failed-turn tail, while preserving the newest user prompt and
  keeping tool-call/tool-result pairing provider-valid.
- Switching models does not clear or isolate session history; the active
  model's declared limits govern trigger thresholds, but every model switch
  must be resumable. Durable handoff state belongs in board cards/handoff
  files, not in the transcript or the 500-char compaction summary.
- Add an exact regression: model A hits an oversized result, model B (or the
  same model on a follow-up prompt) continues and writes the board/handoff
  update with a small prompt-token count.

### Image reading: block or replace?

Do not stop at "block image reading." Replace the unbounded inline path with a
safe one:

- `read` must never put raw `data:image/...;base64,...` bytes into a
  `tool_result` text payload. `handle_binary_file`
  (`crates/opencode-tool/src/read.rs:238-268`) currently does this with no cap
  (`truncated: false`).
- For vision-capable models (the existing `PartType::File` / `image_url`
  attachment path is already wired in `prompt.rs:2944` and
  `openai_chat.rs:346-393`), emit a proper bounded image `File` part only when
  `supports_vision` is true, with a size cap/downscale policy.
- For text-only models (deepseek-flash), return bounded metadata / optional
  preview / an explicit unsupported error instead of base64; a separate
  vision tool (for example the SketchVLM card `FEAT-079`) is the safer route.
- Enforce the same bound at the tool-result serialization layer for every
  tool, not only `read`: `webfetch` also base64-inlines binary responses
  (`crates/opencode-tool/src/webfetch.rs:165-167`), and any MCP/other tool can
  return an oversized result. Record `truncated: true` and tell the model
  what was omitted.

### Is that complete? What else is missing?

No. Blocking one image path only removes this trigger. The complete fix for
"the active model can always finish" also needs:

1. **BUG-114 core compaction fixes** (prerequisite): count `ToolResult` and
   actual `usage`/`prompt_tokens` in `should_compact`; re-filter
   `filtered_messages` after proactive compaction; stop retaining the whole
   current-turn tail across compaction (prune/truncate older tool results in
   the tail). Without these, any large tool output (text, grep, webfetch, MCP,
   many small results) can reproduce the same failure.
2. **Deterministic compaction-marker ordering.** Decide whether the marker
   belongs before the newest user prompt (`compact_history` intent) or after
   the failed turn for the next prompt; make shared-state merge and persistence
   (`merge_session_snapshot`, `list_for_session` ordering) agree. Today the
   recovery works only because append-by-new-ID / `created_at` puts the marker
   after the giant tool result.
3. **Model-switch and context-limit semantics**: keep per-active-model limit
   resolution (`resolve_model_limits`), document/test that session history is
   shared across models, and make sure a model without a declared context
   window is refused before the turn (already intended; add a regression).
4. **Compaction summary quality**: the current summary is only a 500-char text
   excerpt of prior messages. It is not sufficient as a sole continuation
   basis; either improve it or keep the rule that durable progress must be on
   disk before relying on a compacted continuation.
5. **Recovery tests**: reactive retry shrinks and succeeds; if still over,
   next prompt recovers; paired tool calls/results remain valid; oversized
   binary and text tool results are bounded; switching from a stopped model to
   another model on the same session finishes a card/handoff write.

### Should error messages be improved?

Yes. The current `Context overflow persisted after compaction; start a new
session` (`prompt.rs:1715-1717`) is misleading when the preserved session can
continue, and the raw provider 400 is the only detail:

- Name the active provider/model and limits, approximate request size, and
  which turn/tool output caused it when known.
- State what the runtime did (compaction ran / how many messages dropped /
  whether the failed turn's tail was dropped or retained).
- Give the real recovery action: after this fix, "send a short follow-up
  (for example `continue`) to resume from compacted history" (not "start a new
  session"); reserve "start a new session" for the genuinely
  unrecoverable/no-prior-user-prompt case (`prompt.rs:1708-1712`).
- For blocked/truncated binaries, say the file's type/size and why it was not
  inlined and what alternative to use (vision model / attachment / preview).
- Prefer structured error kinds so the TUI/CLI can show the recovery path
  without parsing the provider's JSON.

### Card split decision

- Keep all of the continuation contract, image/binary tool handling, model
  switch expectations, error messaging, and acceptance tests in **BUG-125**.
- **BUG-114** remains the linked prerequisite for the core compaction
  mechanics; this card owns the product-level "active model can always finish"
  behavior and its UX. No separate read-tool card for now (the binary bound is
  part of the same acceptance gate; revisit a split only if the work must be
  parallelized across two PRs).

## Disposition

Investigation complete; parked as BUG-125 for normal board workflow. No code
changes yet in this card. Depends on BUG-114 (post-compaction persistence/
current-turn tail). Related: BUG-076 (reactive overflow recognition),
START-036 (image attachment path), FEAT-079 (SketchVLM vision route).

## Implementation split (2026-12-21)

Implementation is split into three tracked cards wrapped by handoff **H-034**
(`handoffs/H-034-overflow-continuation-and-bounded-tool-results-handoff.md`):

- **BUG-114** (existing prerequisite): core compaction kernel — count
  tool-result content and actual streaming usage, re-filter same-step request,
  stop retaining the oversized current-turn tail.
- **BUG-127**: deterministic post-overflow continuation contract across
  snapshot merge/persistence/reload and model switches, plus truthful
  structured recovery error messages.
- **BUG-126**: bounded binary/file tool results and safe capability-gated
  image reading (no raw base64 in tool-result text; metadata/notice for
  text-only models; bounded File/image attachment for vision models; central
  tool-result cap).

Handoff H-034 lists ordering (`BUG-114` -> `BUG-127` -> `BUG-126`),
constraints, verification gates, and the live-shaped acceptance scenario from
this investigation.

## BUG-128 reconciliation (2026-12-22)

Compaction is exclusively user-initiated via `/compact`; ORT must never compact
automatically for any reason (BUG-128, owner invariant). Any continuation contract
statements above that rely on a provider overflow triggering automatic compaction or a
same-turn compact-and-retry are superseded: overflow now ends the turn with a clear
terminal error telling the user to run `/compact` or start a new session, without
mutating history. The next prompt continues from whatever history exists unless the
user explicitly runs `/compact`; durable recovery state must be on disk. BUG-114's
kernel remains for manual `/compact`; BUG-127's overflow-error UX remains but without
automatic compaction; BUG-126 (bounded tool results) is unaffected and still required
to prevent context blowups.
