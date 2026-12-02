---
id: "FEAT-085"
title: "Show a Q&A summary box after submitting questions, with an expand-all view of every question and option"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "invariants/option-selection.md"
status: "qa"
created: "2026-12-02"
---

# Show a Q&A summary box after submitting questions, with an expand-all view of every question and option

## Summary

After the user answers a `question` request, the TUI must show a dedicated display box that
summarizes the questions and the answers the user just submitted. The box has an **expand-all**
option that reveals every question in the request together with its full option list, marking which
options were chosen and which were not, so the user can see what they did **not** choose.

This is a post-submit review surface. It does not change how answers are collected, submitted, or
validated.

## Intake

- Source: owner request (2026-12-02).
- Product: `opencode-modded-rust` TUI question flow.
- Requested behavior in the owner's words:

> display box that shows questions and answers directly after the user submits questions. I want an
> expand all questions option to allow user to see all questions asked so they can see what they
> didn't choose.

## Problem / why this exists

Today the question flow is entirely transient. `submit_question_flow` sends the answers and then
drops the flow: `self.pending_question_flow = None; self.question_prompt.close();`
(`crates/opencode-tui/src/app/app.rs:4126-4129`). The review screen that shows a compact
question/answer summary (`open_question_review`, `app.rs:3982-4020`) only exists *before* submit.
Single-question requests skip review entirely and fast-reply, so there is no summary at all.

After submit, the completed `question` tool call falls through to the generic block renderer:
`render_tool_call` only suppresses a `question` card while it is pending
(`crates/opencode-tui/src/components/session_tool.rs:173-179`), and `tool_detail_lines` has no
`question` arm (`session_tool.rs:890`). The result is a generic block whose argument preview is the
first line of JSON and whose body is the model-facing answer text. It does not present the submitted
answers as a readable Q&A record, and it never shows the option set that was offered.

Consequences:

- The user cannot confirm what they submitted after the prompt closes.
- The user cannot see the options they did not pick, because the pending flow's `steps` (which carry
  the options) are discarded on submit.
- There is no durable, scannable record that a question was asked and answered within the transcript.

## Requested behavior

1. **Post-submit display box.** Immediately after a successful reply to a question request, render a
   summary box anchored at the question in the transcript that lists each question and the
   answer(s) the user submitted.
   - One line/entry per question, in the request's order.
   - Show the chosen option label(s); for multi-select, all chosen labels; for a custom/free-text
     answer, the typed text; for a skipped/unanswered question, an explicit `Unanswered` marker.
   - Rejected/dismissed requests should render as `Dismissed` rather than disappearing.
2. **Expand-all questions.** The box offers an **expand-all** control. When expanded, it shows every
   question asked with the **full option list**:
   - Chosen options clearly marked (for example a check/`*` glyph and normal emphasis).
   - Unchosen options shown in a dimmed/plain style so the user can see what they did not choose.
   - Multi-select questions show every selected option, not just the first.
   - Custom answers appear as an extra entry distinct from the listed options.
3. **Collapse.** Expanding is reversible; collapsing returns to the compact question → answer view.
4. **Applies to all request shapes.** Single-question and multi-question requests, single-select,
   multi-select, text/custom answers.
5. **Discoverable and keyboard-usable.** The expand-all control must be reachable with the keyboard
   in addition to a mouse click, consistent with the transcript's existing expand affordances, and
   its hint text must state the real keys (`invariants/option-selection.md`).

## Scope / deliverables

- Add a bespoke `question` rendering path in the transcript render layer
  (`crates/opencode-tui/src/components/session_tool.rs`, alongside the `bash`/`shell` special case)
  instead of falling through to the generic block renderer.
- Render the compact Q&A summary from the request's questions plus the submitted answers:
  - Questions and options: the completed `question` tool call's `arguments` carry the full
    `questions` array (`question`, `header`, `options`, `multiple`, `custom`).
  - Answers: available in the live `PendingQuestionFlow.steps` + `answers` at submit
    (`app.rs:73-97`); decide the authoritative source for replay (see Open questions).
