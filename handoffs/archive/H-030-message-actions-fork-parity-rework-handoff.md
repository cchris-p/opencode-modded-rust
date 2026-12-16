---
id: "H-030"
title: "Message Actions / Fork parity rework - Handoff"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["BUG-106", "BUG-107", "FEAT-096", "FEAT-097", "BUG-108", "QA-005"]
---

# Message Actions / Fork parity rework - Handoff

## Objective

`FEAT-095` (PR #264, merged `35a98fa`) shipped a Message Actions + Fork flow that
passes lint/unit tests but fails the real mouse path. Owner runtime QA
(2026-12-13) says parity is not achieved. This handoff fixes the actual defects
and adds local coverage so this class of bug never again waits for a prod deploy.

| Order | Item | Role |
|---|---|---|
| 1 | `QA-005` (red) | Add a local real-TUI mouse check that fails on today's code. |
| 1 | `BUG-106` | Click maps to the wrong line on scrolled sessions -> menu never opens. |
| 1 | `BUG-107` | Message Actions / Fork dialogs are not mouse-operable; click just closes. |
| 2 | `FEAT-096` | Grey user message, lighter on hover, selected bg + orange vertical bar. |
| 2 | `FEAT-097` | Hide "Jump to" (intentional parity deviation). |
| 3 | `BUG-108` | Revert is a marker only; decide real revert vs rename/remove. |

`FEAT-095` stays in `qa` (failure recorded) and is only promoted to `done` after
all of the above are merged and verified locally.

## Non-negotiable

- **Local QA before merge, never prod deploy.** Use `ort-build` then
  `scripts/qa/ort-qa.sh tui-mouse` (once QA-005 lands), plus `ort` for a manual
  pass. A green unit test or a merge is not QA.
- Branch from `development`; one logical PR per gate. Run `cargo fmt --all`,
  `cargo clippy`, `cargo check --workspace`, `cargo test -p opencode-tui --lib`,
  and `cargo test -p opencode-server --lib` before each PR.
- No real-time "wait for prod to test." The whole point of Gate 1 is a local
  harness.

## Next agent: start here

1. Read this handoff, `FEAT-095`, and the four new cards in full.
2. Confirm `git branch --show-current` is `development` and the worktree is
   clean.
3. **Gate 1 (test-first):** write `scripts/qa/ort-qa-tui-mouse.sh` (`QA-005`) and
   register it; confirm it **fails** on current `development` (proves the
   `BUG-106`/`BUG-107` root causes). Then fix `BUG-106` + `BUG-107` and confirm
   it passes. Land as one PR (all three), because the check only makes sense with
   the fix and vice versa.
4. **Gate 2:** implement `FEAT-096` + `FEAT-097`; re-run the mouse check.
5. **Gate 3:** resolve `BUG-108`. Ask the owner: real revert or rename/remove.
   Implement the chosen option; do not ship the misleading marker state.
6. After each merge, run `ort-self-qa` and record evidence on the card; keep the
   card in `qa` until its local check passes. Promote `FEAT-095` to `done` only
   when all gates pass.

---

## Gate 1 — mouse flow (`QA-005` red, then `BUG-106` + `BUG-107`)

### Confirmed root causes (do not re-derive from scratch)

- **BUG-106:** `line_to_message` is window-relative (`session.rs:852-863`,
  `:953`); `handle_click` indexes it with an absolute line
  (`session.rs:1011`, `:1047-1050`). Offset breaks whenever
  `window_start_line > 0`. Fix by storing absolute indices or subtracting
  `window_start_line` (bounds-check first), like `copy_rows` (`:960-962`) and the
  hit maps (`:920-933`). Add `scroll_offset > 0` tests.
- **BUG-107:** `App::handle_dialog_mouse` closes the top dialog on any left-down
  (`app.rs:1617-1620`) and never forwards clicks. Add row hit-testing +
  click-to-confirm to `MessageActionsDialog` and `ForkDialog`, close only on
  backdrop clicks, respect `enabled` rows.

### Implementation notes

- Resolve the clicked message with a single coordinate mapping reused by
  click-to-open, hover, and selection (see FEAT-096) to avoid a second source of
  truth.
- Verify the fork path end-to-end locally: menu -> Fork -> entry -> new session
  active, source session retained, title `(fork #N)` (backend already does this
  at `session.rs:489-500`, `:1200-1226`). Note: the TUI does not handle the
  `session.created` SSE event (`app.rs:6491-6548`), so confirm the session list
  is correct after `refresh_session_list_dialog` (`app.rs:4231-4266`); if it
  needs a live refresh, handle `session.created` here or file it.
- **Run the check** with the mock provider on an isolated HOME/DB; assert no
  orphaned `serve`/mock/tmux after exit.

### Done when

- `scripts/qa/ort-qa.sh tui-mouse` fails pre-fix and passes post-fix.
- Clicking a visible message on a scrolled, long session opens the correct
  Message Actions; clicking Fork/entry forks and switches; source session stays.

---

## Gate 2 — affordance + menu (`FEAT-096` + `FEAT-097`)

- Dedicated grey user-message background; lighter on hover; selected background
  + orange vertical bar. Track hover + selected in `SessionView` from
  `MouseEventKind::Moved` and `focused_message`; include both in the render cache
  hash so hover repaints (`session.rs:728-746`).
- Ensure the selected message is exactly the message the menu acts on.
- Drop `JumpTo` from the items built in `open_message_actions`
  (`app.rs:3310-3335`); keep timeline/keyboard jump behavior.
- Re-run the mouse check; visually confirm the bar/hover in a real `ort` session.

### Done when

- User messages are grey; hover lightens; selection shows background + orange bar
  and matches the acted-on message.
- Menu shows Revert, Copy, Fork only.

---

## Gate 3 — revert semantics (`BUG-108`, needs_human)

Decide with the owner, then implement one:

- **Real revert:** persist a snapshot, apply reverse patch, truncate/roll back
  the rendered transcript, populate diff preview, support redo.
- **Rename/guard:** if real file revert is out of scope, rename/remove the action
  and stop claiming file changes are undone; do not leave the "Revert pending"
  marker card above an unreverted transcript.

Do not merge the current marker-only behavior as "Revert."

---

## Out of scope (track elsewhere)

- Drag selection/copy (`BUG-097`).
- Compact fork context and send-to-fork commands (`FEAT-003`, `FEAT-004`).
- Queued-message styling (`BUG-080`) unless the new selection styling
  regresses it.
- CI wiring for the tmux harness (follow-up on `QA-005` if not CI-safe).

---

## Completion (2026-12-13)

All gates merged to `development` and verified locally (no prod deploy):

- Gate 1 — PR #272 (`8cdd36f`): BUG-106, BUG-107, QA-005.
- Gate 2 — PR #273 (`a6f36cc`): FEAT-096, FEAT-097.
- Gate 3 — PR #274 (`b572537`): BUG-108 option B (rename/guard); real revert
  filed as FEAT-098.

`scripts/qa/ort-qa.sh tui-mouse` is the standing local gate and passes on
`development`. FEAT-095 is done; BUG-106/107/108, FEAT-096/097, and QA-005 are
done with recorded local QA.
