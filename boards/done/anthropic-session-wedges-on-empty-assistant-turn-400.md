---
id: "BUG-118"
title: "Anthropic session wedges on empty assistant turn: 400 text content blocks must be non-empty"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-12-04"
updated: "2026-12-27"
---

# Anthropic session wedges on empty assistant turn: 400 text content blocks must be non-empty

> **ID correction (2026-12-16):** originally filed as `BUG-067`; renumbered
> `BUG-118` because `BUG-067` belongs to the edit-replacer panic card
> (`boards/done/BUG-067-edit-replacer-panic-on-truncating-edit.md`).

## Summary

A session on an Anthropic model becomes **permanently unusable** after an assistant
turn is persisted with zero content parts. Every subsequent prompt re-sends that
empty assistant message, and the Anthropic provider rejects the whole request with:

```
400 Bad Request: {"type":"error","error":{"type":"invalid_request_error",
"message":"messages: text content blocks must be non-empty"}}
```

Typing "continue" or any new prompt fails the same way because the malformed turn is
already in history. This is the Anthropic analogue of `BUG-028` (the OpenAI-compatible
tool-call wedge); `BUG-028` fixed the OpenAI-compatible converters and explicitly
scoped out `anthropic` / `google` / `bedrock`, so the same class of provider-invalid
history is still fatal on the native Anthropic path.

## Disposition

**Root cause fixed (2026-12-26, second pass).** Two reports now:

1. `ses_e6b12f227d524e6586a7a6a1e57f912a` (`lapis`, anthropic) 400 `messages: text content blocks must be non-empty` (request_id `req_011CiQ6ScTMKYzh6PN19o59X`).
2. `ses_a36c27f0fb744ecaa4c723b0eed661bf` (`lapis`, anthropic, model `claude-opus-5-6`): after the first-pass fix it no longer 400s, but the assistant turn is persisted with `parts: []`, `completion_tokens: 10`, **no `finish_reason`** — the model "does nothing and stops completely".

**True root cause (report 2).** The native `AnthropicProvider::chat_stream` used the legacy stateless `anthropic_line_events` parser, which:
- has no `thinking` field on its delta, so `thinking_delta` reasoning is dropped, and
- returns `StreamEvent::Done` on **every** `content_block_stop` (Anthropic emits one after each block), so a response whose first block is `thinking` ends the turn before any text/tool block is read.

Result: a thinking-first (or multi-block) Anthropic response is truncated at the first block boundary and the turn finalizes with zero parts — the observed "it doesn't think, it just stops".

**Fix (report 2).**
- `crates/opencode-provider/src/anthropic.rs`: `chat_stream` now uses the stateful `anthropic_compat_sse_stream` / `parse_anthropic_sse_stateful` parser (keeps the block-index table, emits `ReasoningStart/Delta/End`, real `ToolCallStart` ids, ends only on `message_stop`).
- `crates/opencode-session/src/prompt.rs`: a truly contentless step (`parts.is_empty()`, not a declared `tool-calls` step, not cancelled) now fails loudly as `finish_reason=empty-response` instead of silently ending the session.
- Regression tests: `stateful_anthropic_parser_does_not_end_on_thinking_block_stop`, `empty_stop_step_surfaces_error_instead_of_silent_stop`.

**First pass (insufficient, kept as defense in depth).** `crates/opencode-provider/src/anthropic.rs` drops empty/whitespace text blocks and empty messages at request conversion; `crates/opencode-session/src/llm.rs` drops empty assistant messages in v1 `to_model_messages`. That prevented the replayed 400 but did not stop the empty turn from being produced (see report 2), which is why v0.1.30 appeared to "not fix" it.

## Reported behavior / Evidence

