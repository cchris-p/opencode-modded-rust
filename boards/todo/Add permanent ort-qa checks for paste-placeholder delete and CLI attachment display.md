---
id: "QA-006"
title: "Add permanent ort-qa checks for paste-placeholder delete and CLI attachment display"
priority: "P2"
type: "feature"
area: "QA"
spec: ""
status: "todo"
created: "2026-12-27"
updated: "2026-12-27"
---

# Add permanent ort-qa checks for paste-placeholder delete and CLI attachment display

## Summary

`TUI-005` (paste placeholder atomic delete) and `CLI-022` (CLI task view hides
attachment contents) were verified with ad hoc, agent-driven integrated checks
that drove the real merged binary. Those checks are not part of
`scripts/qa/ort-qa.sh`, so the behaviors have no permanent regression net.

Add two checks to the ORT self-QA suite and register them in the entry point.

## Checks to add

### `scripts/qa/ort-qa-tui-paste-delete.sh`

- Start an isolated server + deterministic mock provider
  (`source scripts/qa/ort-qa-lib.sh`), create a session, and attach the real TUI
  in a tmux pty (`attach <url> -s <sid> --dir <workspace>`), same pattern as
  `ort-qa-tui-interrupt.sh`.
- Send a bracketed paste of >= 3 lines, e.g.
  `tmux send-keys -l $'\e[200~alpha\nbeta\ngamma\e[201~'`.
- Assert the pane renders `[Pasted ~3 lines]`.
- Send one `BSpace` and assert the pane contains no `[Pasted` text (not even the
  old partial `[Pasted ~3 lines`).
- Repeat the delete direction with `Home` + `DC` (Delete) if feasible.

### `scripts/qa/ort-qa-cli-attachment-display.sh`

- Start the isolated server + mock provider and a session.
- POST `/session/{id}/prompt` with a `file` part
  (`file://<workspace>/README.md`, `text/plain`) whose body is a unique sentinel
  string.
- Run `$QA_BIN task view --server <url> --session <id>`.
- Assert the human output contains the typed prompt and `[PLAIN] README.md` and
  does not contain `Called the Read tool`, the sentinel body, or
  `system-reminder`.
- Run `task view --json` and assert the raw payload still contains
  `"synthetic": true` and the sentinel body.

## Registration

- Add cases to `scripts/qa/ort-qa.sh` (`paste-delete`, `cli-attachment-display`),
  add them to `list_checks`, and include both in `all`.
- Keep the scripts bash + `ort-qa-lib.sh` + mock provider only; no operator
  HOME/DB.

## Acceptance

- `scripts/qa/ort-qa.sh paste-delete` and
  `scripts/qa/ort-qa.sh cli-attachment-display` pass on a current `development`
  build.
- `scripts/qa/ort-qa.sh --list` documents both checks.
- Each check leaves no orphaned server/mock/tmux process.

## Why these were ad hoc

`TUI-005` and `CLI-022` were landed as focused fixes; the QA runs used temporary
scripts in `/tmp` rather than growing the harness in the same PR. This card makes
that coverage durable.

## Related Items

- `TUI-005` Paste placeholder atomic delete (done; ad hoc pty check passed).
- `CLI-022` CLI task view attachment display (done; ad hoc mock-server check
  passed).
- `scripts/qa/ort-qa.sh`, `scripts/qa/ort-qa-lib.sh`,
  `scripts/qa/ort-qa-tui-interrupt.sh`.