- Add per-question-block expand state and a click/keyboard hit region keyed by tool-call id,
  reusing the existing pattern: `expanded_tool_calls` / `tool_toggle_hits` / `ToolToggleHit`
  (`crates/opencode-tui/src/components/session.rs:41-62`, `:979-990`; introduced by `FEAT-030`).
- Mark selected vs. unselected options; do not hide unselected options in the expanded view.
- Cover rejected/dismissed requests (`reject_question_flow`, `app.rs:4160`) so the record shows the
  questions were dismissed.
- Unit tests for the summary line composition, selected/unselected marking, multi-select, custom
  answers, unanswered entries, and expand/collapse hit mapping.

## Non-goals

- Changing how answers are collected, edited, or navigated before submit (`BUG-058` owns pre-submit
  navigation and is already implemented).
- Post-submit answer revision; matches the deliberate boundary in `BUG-058`.
- Changing the question schema/tool contract or model-facing output (`FEAT-038`), runtime events
  (`FEAT-040`), session-scoped routes (`FEAT-039`), or permissions (`FEAT-043`).
- A global "expand all cards" command; expansion is per question block, reusing the per-call model
  that `FEAT-030` established for terminal output.
- Persisting expansion state across TUI restarts.

## Decisions

- **Answer source for replay.** Render from the persisted transcript: parse the `questions` array
  from the completed tool call's `arguments`, and parse the submitted answers from the tool result
  content. The result content is generated deterministically by `to_model_output`
  (`crates/opencode-tool/src/question.rs`) as
  `User has answered your questions: "Q"="A1, A2", "Q2"="Unanswered". ...`, so answers can be
  anchored per known question. This works in-session and on replay without new cross-crate plumbing.
  Known limitation: an answer label containing the literal separator `, ` is split into two; multi-
  select labels are normally short and comma-free.
- **Placement.** Anchor the box to the completed `question` tool-call block in the transcript
  (persists with history, no new App-side panel state).
- **Default state.** Collapsed compact Q&A by default, with expand-all opt-in.
- **Visibility.** Show the summary even when `show_tool_details` is off. The Q&A box is the record of
  what the user submitted, not incidental tool detail, so it is exempt from the hidden-details early
  return.
- **Interaction.** Reuse the existing per-tool-call `expanded_tool_calls` / `tool_toggle_hits`
  click pattern (header and bottom affordance are clickable). The box is read-only, so it binds no
  bare printable keys.

## Done when

- Submitting a question request immediately shows a summary box listing every question and the
  submitted answer(s) in the transcript.
- The box has an expand-all control; expanded, it lists every question with every option, clearly
  marking chosen vs. unchosen options.
- Expand-all works by mouse and keyboard, and collapses back to the compact view.
- Single-question, multi-question, multi-select, custom/text, unanswered, and rejected requests all
  render correctly.
- The summary persists as a readable transcript record for completed question calls (no longer a raw
  JSON-first-line block).
- `cargo test -p opencode-tui` passes, plus `cargo fmt --all -- --check` and
  `cargo clippy -p opencode-tui --all-targets`.

## Recommended verification

- Unit: build a request with two questions (one multi-select with three options, one custom text);
  assert the compact summary shows the chosen labels and `Unanswered` markers; assert the expanded
  view contains all options with the chosen ones marked and the unchosen ones present.
- Unit: assert expand/collapse hit regions map to the correct question block and toggle state.
- Live: `ort-build`, then `ort`; trigger a two-question request, answer it, and confirm the box
  appears and expand-all reveals the options that were not chosen.
- Live: reject/dismiss a question and confirm the transcript records the dismissal.

## Related Items

- `FEAT-041` TUI question prompt UX parity (done) - introduced the sequential flow and pre-submit
  review screen this post-submit surface complements.