Session `ses_5568af9df70b4316bd0bf98a8e87c5d8` ("# Analyzing the TikTok Profile:
@staticbetweenstations"), provider `anthropic`, model `claude-fable-5`.
Full transcript: [`docs/transcripts/bug-118-anthropic-empty-assistant-wedge.md`](../../docs/transcripts/bug-118-anthropic-empty-assistant-wedge.md).

1. User prompt: `staticbetweenstations\n\ndocument tiktok profile ` (`prompt_tokens: 19743`).
2. Assistant turn `msg_dc1b7d6a2ffeChMLuKHUISONmH` completes with
   `completion_tokens: 2` but is persisted with **`parts: []`** — no content at all.
3. User sends `continue`.
4. Assistant `msg_5f5e9ae0-...` fails: `finish_reason: error`, 400
   `messages: text content blocks must be non-empty` (`request_id req_011ChgHein5C8v7oZECaxTjo`).
5. User sends `continue` again.
6. Assistant `msg_37ce9dd5-...` fails identically (`request_id req_011ChgHfbNMRBbw5vhhsAfLN`).

The same two failures appear in
`~/Library/Application Support/opencode/traces/server.log` for the same session,
`provider_id=anthropic`, `model_id=claude-fable-5`, at 07:25:51Z and 07:26:03Z.
The failure is **recurring for the session**, not a one-off provider hiccup.

## Why this exists

`invariants/coding-session-behavior.md` treats a session as durable and continuable.
A session that accepts a prompt, fails with a hard `400`, and repeats that failure
forever strands the user's work; there is no way to recover by continuing or
retrying. Because the bad state lives in the persisted conversation history, the
defect is self-perpetuating: nothing at request-build time repairs or refuses to send
a provider-invalid history on the Anthropic path.

## Root cause

Two layers combine:

1. **An empty assistant turn is persisted and replayed.**
   - Response conversion `convert_response`
     (`crates/opencode-provider/src/anthropic.rs:311-335`) joins only `text` fields
     (`filter_map(|c| c.text.clone()).join("")`). A completion that carries only a
     `thinking` block (or an empty text block) yields `Message::assistant("")` with
     no usable text (consistent with `completion_tokens: 2` yet zero parts).
   - The V1 message-assembly path `message_to_model`
     (`crates/opencode-session/src/llm.rs:1538-1559`) **always** returns `Some(Message)`
     and has no empty guard: a zero-part assistant message becomes
     `Content::Parts(vec![])`.
   - The V2 path already guards this — `message_v2.rs:1072-1079` only emits an
     assistant message when `!assistant_parts.is_empty()`, and `:1113-1120` drops
     step-start-only messages. The V1 path does not.
2. **The Anthropic converter sends the empty content verbatim.**
   - `convert_request` (`crates/opencode-provider/src/anthropic.rs:99-150`) turns
     `Content::Parts(vec![])` into `content: vec![]` and an empty/whitespace text
     into `AnthropicContent::Text { text: "" }` (`:118-136`). There is no filter for
     empty text blocks or empty messages before serializing `AnthropicRequest`
     (`:239-253`).
   - Anthropic rejects the entire request, so the valid user turns around the empty
     assistant message are unusable.

Net effect: one empty assistant turn poisons the whole session, and every later
prompt re-sends it and fails forever.

## Code evidence

- `crates/opencode-provider/src/anthropic.rs:99-150` — `convert_request`; content
  mapping at `:118-136` emits empty `Text` blocks / empty `content` with no guard.
- `crates/opencode-provider/src/anthropic.rs:249-260` — `AnthropicMessage` /
  `AnthropicContent`; only a `Text` variant exists, so empty text/empty vec is the
  failure shape.
- `crates/opencode-provider/src/anthropic.rs:311-335` — `convert_response` drops
  non-text blocks and can produce an empty assistant `Message`.
- `crates/opencode-session/src/llm.rs:1531-1559` — `to_model_messages` /
  `message_to_model`; zero-part assistant becomes `Content::Parts(vec![])`, never
  filtered out.
- `crates/opencode-session/src/message_v2.rs:1072-1079`, `:1113-1120` — the V2 path
  already drops empty / step-start-only messages, confirming the intended invariant.
- `boards/done/session-wedges-recurring-400-tool-calls-without-tool-messages.md`
  (`BUG-028`) — OpenAI-compatible request-boundary normalizer; **intentionally did
  not touch `anthropic` / `google` / `bedrock`**, which is exactly the gap this card
  fills.

## Scope

- Guarantee the outgoing Anthropic request is valid: drop empty text blocks and empty
  messages (an assistant message that would serialize to empty content must be
  dropped or replaced with a minimal non-empty placeholder) before building
  `AnthropicRequest`.
- Prevent zero-part assistant turns from being persisted/replayed on the V1 path, or
  make the provider boundary tolerate them (align `message_to_model` with the V2
  guard).
- Cover the same class for the other non-OpenAI converters (`google`, `bedrock`) if
  they share the empty-content failure mode; at minimum add the Anthropic fix and note
  the others.
- A session whose history already contains an empty assistant turn must recover on the
  next prompt rather than wedge.
- Add a regression test that builds history with an empty assistant message and asserts
  the Anthropic request is valid (message dropped/repaired) rather than rejected.

## Non-goals

- Re-litigating `BUG-028`'s OpenAI-compatible normalizer.
- Full Anthropic tool-transport parity (owned by `FEAT-010`).
- Redesigning the session schema or migrating stored data beyond tolerating/dropping the
  empty turn at request time.
- Other distinct provider-error shapes (e.g. the reasoning-only `400 Invalid assistant
  message: content or tool_calls must be set` shape owned elsewhere).

## Done when

- A session whose history contains an empty assistant turn no longer wedges: the next
  prompt succeeds (empty message dropped/repaired) or fails with a clear, actionable
  error, and is never permanently stuck.
- Every outgoing Anthropic request contains no empty text content block and no
  empty message.
- A regression test constructs a zero-part assistant message in history, runs the
  Anthropic request-build path, and asserts the request is valid instead of a `400`.
- The 2026-12-04 `ses_5568af9d...` history can be resumed without manual DB edits.

## Recommended verification

- `cargo test -p opencode-provider` with a new `anthropic::convert_request` test:
  history containing `Content::Parts(vec![])` (and a `Content::Text("")`) produces a
  request with the empty message dropped and no empty text block.
- `cargo test -p opencode-session` for `to_model_messages` / `message_to_model`
  skipping zero-part assistant messages.
- `cargo check -p opencode-provider -p opencode-session -p opencode-server`.
- Live: `ort-build`, then `ort`; with an Anthropic model, force an empty assistant
  turn (e.g. a thinking-only/empty completion), then send a follow-up prompt and
  confirm it completes instead of returning the recurring `400`.

## Related Items

- `BUG-028` Session wedges with a recurring 400 when an assistant tool_calls turn has
  no matching tool messages — the OpenAI-compatible fix; explicitly excluded Anthropic,
  Google, Bedrock. This card is the Anthropic follow-up.
- `FEAT-010` Anthropic provider tool transport parity — broader Anthropic transport gap;
  coordinate but do not block on it.
- `BUG-006` reasoning hygiene — reasoning is carried as `thinking`, not echoed as text;
  relevant to how a thinking-only completion can collapse to empty text.

## Notes

- Evidence transcript: `docs/transcripts/bug-118-anthropic-empty-assistant-wedge.md`.
- Primary files: `crates/opencode-provider/src/anthropic.rs`,
  `crates/opencode-session/src/llm.rs`, `crates/opencode-session/src/message_v2.rs`.
- Observed on the deployed ORT binary (`88e050209e5ba587c15e761d8b7183f066acd2d7`)
  reading the `opencode-ort` store; the Anthropic converter on `development` still
  lacks the empty-content guard.
Released in `v0.1.30` (main merge `f2d45dc`) and deployed to the fleet on
2026-12-26; all active machines verified, including `j8rsxy` (lapis).

## Validation (2026-12-26)

A/B on `jasper` via the real server/session path (`ort serve` + `run --attach`), model `anthropic/claude-haiku-4-5`, extended thinking forced with `--variant high`:

| build | result | assistant parts | completion_tokens |
| --- | --- | --- | --- |
| `f2d45dc` (v0.1.30, legacy parser) | `output: ""` — silent stop | `[]` | 3 |
| `c8479e5` (development preview, stateful parser) | `output: "391"` | `["reasoning","text"]` | 80 |

`f2d45dc` reproduces the reported "does nothing, stops completely"; `c8479e5` captures the thinking block and the answer.

Released in `v0.1.31` (main merge `c0aa52f`) and deployed to the fleet on 2026-12-26 (poll state `v0.1.31 c0aa52f…`, all active machines verified). Post-deploy re-test on `jasper` with the stable `v0.1.31` binary and the same haiku + `--variant high` run: `output: "391"`, parts `["reasoning","text"]`, reasoning text present. Awaiting owner confirmation on the originating `lapis` session.

## Confirmation on the originating session (2026-12-27)

`ses_a36c27f0fb744ecaa4c723b0eed661bf` on `lapis`, resumed on `v0.1.31`: the assistant turn
(`msg_d4af743e…`) now produces real output — `completion_tokens: 2358`, a 5450-char content part —
instead of the pre-fix `parts: []` / 10-token empty turn. The empty-thinking-first wedge is fixed.

The residual "the model just describes the situation and stops without doing the work" is a
**different, already-tracked gap**: `FEAT-010` — the native Anthropic provider
(`crates/opencode-provider/src/anthropic.rs`) has no `tools` field on `AnthropicRequest`, never
reads `ChatRequest.tools`, and only serializes `Text` content (no `tool_use`/`tool_result`
round-trip). Anthropic models therefore cannot use tools in ORT. Not a model-quality issue.
