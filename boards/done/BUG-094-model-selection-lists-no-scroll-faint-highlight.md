---
id: "BUG-094"
title: "Model selection UI: lists do not scroll and selection highlight is nearly invisible"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "done"
created: "2026-12-11"
updated: "2026-12-11"
---

# Model Selection UI Does Not Scroll And Barely Indicates The Selection

## Intake

- Source: owner report (2026-12-11).
- Severity: `P2` — the model picker is hard to use (selection can move off
  screen and is hard to see), but no data loss and a workaround exists (the
  `Ctrl+M` model dialog, or re-opening the screen).
- Product: `opencode-modded-rust` (TUI `Settings > Provider`).

## Reproduction

1. Open `Settings > Provider`.
2. Pick a provider whose model list is longer than the Models panel (for
   example `openai` or `ollama`).
3. Follow the on-screen instructions: `Left`/`Right` to move through models.

Observed:

- The Models list never scrolls. Once the selection passes the visible rows the
  highlight disappears and pressing `Left`/`Right` appears to do nothing.
- Both the Providers and Models menus highlight the selected row with
  `theme.background_element`, which is almost the same shade as the panel
  background, so it is hard to tell which item is selected.
- The `Ctrl+M` "Select Model" dialog has the same faint `background_element`
  highlight.

Expected: the selected row is unmistakable, and the list scrolls so the
selected row is always visible while navigating.

## Root cause

`crates/opencode-tui/src/components/settings.rs`:

- The Providers and Models panels are rendered with a stateless
  `List::new(items)` and no scroll offset, so the list is always drawn from the
  first item. `move_left`/`move_right` only change `selected_model`; nothing
  shifts the viewport, so the selection moves off-screen.
- The selected row style is `fg(text).bg(background_element)`. In dark themes
  `background_element` (e.g. `RGB(45,45,45)`) is nearly identical to the panel
  background, so the only cue is a barely perceptible shade change.

`crates/opencode-tui/src/components/dialogs/model_select.rs` uses the same faint
selected style.

## Fix

- `crates/opencode-tui/src/theme/mod.rs`: added `selection_background()` and
  `selection_foreground()`. The selection background is now `background_element`
  lifted by ~80 per channel on dark themes (deepened on light themes), so the
  focused row stands clearly apart instead of blending into the panel.
- `crates/opencode-tui/src/components/mod.rs`: added the shared
  `selection_style()` (contrast foreground + high-contrast background + bold)
  and the `SELECTION_MARKER` (`▸`) used by every list picker.
- `crates/opencode-tui/src/components/settings.rs`:
  - Providers and Models panels now render through a `scroll_window`, so the
    selected row is always on screen when navigating with `Up`/`Down` and
    `Left`/`Right`; the panel title shows the visible range (`3-12/40`) when the
    list is longer than the panel.
  - Selected rows use `selection_style()` (full-row highlight) plus the `▸`
    marker; the active provider/model still shows `●`/`active`.
  - The Notes panel shows the currently highlighted `provider / model`.
- `crates/opencode-tui/src/components/dialogs/model_select.rs`: the `Ctrl+M`
  model dialog uses the same high-contrast selection style and `▸` marker.

## Merge / Closeout

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/247
- Branch: `fix/BUG-094-model-selection-highlight-scroll`.
- **Merged into `development`** as merge commit `fed557c` (all five checks green:
  check, clippy, fmt, test, native).
- Card is in `qa` for owner visual confirmation of the highlight and scrolling on
  the merged `development` build; move to `done` only after that pass. A
  `development -> main` release is a separate owner decision.

## Verification

- `cargo fmt --all` -> clean.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib` ->
  **291 passed, 0 failed** (adds `scroll_window` coverage, a selection-contrast
  test, and a model-dialog `▸` marker test).
- `ort-build` -> `Finished dev profile` (binary rebuilt from `development`).
- Visual confirmation on the running TUI by the owner is still pending; the card
  holds in `qa` until that pass.

## QA Steps — v0.1.14 (2026-12-11)

Run on the released build (`opencode --version` -> `0.1.14`):

1. Open `Settings > Provider`; select a provider with a long model list (`openai` or `ollama`).
   - The Models panel title shows a visible range (e.g. `3-12/40`) when the list overflows.
   - `Up`/`Down`/`Left`/`Right` keep the selected row on screen (the list scrolls).
2. Confirm the selected row is unmistakable: high-contrast full-row background plus the `▸`
   marker, and the active provider/model still shows `●`/`active`.
3. Repeat in the `Ctrl+M` "Select Model" dialog: it scrolls and uses the same high-contrast `▸`
   selection.
4. Check a light theme as well as a dark theme for readable contrast.

Mark the card `done` once the owner confirms scroll + highlight on the released build, with a
screenshot of the scrolled selection attached.

## Owner QA — 2026-12-11 (v0.1.14)

- Owner visual pass on `0.1.14`: the selection highlight and scrolling are confirmed much improved
  ("much more improved ... I consider it a pass"). Closing as `done`.
