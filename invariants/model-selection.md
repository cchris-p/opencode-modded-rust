# Model Selection And Default-Model Invariants

## Scope

Covers how ORT resolves the active chat model for a launch, a new session, a
resumed session, and an in-TUI model pick; how a workspace may override the
fleet default; and how the fleet default relates to the centralized standards
config.

- In scope: default-model provenance, config precedence, runtime-overlay handling,
  per-session model durability, picker persistence semantics, ambient-env
  overrides, and the `Settings > Provider` selection-source report.
- Out of scope: provider auth/catalog contents, Ollama endpoint resolution, and
  per-agent model overrides.
- Sources used:
  - `crates/opencode-config/src/loader.rs`
  - `crates/opencode-server/src/routes.rs`
  - `crates/opencode-tui/src/app/app.rs`
  - `crates/opencode-tui/src/components/settings.rs`
  - `crates/opencode-cli/src/main.rs`
  - `docs/provider-setup.md`, `invariants/providers.md`,
    `invariants/session-durability.md`
  - Board items `FEAT-015`, `BUG-081`, `BUG-099`, `BUG-077`, `FEAT-078`,
    `BUG-010`, `EPIC-001`, `FEAT-099`
  - Standards `docs/opencode-machine-config.md`,
    `invariants/opencode-config-centralized.md`

This document records the implemented policy after `FEAT-099` and notes the few
remaining cross-repo/standards follow-ups.

## Current Invariants (implemented)

### The product default is product-owned, not inherited from vanilla
- Rule: ORT's default chat model is the compiled constant `DEFAULT_MODEL`
  (`opencode-go/deepseek-v4.1-flash`), and a parity test asserts it matches the
  centralized standards base (`opencode/opencode.base.json`, resolved via
  `$OPENCODE_STANDARDS_DIR` or `~/standards/opencode/opencode.base.json`,
  skipped cleanly when absent). The `model` key loaded from the global config is
  discarded after the global stage; ORT does not read vanilla's
  `~/.local/state/opencode/model.json`.
- Why it matters: a vanilla-generated global config (often OpenRouter) must not
  silently become the Rust product's default (`BUG-011`, `BUG-081`), and the
  compiled default must not drift from the fleet base.
- Evidence: `loader.rs` `DEFAULT_MODEL`,
  `product_default_model_matches_centralized_base_config` test; `BUG-081`
  correction; `FEAT-099` PR 1.
- Exceptions: none.
- Drift: none. Optionally mirror the parity check in standards
  `opencode-config-drift` (`FEAT-099` PR 5).

### Resolution order is fixed
- Rule: the effective model is resolved in this order: (1) an explicit launch
  `--model` (threaded into the TUI and the spawned `serve --model`), else (2) a
  resumed or switched session's newest recorded model, else (3) the loaded
  workspace/project config model (`opencode.jsonc`, `.opencode`, managed) with
  the runtime-overlay rule below, else (4) the product default. Config-file
  precedence is global (model discarded) → `OPENCODE_CONFIG` (model ignored) →
  `OPENCODE_CONFIG_CONTENT` (model ignored) → project `opencode.json{,c}` →
  `.opencode` → managed `/etc/opencode`.
- Why it matters: the selection source must be deterministic and explainable in
  `Settings > Provider`.
- Evidence: `routes.rs` `effective_provider_setup_with_launch_model`,
  `loader.rs` `load_all`, `app.rs` `apply_session_model`,
  `SessionState.launch_model`.
- Exceptions: an inherited `OPENCODE_TUI_MODEL` is not read at all; `--model`
  is the only launch-model transport.
- Drift: none.

### A tracked workspace config may pin the default; the runtime overlay may not
- Rule: the only in-product way to change a workspace default is the explicit,
  confirmed "set workspace default" action (`w` in `Settings > Provider`), which
  writes the top-level `model` key in tracked `opencode.jsonc` with a
  comment-preserving setter (creating the file if absent). `d` (confirmed)
  removes only that top-level key. When a workspace has both tracked
  `opencode.jsonc` and a sibling `opencode.json`, the runtime overlay's `model`
  key is ignored while all other keys (permission grants, etc.) still merge. A
  workspace with only `opencode.json` is honored normally.
