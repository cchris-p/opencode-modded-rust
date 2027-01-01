---
id: "H-040"
title: "Provider fallback UI and run-visibility finishes - Handoff"
status: "complete"
created: "2026-12-27"
updated: "2026-12-28"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["FEAT-111", "FEAT-112", "FEAT-104"]
---

# Provider fallback UI and run-visibility finishes - Handoff

> **Superseded for the fallback portion (2027-01-01).** The owner never
> requested the fallback hierarchy, and it was removed by `BUG-148` (one model,
> hard error). The FEAT-112 run-visibility work stands; the FEAT-111 Settings
> fallback editor is deleted and must not be re-implemented.

## Objective

Finish the two remaining cards from the provider-exclusion/fallback program:

1. `FEAT-111` - edit the fallback hierarchy (selected model + fallback 1 +
   fallback 2) from the TUI Settings surface, persist it, validate it, and show
   the last fallback event.
2. `FEAT-112` - guarantee a run/action accepted on an existing session is always
   visible in the TUI (busy/queued/retry) and that failures are surfaced; fold
   in `FEAT-104`'s `loading` field rather than adding a second signal.

Both are additive UX/observability work on top of already-merged behavior. Do
not redesign the provider bootstrap or the fallback engine.

## Already merged (do not redo)

- `FEAT-109` - **PR #332, merge `5a6464b`**: `disabled_providers` unions across
  config sources; macOS reads the fleet global config at
  `~/.config/opencode/opencode.json` when present; Settings > Provider shows an
  "Excluded by config" line; an excluded provider used by the active model
  returns an explicit error instead of hanging.
- `FEAT-110` - **PR #333, merge `e73cd29`**: `fallback_models` (ordered, up to 2
  after the selected model) + `FallbackProvider`; wired into the server queued
  prompt path and single-shot CLI `run` (including subagents); a switch emits a
  `session.fallback` event and a TUI warning toast.
- Standards `development`: `disabled_providers: ["novita-ai","deepseek"]`
  (`3f9d514`) and `fallback_models:
  ["opencode-go/iceman-contributor-free","anthropic/claude-sonnet-4-6"]`
  (`0ce1de2`). Effective hierarchy for a sail session is
  sail/deepseek-v4.1 -> iceman -> sonnet.
- Verified: fallback E2E (`mistral` invalid key -> `opencode-go` returned `OK`;
  two-fallback chain also `OK`), `cargo test -p opencode-provider --lib
  fallback` (11 pass), `cargo test -p opencode-config`, fmt/clippy clean apart
  from pre-existing warnings.

## Current code map

- `crates/opencode-config/src/schema.rs` - `fallback_models`,
  `disabled_providers` (union), `enabled_providers` (replace).
- `crates/opencode-config/src/loader.rs` - `select_global_config_path()`
  (XDG-preferred global config).
- `crates/opencode-provider/src/fallback.rs` - `FallbackProvider`,
  `FallbackCandidate`, `FallbackSwitch`, `should_fallback`, `MAX_FALLBACKS = 2`.
- `crates/opencode-server/src/routes.rs` - `run_prompt_turn` builds the chain and
  broadcasts `session.fallback`; `session_status` / `SessionStatusInfo`;
  `ProviderSetupInfo.disabled_providers`.
- `crates/opencode-agent/src/executor.rs` - `with_provider_override` +
  `session_id()` (single-shot CLI `run`).
- `crates/opencode-cli/src/main.rs` - `build_fallback_provider`,
  `run_chat_session` (single-shot only), interactive REPL remains un-overridden.
- `crates/opencode-tui/src/event.rs` - `StateChange::FallbackUsed`.
- `crates/opencode-tui/src/app/app.rs` - parses `session.fallback` and shows a
  warning toast; session-status handling already exists.
- `crates/opencode-tui/src/components/settings.rs` - provider settings;
  `filtered_providers`, "Excluded by config" line.
- `crates/opencode-tui/src/api.rs` - `ProviderSetupInfo.disabled_providers`.

## Execution order

One card = one branch = one PR into `development`, merged as soon as locally
verified. QA runs on merged `development`, never on a PR branch. Suggested order:

1. **FEAT-112 / FEAT-104** (lower risk, mostly server + tests) - make run
   visibility and failure surfacing provable, add `loading`.
2. **FEAT-111** (larger TUI surface) - Settings editing + persistence.

They touch different areas (`routes.rs`/`api.rs` vs `settings.rs`/`app.rs`), so
they can be parallelized in separate worktrees if desired, but one PR at a time.

## Card FEAT-112 (+ FEAT-104 loading)

### Required behavior

- A prompt accepted on an existing session is visible in `GET /session/status`
  and the TUI as `busy`/`queued` before the first token.
- A provider/exclusion/model failure produces a visible error in the session and
  a terminal run state - never a silent disappearance or a stuck `busy`.