- `BUG-058` Cannot revise question answers (qa) - owns pre-submit navigation/editing; this card is
  explicitly post-submit and read-only.
- `FEAT-038` Question schema and tool contract parity (qa) - the question/option shape rendered here.
- `FEAT-030` Make terminal tool output expandable on click (done) - the per-call
  `expanded_tool_calls` / `tool_toggle_hits` pattern to reuse for expand-all.
- `GATE-002` Gate: question tool full parity (qa) - parent gate for question surfaces.
- `BUG-056` Session continues instead of stopping when the question tool is presented - related
  continuation contract, not render scope.

## Notes

- The completed `question` tool call is already classified as a block tool
  (`session_tool.rs:123-126`), so a bespoke renderer can branch next to the `bash`/`shell` special
  case (`session_tool.rs:184-197`) before the generic argument-preview/tool-detail path.
- `PendingQuestionFlow` already holds `steps: Vec<ApiQuestionPromptInfo>` and
  `answers: Vec<Vec<String>>` (`app.rs:73-84`), and the review screen already builds a compact
  question → answer string (`app.rs:3983-4000`); the new box can reuse that composition and add the
  expanded option view.
- Option selection/rendering must respect `invariants/option-selection.md` (focus vs. mnemonic,
  accurate hint text); the box is read-only, so it should not bind bare printable keys.
## Dev Notes (2026-12-02)

- Added a bespoke completed-`question` renderer in
  `crates/opencode-tui/src/components/session_tool.rs`:
  - `render_question_block` renders the compact Q&A summary (question text with optional header,
    `→ <answer>` / `Unanswered` / `Dismissed`) plus an `Expand all questions` / `Collapse questions`
    affordance.
  - Expanded mode lists every option with `✓` for selected and `·` for unselected (dimmed), and
    surfaces custom/text answers as `✎ <answer>`.
  - Header shows `N/M answered` (or `dismissed` for an errored request).
- Answers are parsed from the persisted tool-result content with
  `parse_question_answers`, anchored by each known question text from the tool-call `arguments`.
  This works for replay as well as the live submit path.
- The question block is exempt from the `show_tool_details == false` early return so the submitted
  Q&A record is always visible in the transcript.
- Reuses the `expanded_tool_calls` / `ToolToggleHit` click pattern by returning
  `collapsible: true`; no new App-side state or keybindings.
- Tests added in `session_tool.rs`: compact summary (unselected options hidden), expanded option
  marking, unanswered handling, hidden-tool-details visibility, dismissed handling, and the answer
  parser for multi-select/unanswered.

## Verification (2026-12-02)

- `cargo fmt --all`
- `cargo test -p opencode-tui` — 256 passed, 0 failed (includes the new question-render tests).
- `cargo clippy -p opencode-tui --all-targets` — no errors; only pre-existing warnings.
- Manual TUI check not performed in this pass.
## Merge closeout (2026-12-02)

- PR #214 merges into `development`; feature branch deleted after merge. Card stays in `qa`
  pending a recorded QA report / live TUI verification.

## Next Agent Instructions

**Current state:** FEAT-085 implemented and merged into `development` via PR #214 (`c5fce00`). Card is in `qa`; no live TUI QA report is recorded yet.
**Start here:** `boards/qa/question-answer-summary-box-with-expand-all.md`, then `crates/opencode-tui/src/components/session_tool.rs` (`render_question_block`, `parse_question_answers`).
**Verify:** `cargo test -p opencode-tui`, then `ort-build && ort`; trigger a two-question request, submit it, confirm the summary box appears and `Expand all questions` shows the unchosen options.
**Known issues:** compact/expanded answer extraction splits multi-select answers on the literal `, `; labels containing that separator would be split. The box is currently hidden behind the separate `show_tool_calls` toggle when tool calls are fully collapsed.
**Gates:** record live QA evidence; then promote to `done`.
**Do not:** merge into or push `main`.
