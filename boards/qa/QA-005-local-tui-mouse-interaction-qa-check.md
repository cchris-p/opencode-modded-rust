---
id: "QA-005"
title: "Add a local TUI mouse-interaction QA check (message click, actions, fork) so mouse bugs are caught before prod deploy"
priority: "P1"
type: "feature"
area: "QA"
spec: "docs/qa-self-qa.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# Add a local TUI mouse-interaction QA check

## Summary

Extend the ORT self-QA suite with a real-TUI mouse check that drives a plain
click on a transcript message, a click on a Message Actions row, and a click on a
fork entry, asserting the resulting state. This closes the gap that let
`FEAT-095` merge with broken mouse behavior and forced the user to discover it
only after a prod deploy.

## Why this exists (user report)

> "I fucking hate that I have to wait to deploy to fucking prod again to test.
> this is adding to why I am mad."

`FEAT-095` merged with its card still saying "Remaining: runtime/TUI QA" and
only `fmt`/`clippy`/`check` run in CI. The mouse path was never exercised.

## Current state (grounded)

- `scripts/qa/ort-qa.sh` already registers real-TUI checks driven over tmux/pty
  (`tui-interrupt`, `tui-question-pause`, `tui-settings-back`,
  `tui-thinking-hidden`) against a deterministic mock provider on an isolated
  HOME/DB (`scripts/qa/ort-qa.sh`, `scripts/qa/ort-qa-tui-*.sh`,
  `scripts/qa/ort-qa-lib.sh`).
- There is no mouse check. Nothing feeds crossterm mouse events (SGR
  `\x1b[<...M/m`) or resolves the rendered row under the pointer.
- `wiki/agent-debugging-without-tui.md` and `.opencode/skills/ort-self-qa/SKILL.md`
  already establish "agent runs QA, not the human."

## Scope

- Add `scripts/qa/ort-qa-tui-mouse.sh` in the same shape as the existing TUI
  checks (isolated HOME/DB, mock provider, built `QA_BIN`, tmux/pty, deterministic
  assertion, self-teardown).
- Seed a session long enough to require scrolling so the check exercises the
  `BUG-106` window offset (scroll to bottom, click a visible earlier message).
- Drive the mouse sequence: click message -> assert Message Actions visible;
  click Fork -> assert Fork dialog visible; click an entry -> assert a new
  session exists and is active. Also assert the source session still exists and
  the new one is titled `(fork #N)`.
- Register it in `ort-qa.sh` (`--list` + dispatch) and document it in
  `docs/qa-self-qa.md`.
- Keep it model-agnostic (mock provider) and bounded (timeout + teardown).

## Non-goals

- Replacing manual exploratory QA.
- Testing keyboard paths already covered elsewhere.
- CI wiring (follow-up if the tmux harness is not CI-safe).

## Done when

- `scripts/qa/ort-qa.sh tui-mouse` runs locally and fails on the current
  `BUG-106`/`BUG-107` code, then passes after they are fixed.
- It asserts: menu opens on a scrolled click, a menu item fires on click, fork
  creates + switches to a `(fork #N)` session, source session retained.
- No orphaned server/mock/tmux process remains after the run.

## Related items

- `BUG-106`, `BUG-107` (must be caught by this check)
- `QA-003` (ORT self-QA suite)
- `FEAT-095` (merged without this coverage)

## Work log (2026-12-13)

- Added `scripts/qa/ort-qa-tui-mouse.sh` (tmux + raw SGR mouse events, isolated
  HOME/DB, mock provider, self-teardown) and registered `tui-mouse` in
  `scripts/qa/ort-qa.sh` (`--list`, dispatch, `all`); documented in
  `docs/qa-self-qa.md`.
- Asserts: scrolled click opens the correct Message Actions; click Fork opens the
  Fork Session dialog; click an entry creates a `(fork #N)` session, retains the
  source, and switches the active view (verified by the prefilled prompt while
  the fork excludes that message).
- Red/green proof: FAILS on the pre-fix binary ("Message Actions did not open on
  a scrolled message click"), PASSES after BUG-106/BUG-107.

## Closeout (2026-12-13)

- Merged in PR #272 (merge commit `8cdd36f`). The `tui-mouse` check is registered in `scripts/qa/ort-qa.sh` (`--list`, dispatch, `all`) and documented in `docs/qa-self-qa.md`; it remains the local gate for future TUI mouse changes. Card done.