- Queued/retry/abort transitions are covered by tests.
- `FEAT-104`: add `pub loading: bool` to `SessionStatusInfo` (always
  serialized). `loading = non-idle run AND no pending permission/question in the
  session scope (including descendants)`, computed after the durable
  `session_run_repo` merge. Update the TUI `api.rs` parser and the server docs.

### Implementation notes

- `crates/opencode-server/src/routes.rs`: `session_status`, `SessionStatusInfo`.
- Reuse the existing pending permission/question helpers so self+descendant
  behavior matches the existing routes.
- `crates/opencode-tui/src/api.rs`: mirror the additive field with
  `#[serde(default)]`.
- Failure surfacing already exists (assistant message with `finish_reason=error`
  and `Provider error: ...`; FEAT-109 adds the exclusion reason). Add tests that
  assert a failed turn ends non-busy and leaves a visible error, rather than
  adding a second error channel.

### Acceptance

- [ ] `loading` present for every listed session; true only for non-idle runs
      with no pending input; clears on idle/parked/resolved transitions.
- [ ] Accepted prompt visible as busy/queued before first token.
- [ ] Provider failure -> visible error + terminal state; no stuck `busy`.
- [ ] Tests for idle/busy/queued/retry/abort and the `loading` derivation.

## Card FEAT-111 (Settings fallback hierarchy)

### Required behavior

- Settings exposes `model`, `fallback_models[0]`, `fallback_models[1]` as three
  slots chosen from the selectable model list.
- Persist to the tracked project `opencode.jsonc` when one exists; otherwise to
  the global config path the loader actually reads (`select_global_config_path`).
- Reject duplicates and more than two fallbacks; skip/flag excluded or
  unavailable entries with a visible warning.
- Show the effective chain and the last fallback event (provider failed, reason,
  model that continued) - read from session metadata `last_fallback` and/or the
  `session.fallback` event.

### Implementation notes

- `crates/opencode-tui/src/components/settings.rs` for the UI.
- Reuse `opencode_config::update_config`/`set_project_model_selection` where
  possible; do not hand-write JSON.
- `ModelSelectDialog` (`crates/opencode-tui/src/components/dialogs/model_select.rs`)
  is a static placeholder; prefer the live provider list used by Settings.
- Keep `FEAT-111` read-only display of the last fallback separate from editing.

### Acceptance

- [ ] Three slots editable; persisted to the correct file; reload shows them.
- [ ] Duplicate/over-limit/excluded entries rejected or flagged.
- [ ] Effective chain + last fallback event displayed.
- [ ] Tests cover persistence target selection and validation.

## Known follow-ups (do not expand scope silently)

- The interactive `run` REPL does not install the single-shot fallback override;
  `run "..."` does. Decide separately if the REPL should.
- `FallbackProvider` reports the primary provider id for cost/metadata; the
  actual fallback is surfaced via `last_fallback` / toast, not re-attributed.
- Model-picker inline "why excluded" text: Settings shows it; the picker only
  omits the provider.

## Verification commands

```bash
cargo fmt --all --check
cargo test -p opencode-config
cargo test -p opencode-provider --lib fallback
cargo test -p opencode-server
cargo test -p opencode-tui
cargo check -p opencode-cli -p opencode-server -p opencode-agent -p opencode-tui
```

Do not merge to `main`. Do not leave worktrees behind
(`~/standards/utilities/worktree-audit` must PASS).

## PR / merge plan

- Branch per card from `development`: `feat/FEAT-112-run-visibility` and
  `feat/FEAT-111-fallback-settings`.
- PR base `development`; merge after local verification; delete merged local and
  remote branches; move each card to `qa` with Dev Notes.
- The service-side `loading` change and the Settings change are independent; if
  run in parallel, keep file ownership disjoint (`routes.rs`/`api.rs` vs
  `settings.rs`/`app.rs`).

## Execution Notes

- 2026-12-28: Pass 1 (`FEAT-112` + `FEAT-104` loading) merged to `development`
  in PR #335 (merge `f57dc36`, commit `2028bcd`). `SessionStatusInfo.loading`
  now always serializes and is derived after the durable run-status merge; tests
  cover busy/queued/retry/abort and failure surfacing. `FEAT-112` and `FEAT-104`
  are in `qa` on the merged `development` build.
- 2026-12-28: Pass 2 (`FEAT-111` Settings fallback hierarchy) merged to
  `development` in PR #336 (merge `5b62a06`, commit `cac815c`). Settings now has
  the three-slot Fallback Hierarchy editor with persistence target selection,
  duplicate/limit validation, excluded/unavailable warnings, effective-chain
  display, and last-fallback event display. `FEAT-111` is in `qa` on the merged
  `development` build.
- Handoff complete: all covered cards (`FEAT-112`, `FEAT-104`, `FEAT-111`) are in
  `qa`; `main` untouched; merged branches deleted; worktree audit required to
  pass.
