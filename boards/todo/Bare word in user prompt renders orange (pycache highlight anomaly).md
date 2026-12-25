---
id: "BUG-132"
title: "Bare word in user prompt renders orange (pycache highlight anomaly)"
priority: "P3"
type: "bug"
area: "BUG"
spec: ""
status: "todo"
created: "2026-12-24"
updated: "2026-12-24"
---

# Bare word in user prompt renders orange (pycache highlight anomaly)

## Summary

In an ORT TUI session, the user typed the bare word `pycache` in a prompt
(no emphasis markers, no underscores) and the word rendered **orange** in the
conversation history. The owner reports typing it verbatim as `pycache`; it was
not entered as `__pycache__`.

This card records the anomaly for recurrence. It was not reproduced from the
code path during the first look and the exact trigger is unknown.

## Reported Behavior

- A user prompt containing the plain token `pycache` displayed that single word
  in orange text in the rendered transcript.
- Surrounding words were normal-colored.
- The same prompt text was, per the owner, typed without `__`, `*`, or backticks.

## Evidence So Far

- The stored user message read back from the session store shows plain
  `pycache` (no `__pycache__`), so the orange was not obviously caused by
  stored text carrying markdown emphasis markers.
- User prompts render through `MarkdownRenderer`:
  - `crates/opencode-tui/src/components/session_message.rs:44`
  - `crates/opencode-tui/src/components/session_text.rs:12`
- Orange word sources found in the TUI:
  - Markdown strong: `Tag::Strong` -> `theme.markdown_strong`
    (`crates/opencode-tui/src/components/markdown/renderer.rs:296`). The default
    `opencode` theme maps `markdownStrong` to `darkOrange` `#f5a742`
    (`crates/opencode-tui/src/theme/presets/opencode.json:180`).
  - Semantic highlight file paths use `theme.info`, and only run on
    assistant / parts-empty text (`crates/opencode-tui/src/components/session.rs:1686`,
    `:1723`); a bare `pycache` matches none of its rules
    (`crates/opencode-tui/src/components/semantic_highlight.rs`).
- The auto-generated session title did contain `__pycache__` even though the
  user prompt read back as plain `pycache`, so a model/title normalizer may be
  rewriting `pycache` to `__pycache__`.

## Open Questions

- Did the display path receive the literal `pycache`, or an auto-corrected
  `__pycache__` from the prompt editor, a plugin, or the session-title source?
- Which theme was active when it was observed? `markdownStrong` is orange in
  `opencode` but not in every preset.
- Was `semantic_highlight` enabled, and was the orange in the user prompt or in
  a title/sidebar surface that also renders markdown?

## Next Steps / What To Capture If Seen Again

- Screenshot the orange word and its surrounding message.
- Record the active theme and whether semantic highlighting is on.
- Copy the exact prompt and the raw stored message text (for example via the
  session store) to check for hidden `__` / `*` delimiters.
- Note whether the orange appears in the user prompt, the assistant reply, or a
  session title, since each has a different render path.