- Why it matters: a stale machine-local pin must not silently shadow the fleet
  default (`BUG-081`), and the picker must never write the ignored overlay.
- Evidence: `loader.rs` `load_project` overlay rule,
  `set_project_model_selection`, `reset_project_model_selection`,
  `set_top_level_model_in_jsonc`, `remove_top_level_model_in_jsonc`, and their
  tests; `FEAT-099` PR 4.
- Exceptions: `opencode.json`-only workspaces intentionally pin their own model.
- Drift: none.

### A resumed or switched session runs on its recorded model
- Rule: each assistant turn persists `model_provider`/`model_id`. Resuming a
  session (`--continue`/`--session`/attach) or switching to an existing session
  inside the TUI restores the newest recorded model; a server prompt that omits
  `model` falls back to the session's recorded model too. An explicit launch
  `--model` overrides the restore for that invocation. Switching to a session
  without a recorded turn uses the current workspace/launch default.
- Why it matters: continuation and session switching must not silently switch
  models (`BUG-099`, `FEAT-099` T5).
- Evidence: `app.rs` `apply_session_model` (initial resume and session switch),
  `session_model_from_messages`, server session-prompt fallback in `routes.rs`;
  `BUG-099`; `FEAT-099` PR 4.
- Exceptions: none for resume/switching beyond an explicit launch model.
- Drift: none.

### Picker selection is session-scoped
- Rule: choosing a model in `Settings > Provider` or the model-cycle dialog
  affects the current session only. It is never written to config; the next
  assistant turn persists it on the session, so it survives leaving/returning
  and TUI/server restart. New sessions use the current tracked/default model (or
  launch `--model` when provided).
- Why it matters: a per-session pick must not silently become a workspace or
  fleet default (`FEAT-099` T3; supersedes `FEAT-015` project-level behavior).
- Evidence: `app.rs` `select_session_model` and `set_active_model_selection`;
  `settings.rs` picker Enter path; removal of `provider_selection_patch` and
  overlay model persistence.
- Exceptions: none.
- Drift: none.

### With no workspace pin and no explicit override, new sessions use the product default
- Rule: absent an explicit launch `--model`, session restore, and a workspace or
  managed config model, a new session uses `DEFAULT_MODEL`.
- Why it matters: an unconfigured workspace must be predictable.
- Evidence: `routes.rs` `effective_provider_setup_with_launch_model`,
  `loader.rs` `load_all`.
- Exceptions: managed config or tracked workspace config (`opencode.jsonc`, or
  `opencode.json` when no tracked `jsonc` exists) may still set a model.
- Drift: none.

### The selection source is reported truthfully
- Rule: `Settings > Provider` reports effective provider, effective model, and
  the stage that produced the selection (`product default`, `launch arg
  (--model)`, `project config`, `.opencode config`, `managed config`).
- Why it matters: overrides must be visible, not implicit.
- Evidence: `loader.rs` `MODEL_SOURCE_*`, `routes.rs`
  `effective_provider_setup_with_launch_model`, `settings.rs` summary.
- Exceptions: none; ambient environment model values are ignored.
- Drift: none.

## Decided Target Policy (implemented by `FEAT-099`)

These are the owner's stated expectations and are now implemented in ORT except
for the noted standards follow-up.

### T1 — One source for the fleet default
- Rule: the fleet default model is declared once in the centralized standards
  config (`opencode/opencode.base.json`) and ORT parity-checks its
  `DEFAULT_MODEL` against it; a mismatch fails. The parity guard reads
  `$OPENCODE_STANDARDS_DIR` or `~/standards/opencode/opencode.base.json` and
  skips cleanly when absent, so builds do not depend on a standards checkout.
- Why: avoids a hand-synced duplicate and a silent split between ORT and vanilla.
- Status: implemented (PR 1 test). Optional standards-side mirror in
  `opencode-config-drift` remains.

### T2 — Only a tracked workspace config may pin the default
- Rule: a model override that changes the default for a workspace must live in
  tracked workspace config (`opencode.jsonc`) and be a recorded, intentional pin;
  the runtime overlay (`opencode.json`) may never control the default chat model.
