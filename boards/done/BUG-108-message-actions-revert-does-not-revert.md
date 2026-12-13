---
id: "BUG-108"
title: "Message Actions Revert only records a pending marker; it never undoes messages or file changes"
priority: "P1"
type: "bug"
area: "BUG"
spec: "wiki/v1.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-13"
---

# Message Actions Revert only records a pending marker; it never undoes messages or file changes

## Summary

Choosing **Revert** from Message Actions shows a "Revert pending — no diff
preview available" card but does not revert anything. It does not remove the
selected message (or the messages after it), does not touch files, does not
render the rolled-back chat state, and always has no diff preview. The label and
the success toast ("Message reverted. Prompt restored.") overstate what happens.

Rework of part of `FEAT-095`. This is a safety/correctness issue: a user reading
"undo messages and file changes" will believe code was restored when it was not.

## What Revert does today (grounded)

- TUI posts `POST /session/{id}/revert` with **only** `message_id`
  (`crates/opencode-tui/src/api.rs:1196-1217`,
  `RevertRequest` at `api.rs:419-422`).
- Server maps that straight to `set_revert` with `part_id/snapshot/diff = None`
  (`crates/opencode-server/src/routes.rs:915-936`).
- Backend `set_revert` only stores a marker on the session:
  `self.revert = Some(revert); self.touch();`
  (`crates/opencode-session/src/session.rs:734-737`). It does **not** delete
  messages, truncate history, or apply any file patch.
- The transcript keeps rendering every message and merely prepends a `Revert`
  card (`crates/opencode-tui/src/components/session.rs:870-896`,
  `crates/opencode-tui/src/components/revert_card.rs:13-108`).
- The diff preview is always absent because the request never carries a
  snapshot/diff, so `resolve_diff_preview` returns `None` and the card prints
  "no diff preview available" (`revert_card.rs:90-98`, `:134-140`).
- `handle_revert_message` still sets the prompt to the message text and shows
  "Message reverted. Prompt restored." regardless
  (`app.rs:3398-3423`).

## Impact

- Destructive-sounding action that changes nothing except a metadata marker.
- No way to recover files, and no visual rollback of the conversation.
- The persistent card confuses the session (it sits above the full, unreverted
  transcript).

## Decision required (product)

Pick one and implement it; do not leave the misleading middle state:

1. **Real revert (vanilla parity).** Persist a workspace snapshot before the
   turn, and on Revert apply the reverse patch to files, truncate the session view
   to messages before the selected message, render that rolled-back state, and
   support redo (unrevert). Only this justifies the current label.
2. **Rename + guard.** If real file revert is out of scope for V1, rename the
   action (e.g. "Rewind prompt") and/or remove it, and stop claiming file
   changes are undone. Do not show "Message reverted" when nothing was reverted.

Recommended: option 1 if snapshots already exist; otherwise option 2 now and
file real revert as a follow-up feature.

## Done when (option 1)

- Revert on a selected message restores the workspace files to their state at
  that point and renders the transcript as of that message.
- The diff preview is populated (or an explicit, accurate message replaces it).
- Redo/undo round-trips without data loss; recoverability is verified.

## Done when (option 2)

- The action is renamed/removed and never claims to undo file changes.
- No persistent misleading "Revert pending" card is left behind.
- The prompt-restore behavior, if kept, is described accurately.

## Related items

- `FEAT-095` (source feature, parity failed)
- `FEAT-003` / `FEAT-004` (fork/context modes)

## Decision (2026-12-13): Option 2 — rename + guard

Owner was undecided ("Idk"); chosen safe path: rename/guard now, real revert as a
follow-up feature. Rationale: `Snapshot::track/restore/diff` and a
`RevertManager` already exist in `crates/opencode-session/src/revert.rs`, but the
`/session/{id}/revert` route bypasses them (`set_revert` only stores a marker) and
the TUI never rolls back the transcript. Wiring real revert is a multi-layer
change (server route + worktree + transcript truncation + redo + recovery tests)
that is easy to ship half-correct — the exact failure this card tracks.

## Work log (2026-12-13)

- Message Actions `Revert` renamed to **Rewind prompt**
  (`MessageAction::RewindPrompt`, label "Rewind prompt", description "restore
  this prompt to the input"). It is enabled only for user messages and only sets
  the prompt input to that message's text, showing an accurate "Prompt restored"
  toast. It no longer calls `POST /session/{id}/revert` and creates no marker.
- `/undo` is now also an accurate prompt rewind: restores the last user prompt
  and says "Prompt restored." with no revert marker / file claim.
- The transcript no longer renders a revert card for marker-only state
  (`session.rs` filters revert info to markers that actually carry a non-empty
  diff), so a stale marker cannot paint "Revert pending" over an unreverted
  transcript. A diff-bearing marker still renders its card.
- Tests: message-action items/order updated; marker-only revert renders no card
  while a diff-bearing revert does; `scripts/qa/ort-qa.sh tui-mouse` updated to
  expect "Rewind prompt" and PASSES.
- Real file revert + redo tracked in `FEAT-098`.

## Closeout (2026-12-13)

- Option B (rename/guard) merged in PR #274 (merge commit `b572537`, feature commit `94ef4df`).
- Local QA: marker-only revert renders no card; diff-bearing revert still renders; `tui-mouse` PASSES with "Rewind prompt"; `cargo test -p opencode-tui --lib` (329) green. Real revert tracked in FEAT-098. Card done.


## Deprecation (2026-12-13)

Real file `Revert` is declined (the owner uses Fork/Copy, not revert). The
prompt-restore action that replaced it, "Rewind prompt", was also removed as not
useful. Message Actions now offers **Copy** and **Fork** only. Earlier references
to Jump to / Revert / Rewind prompt above are historical. `FEAT-098`/`FEAT-099`
are archived.
