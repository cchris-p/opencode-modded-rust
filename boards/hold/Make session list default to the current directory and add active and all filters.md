---
id: "CLI-021"
title: "Make session list default to the current directory and add active and all filters"
priority: "P3"
type: "feature"
area: "CLI"
spec: ""
status: "hold"
created: "2026-12-25"
---

# Make session list default to the current directory and add active and all filters

## Summary

Make `ort session list` default to sessions in the current directory, add a filter for active sessions, and add an explicit way to list all sessions. When the default scope is empty, print a clear message explaining that the command should be run in a directory with existing sessions (or that sessions are empty in this directory).

## Why this exists

`session list` currently shows every session in the local database because the default call is `SessionRepository::list(None, limit)` (`crates/opencode-cli/src/main.rs:5360`; `crates/opencode-storage/src/repository.rs:266`). The local store currently has 136 sessions across many directories, so the default output is dominated by unrelated work.

## Current behavior (investigated 2026-12-25)

- `SessionCommands::List` defines `--max-count`, `--format`, and `--project` (`crates/opencode-cli/src/main.rs:395-403`).
- `handle_session_command` passes `project.as_deref()` straight to `SessionRepository::list`; `None` means no `WHERE` clause, so every session is returned (`crates/opencode-cli/src/main.rs:5356-5367`).
- `--project` filters on `project_id`, not directory. Server-created sessions are all created with project id `"default"` (`crates/opencode-server/src/routes.rs:650-670`), so `--project` does not provide directory scoping today.
- `session.directory` holds the workspace path; `Session::workspace_identity` stores a canonicalized path (`crates/opencode-session/src/session.rs:334-378`). `stats` already uses directory scoping for an empty `--project` (`crates/opencode-cli/src/main.rs:4415-4422`).
- Observed local DB: 136 sessions, all `active`; top directories include `opencode-modded-rust` (52), `software-analysis` (27), `watchdog-dev` (26). All `project_id` values are `default`.

## Required behavior (draft)

- Default: list sessions whose directory is the current directory (canonicalized comparison, falling back to `workspace_identity`).
- Empty default scope: print a clear message, not an empty table. Distinguish "no sessions in this directory" from "no sessions at all" if useful.
- `--active` (name TBD): restrict to active sessions.
- `--all` (name TBD): explicitly list sessions across all directories.
- Keep `--format` and `--max-count` working.

## Open questions (resolve before implementation)

- What does "active" mean: `SessionStatus::Active` (not completed/archived) or a live run state (`idle|busy|queued`)? The current DB has all 136 sessions in `SessionStatus::Active`, so status-based filtering would show nearly everything.
- Exact flag names: `--active` / `--all`, or something more explicit (`--active-only`, `--all-directories`)?
- Should `--active` combine with the default directory scope, and also with `--all`?
- What should happen to the existing `--project` flag: keep as an explicit project-id override, or replace it with directory scoping?
- Should the current-directory default include child/subagent sessions, or only root sessions?
- Exact empty-state wording.

## Non-goals

- Removing `session list` or changing session storage.
- Querying a running server for live run state unless "active" is defined that way.

## Disposition

- **Hold (2026-12-25):** owner wants to try the existing `session list` features first before this change is implemented.