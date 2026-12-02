# Work Log — Does a `question` pause the chat in `ort`?

- **Date:** 2026-12-02
- **Repo:** `opencode-modded-rust` (`development`)
- **Session:** `matrillobase1:ses_dccf33875ffei12eAqAzEEuzzI`
- **Scope:** Investigation only (no implementation). Determine whether presenting a
  `question` parks the chat until the user answers, and if not, open a card.

## Request

> Does a question stop / pause the chat entirely until an answer is given in ort?
> If not, then create a card to make it so (canonical opencode vanilla behavior).

## Investigation

Traced the full ask path from the model tool call to the TUI prompt:

- `QuestionTool::execute` awaits `ctx.question(...)` and only returns the
  model-facing answer summary after the ask resolves:
  `crates/opencode-tool/src/question.rs`.
- The prompt loop awaits each tool call sequentially before issuing another model
  step: `SessionPrompt::execute_tool_calls`
  (`crates/opencode-session/src/prompt.rs:2085`); a `question` call therefore
  blocks the loop.
- The server callback inserts the pending request, broadcasts `question.asked`,
  then awaits its `oneshot` waiter: `question_callback_for` →
  `question_resolution_result(rx.await)` (`crates/opencode-server/src/routes.rs:7156`).
- The callback is installed on **both** runner paths:
  - main prompt: `routes.rs:4720`
  - child/subagent (`prompt_child_subagent`, used by foreground and background
    `run_child_task`): `routes.rs:3598`
- The TUI short-circuits every key into the question prompt while it is open
  (typing, Enter, Esc), so a normal prompt cannot be submitted while a question
  is pending: `crates/opencode-tui/src/app/app.rs:491`.
- The prompt is synced at least every 2s during a run and immediately on
  `session.updated` events (`app.rs:1006`, `app.rs:1155`), so it appears while
  the run is parked.

## Verdict

**Yes — in current `development`, a `question` parks the run.** No second model
step or tool call is issued until the user replies or rejects; on reply the
answers are delivered as the question tool result and the same run resumes.

This behavior is already tracked by **`BUG-056`** ("Session continues instead of
stopping when the question tool is presented to the user",
`boards/qa/session-continues-when-question-presented.md`), fixed in PR #206
(merge commit `ec5c024`, 2026-11-18). The card remains in `qa` because its live
subagent-question check and a "no second provider step" regression test are still
open. No duplicate card was created — a matching card already exists.

## Important caveat found

`ec5c024` is on `development` but **not on `main`** (`origin/main` is 66 commits
behind `origin/development`). The fleet/stable binary is released only from
`main`, so a deployed stable build still exhibits the old non-pausing behavior.
The local `ort` debug binary (built from `development`, 2026-12-01) includes the
fix. If non-pausing is observed on `ort`, confirm the binary is the current
`development` build; if observed on the installed/stable product, the cause is the
unreleased fix, not a new defect.

## Remaining gate / next steps

- Live-verify `BUG-056`: trigger a `question` from a `task` subagent, confirm the
  parent TUI shows "Asked by a subagent", the parent run stays parked, and the
  answer reaches the subagent as the tool result.
- Add the missing regression test asserting no second provider step while an ask
  is unresolved, then promote `BUG-056` per QA.
- Releasing the fix to stable is a normal `development -> main` release, not a
  new card.

## Not done / preserved

- No code changes, no board card changes.
- Unrelated untracked file left untouched:
  `Natural Language Processing with Transformers_ ... .pdf`.
