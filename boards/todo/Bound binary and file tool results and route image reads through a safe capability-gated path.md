---
id: "BUG-126"
title: "Bound binary and file tool results and route image reads through a safe capability-gated path"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "todo"
created: "2026-12-21"
updated: "2026-12-21"
---

# Bound binary and file tool results and route image reads through a safe path

## Intake

- Investigation: `BUG-125` (session `ses_9daeadc8d3544a90ba2299706a680b54`).
- Owner direction: do not merely "block image reading"; the active model must
  never receive a multi-megabyte raw base64 blob as tool-result text, and
  image reading should use a safer capability-gated method.
- Product: `opencode-modded-rust` (tool layer + prompt tool-result
  serialization).

## Evidence

- `read` (`crates/opencode-tool/src/read.rs:237-273`, `handle_binary_file`)
  base64-encodes every image/PDF and puts the full `data:<mime>;base64,...`
  into the tool-result text with `truncated: false`, ignoring the 50 KB
  `MAX_BYTES` limit used for text (`read.rs:13`).
- In `ses_9daeadc8...`, reading `/tmp/moldavite-screen.png` (2,216,301-byte
  PNG) produced a 2,955,470-byte persisted tool-result message (~2.19M
  tokens), blowing `deepseek/deepseek-flash`'s 1,048,576-token window.
- The same pattern exists in `webfetch`
  (`crates/opencode-tool/src/webfetch.rs:165-198`): image responses up to the
  5 MB `MAX_RESPONSE_SIZE` are base64-inlined into the output/metadata.
- Vision-capable attachment delivery already exists: `PartType::File` is
  serialized as a `file`/`image_url` content part in
  `crates/opencode-session/src/prompt.rs:2944-2970` and
  `crates/opencode-provider/src/openai_chat.rs:346-393`; `ModelInfo` exposes
  `supports_vision` (`crates/opencode-provider/src/provider.rs:9-20`).
- `text-only` models such as deepseek-flash cannot use image bytes; a bounded
  description/metadata plus an explicit "not inlined" notice is required
  instead of silently dumping base64 into context.

## Scope

1. **Never serialize raw binary as text tool output.**
   - `read`/`webfetch` must cap binary/inline payloads before returning.
   - For images on a vision-capable model (`supports_vision == true`), return
     a bounded image attachment through the existing `File` / `image_url`
     path (cap size / downscale; never base64-inline into a text tool result).
   - For text-only/unknown-vision models, return bounded metadata
     (path/url, mime, byte size, and a small text preview if useful) plus an
     explicit unsupported/not-inlined message; do not include the base64 blob.
     Point to a vision model or separate vision tool (for example FEAT-079)
     when an actual image interpretation is needed.
   - Keep `truncated: true` / metadata accurate and tell the model what was
     omitted.
2. **Enforce a central tool-result size bound for all tools.**
   - Apply a byte/char budget when tool results become `PartType::ToolResult`
     in the prompt/tool-result path (not only `read`/`webfetch`), because MCP
     or future tools can return unbounded output too.
   - Truncation must preserve paired `tool_call_id` results (provider-valid
     sequence) and never corrupt JSON/UTF-8 boundaries.
3. **Optional/vision path check:** use provider-declared vision capability
   (and/or the model catalog), not a model-name guess, to choose image
   attachment vs metadata-only behavior.

## Out of scope

- Compaction/tail retention and post-overflow continuation contract
  (`BUG-114`, `BUG-127`).

## Dependencies / ordering

- Independent of `BUG-114`, but all three may touch
  `crates/opencode-session/src/prompt.rs`; implement sequentially or in
  separate worktrees only if ownership boundaries are observed.

## Acceptance criteria

- [ ] Reading a large PNG (e.g. >2 MB) on a text-only model returns a small
      bounded result (metadata + explicit unsupported/not-inlined notice), with
      no base64 payload in `tool_result` text.
- [ ] Reading an image on a vision-capable model delivers a bounded image/file
      attachment through the `File`/`image_url` path, not tool-result base64
      text; over-cap images are downscaled or rejected with a clear error.
- [ ] `webfetch` image/binary responses use the same bounded policy.
- [ ] A central tool-result cap truncates oversized output from any tool with
      `truncated: true` and preserves tool-call/result validity.
- [ ] Regression tests cover `read` text vs binary thresholds, vision vs
      non-vision routing, `webfetch`, and a synthetic oversized tool result.
- [ ] Prompt/request token usage for the oversized-image case stays within the
      active model window (no 2M-token request).

## Related

- Investigation: `BUG-125`
- Compaction kernel: `BUG-114`
- Continuation contract/error UX: `BUG-127`
- Image attachment path: `START-036`
- Vision tool route: `FEAT-079`
- Handoff: `H-034`

## BUG-128 reconciliation (2026-12-22)

Compaction is manual-only and ORT never compacts or prunes automatically (BUG-128).
Any references above to BUG-114/BUG-127 automatic compaction, reactive retry, or
end-of-turn tool-result pruning are superseded: `prune_after_loop` no longer exists,
and tool-result bounds/notices here must not assume automatic compaction will later
shrink or rewrite results. Bounding oversized tool output at the source and central
tool-result cap remain required.
