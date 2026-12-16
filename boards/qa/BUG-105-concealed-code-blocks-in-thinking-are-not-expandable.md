---
id: "BUG-105"
title: "Concealed code blocks inside thinking render as `▶ [lang - N lines]` but cannot be expanded"
priority: "P2"
type: "bug"
area: "BUG"
spec: "docs/opencode-tui.md"
status: "qa"
created: "2026-12-12"
updated: "2026-12-12"
---

# Concealed code blocks inside thinking are not expandable

## Summary

When reasoning/thinking is shown, its body is rendered with the markdown
renderer in concealed mode. Any fenced code block inside that body collapses to
a single preview line:

```text
▶ [code - 54 lines]
```

That line is not clickable and there is no other way to reveal the underlying
code, so the snippet is permanently lost to the reader. The enclosing
`▼ Thinking` block is itself collapsible/expandable, so the desired model is a
nested one: an expandable code snippet inside an expandable thinking block.

Owner report (2026-12-12):

> I cant expand those. I want to be able to expand those similar to thinking,
> so these are collapsable text snippets within thinking where thinking is a
> collapseable text snippet itself.

## Reported behavior

- `/thinking` on, model emits a fenced code block inside its reasoning.
- The reasoning body shows only `▶ [<lang> - <N> lines]` for that block.
- Clicking the line does nothing (no hit region is registered for it).
- `[code - 54 lines]` is not model-specific: `code` is just the fallback label
  when the fence has no language (`opencode-tui` markdown renderer). Any model
  that emits a fence inside thinking produces the same marker.

## Evidence / root cause

- `crates/opencode-tui/src/components/session_text.rs:109` renders reasoning
  with `MarkdownRenderer::new(theme).with_concealed(true)`.
- `crates/opencode-tui/src/components/markdown/renderer.rs:480-491`: concealed
  mode replaces a whole code block with one `▶ [lang - N lines]` line and
  returns early. The block content is discarded from the rendered output.
- `render_reasoning_part` (`session_text.rs:99-154`) calls `renderer.to_lines()`,
  which keeps only lines and throws away the `code_blocks` data entirely
  (`renderer.rs:153-155`).
- Session hit-testing only knows about whole reasoning blocks:
  `ThinkingToggleHit { start_line, end_line, reasoning_id }`
  (`session.rs:35-39`), populated for just the header/footer rows
  (`session.rs:1638-1657`) and toggled in `handle_click`
  (`session.rs:1019-1031`). No hit region exists for an inner concealed code
  line, so there is nothing to click.

## Scope (what to change)

Implement nested collapsing: a concealed code block inside a reasoning part is
independently expandable/collapsible by clicking its summary line, without
collapsing the enclosing thinking block.

Default design decisions (locked for this card):

- Inner block identity: `format!("{msg_id}:{part_idx}:code:{block_index}")`,
  where `block_index` is the ordinal of the fenced block within that reasoning
  part. Stable across re-renders of the same part.
- Marker: `▶` collapsed, `▾` expanded, matching the existing toggle vocabulary
  (`session_tool.rs:88`, `session_text.rs:126`).
- Expanded rendering: reuse the normal (non-concealed) fenced-code rendering
  (frame + language label + syntax highlighting), tinted muted like the rest of
  the thinking body. No extra `▶` summary line once expanded.
- Click precedence: an inner code hit wins over the enclosing thinking hit, so
  clicking code expands/collapses the snippet instead of the whole block.
- Collapsing the enclosing thinking block hides everything, including expanded
  inner blocks. Re-expanding the thinking block preserves each inner block's
  last expanded/collapsed state (it is held in a separate set, not reset).
- Multiple fenced blocks in one reasoning part toggle independently.

### Files and touch points

- `crates/opencode-tui/src/components/markdown/renderer.rs`
  - Concealed rendering must accept the set of expanded block indices for this
    render pass, and must expose each concealed block's rendered line span so
    the caller can build hit regions.
  - `RenderedMarkdown`/concealed path should carry, per code block:
    `block_index`, `language`, `line_count`, and `start_line`/`end_line` of the
    emitted summary line (collapsed) or whole block (expanded).
- `crates/opencode-tui/src/components/session_text.rs`
  - `render_reasoning_part` takes the expanded inner-block index set and returns
    hit spans (body-relative) alongside the existing `lines`/`collapsible`.
  - Keep `render_reasoning_part`'s existing whole-block behavior/tests intact.
- `crates/opencode-tui/src/components/session.rs`
  - Add `expanded_reasoning_code: HashSet<String>` to `SessionView`.
  - Add `thinking_code_toggle_hits: Vec<ThinkingCodeToggleHit>` and carry the
    hits out of `RenderedBody`.
  - In `handle_click`, consult inner code hits before whole-reasoning hits.
  - Include the new set in `toggle_state_hash`/layout-cache invalidation so a
    toggle re-renders (`session.rs:732`, `session.rs:1412`).
