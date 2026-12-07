---
id: "FEAT-088"
title: "Beautified code and file-write snippets with language, file path, and a lighter grey background"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "todo"
created: "2026-12-06"
updated: "2026-12-06"
---

# Beautified code and file-write snippets with language, file path, and a lighter grey background

## Summary

Tool calls that write or edit text, and assistant fenced code blocks, should
render as clean snippets rather than raw tool JSON. A snippet should show the
language or file type, the target file path when one exists, and the written or
changed code in a syntax-highlighted block. The tool-call JSON is data to drive
that presentation; it should not be what the operator reads. Snippet blocks
should use a lighter grey background than the rest of the transcript.

## Reported behavior

Owner request (2026-12-06):

> create a board item for beautified code snippets and text writing display
> showing language / file type and file path. note that we dont have to show the
> raw tool json, we should just use that json data to beautifully display what is
> being written. I also want the background color for these snippets to be a
> lighter grey.

## Current behavior and evidence

- Write-like tools use small fixed previews rather than a full snippet view:
  `write` shows at most the first 6 content lines and `edit` the first 4 old and
  4 new lines in `tool_detail_lines`
  (`crates/opencode-tui/src/components/session_tool.rs:1140-1200`).
- When a tool has no purpose-built detail renderer, the argument preview falls
  back to the first raw argument line, which for JSON-shaped arguments is the raw
  tool JSON (`tool_argument_preview`,
  `crates/opencode-tui/src/components/session_tool.rs:1020-1135`).
- Assistant fenced markdown blocks already render a frame with a language label
  (`╭ <lang> ─…`) but carry no file path
  (`crates/opencode-tui/src/components/markdown/renderer.rs:459-510`).
- Syntax highlighting infrastructure already exists:
  `markdown/code_block.rs` and `markdown/syntax.rs` (syntect-backed).
- Block backgrounds use the general panel color today; the theme defines
  `background_panel` at `crates/opencode-tui/src/theme/mod.rs:71` with concrete
  defaults at `:202` and `:258`. There is no dedicated snippet/code-block
  background token.

## Required change

- Render tool-driven text writes and edits as a snippet card:
  - Header shows the operation and target path, for example `write
    src/lib.rs` or `edit src/lib.rs`.
  - Header shows the language or file type, inferred from the file extension
    when no explicit language is provided.
  - Body shows the written content or the removed/added lines with syntax
    highlighting and the existing add/remove coloring.
- Reuse the existing markdown `CodeBlock`/`syntax` highlighter instead of adding
  a second highlighting implementation.
- For `write` show the actual written content (subject to the existing
  collapse/expand and `/tool-details` toggles), not a 6-line preview.
- For `edit`/`multiedit`/`apply_patch` show the changed hunks with clear old/new
  coloring and the file path(s); for multi-file patches name each file in the
  snippet header.
- Use the parsed tool arguments as the data source. Do not print the raw tool
  JSON when parsed arguments are available; keep raw JSON only as a fallback for
  unknown tools or unparseable arguments.
- Add a theme token for snippet/code-block background (for example
  `code_block_background`) with a lighter grey default than `background_panel`
  in both dark and light presets, and use it for these snippets and assistant
  fenced blocks.
- Assistant fenced code blocks should continue to show the language label; when
  a block comes from a file write, also show the file path.
- Respect the existing terminal-width wrapping, selection/copy, density, and
  tool-details behavior.

## Non-goals

- Changing what tools return or how results are stored.
- Reworking source-aware fenced-block copy (`BUG-070` owns that).
- Bash command terminal rendering (`FEAT-056` owns that).
- Re-unifying the general tool render path (`FEAT-055` owns that); this card
  layers the snippet presentation on top of it.
- Streaming/live-updating file content while a write is in flight.

## Done when

- `write`, `edit`, `multiedit`, and `apply_patch` calls with text content render
  a snippet showing the file path and language/file type, with syntax
  highlighting and no raw tool JSON.
- Assistant fenced code blocks and file-write snippets use a lighter grey
  background from a dedicated theme token, consistent across dark and light
  presets.
- Add/remove lines in edits remain visually distinguishable, and long content
  still wraps to the pane width.
- Toggling `/tool-details`, collapsing/expanding, and selecting/copying still
  behave as before.
- Tests cover: path and language extraction from write/edit arguments, no raw
  JSON in the rendered snippet path, and the snippet background token being
  applied.
- `cargo test -p opencode-tui --lib`, `cargo fmt --all -- --check`, and
  `cargo clippy -p opencode-tui --all-targets` pass.

## Recommended verification

- `ort-build`, then run a session that writes a Rust file, edits a Python file,
  and applies a patch across two files. Confirm each renders a snippet with the
  correct path, language badge, highlighting, and lighter grey background.
- Ask the assistant to answer with a fenced `bash`, `json`, and `rust` block and
  confirm each keeps its language label and uses the new background.
- Resize the terminal narrow and wide and confirm snippets wrap and remain
  aligned with surrounding transcript blocks.
- Toggle `/tool-details` and collapse/expand a long write and confirm full
  content is available and the raw tool JSON never appears.

## Related Items

- `FEAT-055` Unify and improve tool/script display in the session transcript -
  the render path this card extends.
- `FEAT-056` Bash command display: terminal block with text wrap - adjacent
  tool-display work for shell commands.
- `BUG-070` Selecting a fenced code block copies frame chrome - source-aware
  copy of the snippets introduced here.
- `FEAT-054` TUI color scheme consistency - the theme token for snippet
  backgrounds must follow the active preset.
- `BUG-090` Show the running ORT version instead of the hardcoded date - both
  touch default/header identity and theme presentation.