- Why: machine-local files must not shadow the fleet default (`BUG-081`).
- Status: implemented. The explicit confirmed workspace-default action writes
  tracked `opencode.jsonc`; the loader ignores the overlay's `model`; the picker
  no longer writes config.

### T3 — Picker selection is session-scoped
- Rule: choosing a model affects the current session only. It is persisted on
  the session (durable across leave/return and TUI/server restart) and never
  writes config. A separate, explicit, confirmed "set workspace default" action
  writes the tracked `opencode.jsonc` via a comment-preserving top-level `model`
  setter; `d` reset (confirmed) clears that same tracked pin.
- Why: matches the owner's expectation that a per-session choice is not a global
  or workspace default; removes the dead/misleading overlay write (`FEAT-015`
  behavior superseded by owner approval 2026-12-15).
- Status: implemented (PR 4).

### T4 — No ambient default from the environment
- Rule: a launch model is honored only from the invocation's explicit `--model`
  (launcher-scoped), never from an inherited `OPENCODE_TUI_MODEL`,
  `OPENCODE_CONFIG`, `OPENCODE_CONFIG_CONTENT`, or tmux-global value used as a
  default. Explicit per-invocation profiles remain allowed.
- Why: an inherited env var is the recurring cause of "the model follows me into
  every workspace" (`BUG-081`; standards `opencode-config-centralized.md`).
- Plumbing: the `OPENCODE_TUI_MODEL` env transport is removed (along with
  `OPENCODE_TUI_*` launch vars folded into explicit `TuiLaunch`); `tui --model`
  reaches the TUI and `serve --model` is stored on `ServerState` and read by
  `effective_provider_setup`. `OPENCODE_CONFIG` / `OPENCODE_CONFIG_CONTENT`
  remain provider/permission inputs, but their `model` is ignored (D1=A).
- Status: implemented in ORT (PRs 2 and 3; closes `BUG-077`). The standards
  `_opencode_rust_exec` still exports `OPENCODE_TUI_MODEL`; removing that export
  is deferred until PR 2 is deployed to the fleet (PR 5).

### T5 — Per-session resolution survives in-TUI switching
- Rule: switching to an existing session resolves that session's recorded model
  rather than a single global `current_model`.
- Why: session A's model must not leak into session B.
- Status: implemented (PR 4): session-list and child/parent/sibling switches
  apply the target session's recorded model (or the default when it has none).

## Known Conflicts Or Gaps

- **`FEAT-015` supersession.** `FEAT-015` deliberately made manual selection
  workspace-level. The owner approved T3 (session-scoped picker + explicit
  tracked-config default, D2=A repointed reset) on 2026-12-15; the supersession
  note is recorded on `FEAT-015` without changing its lane.
- **Standards export removal (PR 5).** ORT explicit-arg plumbing has landed;
  the standards `_opencode_rust_exec` `OPENCODE_TUI_MODEL` export must only be
  removed after PR 2 is deployed to the machine running the launcher.
- **Standards parity mirror.** `DEFAULT_MODEL` parity is covered by an ORT test;
  mirroring it in `opencode-config-drift` is optional follow-up.

## Source Index

- Code: `crates/opencode-config/src/loader.rs`,
  `crates/opencode-server/src/routes.rs`,
  `crates/opencode-tui/src/app/app.rs`,
  `crates/opencode-tui/src/components/settings.rs`,
  `crates/opencode-cli/src/main.rs`.
- Tests: `loader.rs` JSONC setter/remover and overlay/parity tests,
  `app.rs` `session_model_from_messages_*`, `routes.rs` model-source tests.
- Board: `FEAT-015`, `BUG-010`, `BUG-077`, `BUG-081`, `BUG-099`, `FEAT-078`,
  `EPIC-001`, `FEAT-099`.
- Docs: `docs/provider-setup.md`, `invariants/providers.md`,
  `invariants/session-durability.md`.
- Standards: `docs/opencode-machine-config.md`,
  `invariants/opencode-config-centralized.md`.