- `docs/opencode-tui.md` if it documents the thinking toggle interaction; add a
  line about nested code expansion.

## Non-goals

- Do not redesign whole-thinking collapse (BUG-022) or thinking visibility
  defaults (FEAT-089); this only adds an inner toggle.
- Do not change how code blocks in normal assistant text render.
- Clipboard/selection semantics for expanded inner code (the BUG-070 concern) are
  out of scope here; if `copy_rows` must be set for the new lines, note it as a
  follow-up rather than expanding this fix.

## Acceptance criteria

- With `/thinking` on, a reasoning part containing a fenced code block shows
  `▶ [<lang> - <N> lines]`; clicking it renders the full code inline with the
  `▾` marker, syntax-highlighted and indented consistently with the thinking
  body.
- Clicking the expanded code's label/affordance collapses it back to
  `▶ [<lang> - <N> lines]`.
- Clicking an inner code snippet never collapses the enclosing thinking block.
- Two code blocks in one reasoning part expand/collapse independently.
- Collapsing the thinking block hides all inner content; re-expanding restores
  the prior per-block expanded/collapsed state.
- Fenced blocks with no language show `[code - N lines]` as today but are now
  expandable.
- No regression in: whole-thinking toggle, in-progress/streamed reasoning,
  tool-call toggles, reasoning with no code blocks.
- New unit tests cover: concealed expansion emits the code lines and reports the
  hit span; `handle_click` toggles the inner block id and does not touch
  `collapsed_reasoning`; layout cache invalidates when the inner set changes.
- `cargo test -p opencode-tui` passes; `cargo fmt --check` and `cargo clippy`
  are clean for the touched crates.

## Verification

1. `ort-build`, then `ort`; enable thinking, trigger a response whose reasoning
   contains a long fenced code block.
2. Confirm the `▶ [lang - N lines]` line expands on click, collapses on second
   click, and that the enclosing `▼ Thinking` stays expanded throughout.
3. Collapse `▼ Thinking`, re-expand, and confirm the inner block's state was
   preserved.
4. Run the new and existing `opencode-tui` tests plus fmt/clippy.

## Related items

- `BUG-022` `/thinking` toggle behavior (whole-block collapse/expand)
- `FEAT-089` Hide reasoning/thinking blocks by default
- `BUG-070` fenced code selection/copy chrome (clipboard follow-up)
- `FEAT-088` beautified code/file-write snippets (adjacent code rendering work)
## Dev Notes

### What changed

- `crates/opencode-tui/src/components/markdown/renderer.rs`
  - Added `concealed_expanded: HashSet<usize>` and
    `with_concealed_expanded(...)`.
  - `render_markdown` now tracks a per-document code-block index and returns
    `code_block_hits: Vec<RenderCodeBlockHit>` (toggle rows plus full block
    extent).
  - Concealed code blocks render `▶ [lang - N lines]` when collapsed and a
    `▾ lang ───` framed, syntax-highlighted block when their index is expanded.
- `crates/opencode-tui/src/components/session_text.rs`
  - `render_reasoning_part` now takes the expanded inner-block index set,
    switches to `render_markdown`, keeps syntax colors inside expanded code
    blocks, and returns `code_hits` (rendered line indices).
- `crates/opencode-tui/src/components/session.rs`
  - Added `expanded_reasoning_code`, `ThinkingCodeToggleHit`,
    `thinking_code_toggle_hits`, layout-cache invalidation, and inner-hit
    precedence in `handle_click` (inner code click never collapses the
    enclosing thinking block).
  - Mapped reasoning line indices to painted rows with a per-line prefix sum so
    toggle hits stay correct when earlier rows wrap.

### Decisions

- Inner code id: `{msg_id}:{part_idx}:code:{block_index}`.
- Expanded inner blocks reuse the normal framed code renderer; their syntax
  colors are preserved while the surrounding reasoning prose stays muted.
- Collapsing thinking hides inner blocks but leaves `expanded_reasoning_code`
  untouched, so re-expanding restores each block's prior state.

### Verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui` -> 313 passed,
  0 failed (includes new `session_text` renderer tests and the
  `clicking_a_concealed_reasoning_code_block_expands_it_in_place` session test).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-tui` clean; clippy shows
  only pre-existing warnings in untouched files.
- Manual TUI QA still pending on the merged `development` build.

### QA steps

1. Enable thinking and trigger a reply whose reasoning contains a fenced code
   block.
2. Click `▶ [lang - N lines]`; confirm it expands in place and thinking stays
   expanded.
3. Click the `▾ lang` label; confirm it collapses back.
4. Collapse the thinking block, re-expand it, and confirm the inner block state
   was preserved.
