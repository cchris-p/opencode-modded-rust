---
id: "BUG-115"
title: "Remove decorative # prefix and markdown ** markers from the TUI session title header"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-12-16"
updated: "2026-12-17"
---

# Remove decorative # prefix and markdown ** markers from the TUI session title header

## Summary

The TUI session header renders the session title with a decorative ` # ` prefix
(`crates/opencode-tui/src/components/session.rs`). That `#` is not part of the
title and is unnecessary. Session titles can also contain markdown emphasis
from title generation or naming, so the header can display text like
`# **Track...**.` Render the plain title without the decorative `#` and strip
markdown `**` emphasis (and leading heading `#` markers if present).

## Reproduction / evidence

- Owner report (2026-12-16): the TUI title line shows a leading `#`, and a title
  such as `**Track...**` appears as `# **Track...`.
- `SessionView::render_header` formats both narrow and wide header title spans as
  `format!(" # {}", title)` and counts the `" # "` prefix in the width
  calculation (`crates/opencode-tui/src/components/session.rs:393-470`).
- Stored session title is otherwise displayed verbatim; no title display
  sanitizer exists in the TUI.

## Acceptance Criteria

- The TUI session header no longer displays the decorative `#` prefix in either
  narrow or wide layouts.
- Markdown emphasis `**` is stripped from the displayed session title (for
  example `**Track...**` displays as `Track...`), and leading markdown heading
  `#` markers in the stored title are also stripped from the display.
- The stored session title, session rename/edit value, and title generation are
  unchanged; only the rendered TUI title text is cleaned.
- Right-aligned context/cost/tok/s readout still aligns correctly using the
  cleaned title's display width.
- A unit test renders a session whose title includes `**` emphasis and asserts
  the header does not contain the `#` prefix or `**` markers.

## Scope / Non-goals

- Does not change title generation, storage, rename, fork, export, or sharing.
- Does not change the `#` heading syntax inside message transcripts.

## Related Items

- `FEAT-076` — Session title generation parity with vanilla OpenCode
- `BUG-086` — Auto title never retries after first failure

## Dev Notes

Implemented on `bug/BUG-115-tui-title-clean` (temporary worktree).

- Added `session_title_display` in `crates/opencode-tui/src/ui/text.rs` to strip
  markdown `**` emphasis and leading heading `#` markers from displayed session
  titles without changing stored titles or rename input.
- `SessionView::render_header` now renders `" {display_title}"` instead of
  `" # {title}"`, for both narrow and wide headers, and uses the cleaned title
  when reserving width for the right-aligned context/cost/tok/s readout.
- Applied the same display cleanup to the sidebar Session title row and the
  session-list title rows; stored/renamed titles remain unchanged.
- Added unit tests for the sanitizer and a rendered-header test at narrow and
  wide widths with a `**Track the bug**` title (asserts the title renders and no
  `**` or `# ` prefix appears).
- Verification: `cargo test -p opencode-tui` — 329 passed.

## QA Closeout — 2026-12-17

- Owner confirmed the cleaned TUI session title display working on the merged
  `development` build (PR #288, merge `4db62b7`; fix `f3cc5a5`) and directed
  promotion `qa -> done` on 2026-12-17.
- The separately reported token-consumption / `tok/s` header readout regression was
  traced to `FEAT-101` paged message usage, not this title-display change; it is
  recorded on `FEAT-091` and fixed on `development` by `539f9e9` (not yet in
  `main`/v0.1.21).
