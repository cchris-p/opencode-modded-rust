---
id: "BUG-111"
title: "Child task subagent permission asks auto-approve instead of prompting the operator"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/coding-session-behavior.md"
status: "todo"
created: "2026-12-15"
updated: "2026-12-15"
---

# Child task subagent permission asks auto-approve instead of prompting the operator

## Summary

A permission ask raised inside a `task` subagent run is silently auto-approved,
and the parent TUI cannot surface it. Vanilla prompts via the shared
`Permission.Service` (publishing `permission.asked` with the child sessionID)
and the TUI aggregates a session's children's permissions.

Found during the `BUG-084` code-level parity evaluation (2026-12-15).

## Evidence

- Vanilla reference: `$HOME/repos/opencode-modded` branch `dev`, commit
  `f54ce313b99a6661d7758ad042f7a6e05c8e0972`.
  - Child tool context calls `permission.ask({ ..., sessionID: input.session.id })`
    (`packages/opencode/src/session/tools.ts:60,81`) and `Permission.ask`
    (`packages/opencode/src/permission/index.ts:67`) suspends until answered.
  - TUI aggregates child permissions in the parent session view:
    `children().flatMap((x) => sync.data.permission[x.id] ?? [])`
    (`packages/tui/src/routes/session/index.tsx:232-235`).
- ORT:
  - `prompt_child_subagent` installs only
    `.with_ask_question_callback(question_callback_for(...))`
    (`crates/opencode-server/src/routes.rs:4112`); it never installs
    `.with_ask_callback(...)` (main runner does at `routes.rs:5236`).
  - `SessionPrompt` only attaches the tool `ask` callback when provided
    (`crates/opencode-session/src/prompt.rs:2164-2167`), and
    `ToolContext::ask_permission` returns `Ok(())` when no callback is set
    (`crates/opencode-tool/src/tool.rs:619-625`). So any child permission ask
    (e.g. `external_directory`, outside-workspace `bash`/`edit`/`write`) is
    auto-approved.
  - The TUI filters pending permissions to the exact active session
    (`request.session_id == session_id`,
    `crates/opencode-tui/src/app/app.rs:4198-4200`), unlike questions which use
    the descendant-inclusive session route. The server's `list_permissions`
    route is global (`routes.rs:7133`) and has no descendant-scoped variant.

## Impact

Subagents bypass operator approval for permission-gated tools and can access
outside-workspace resources without prompting, which vanilla would prompt for.
This is a consent/safety divergence, not only a display difference.

## Fix direction

Mirror the `BUG-056` option-A pattern already used for child questions:

1. Install a permission callback in `prompt_child_subagent` bound to the child
   session id (evaluate the child's resolved permission ruleset/session overlay
   exactly as the main callback does, then park on the waiter and broadcast).
2. Add a descendant-inclusive session-scoped permissions listing route (or
   extend the TUI to scope permissions like `pending_questions_for_session`),
   and surface "Asked by a subagent" as appropriate.
3. Add regression coverage for a child permission ask (server park + TUI
   prompt + allow/reject propagation to the child tool result).

## Done criteria

- A permission ask inside a `task` subagent parks the child run and surfaces in
  the parent TUI with allow/reject/always controls.
- Rejecting returns `PermissionDenied` to the child tool; allowing resumes.
- Automated QA/test covers the child permission path; no auto-approval remains
  when the merged ruleset says `Ask`.

## Related

- `BUG-056` - child `question` suspend/aggregation (option A); the pattern to
  mirror.
- `BUG-084` - origin of this finding (moved to `done` 2026-12-15).
