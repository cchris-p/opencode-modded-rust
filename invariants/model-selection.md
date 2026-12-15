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
    `BUG-010`, `EPIC-001`
  - Standards `docs/opencode-machine-config.md`,
    `invariants/opencode-config-centralized.md`

This document distinguishes **current implemented invariants** from a **decided
target policy** that is not yet implemented. The target section is a plan, not a
description of shipped behavior.

## Current Invariants (implemented)

### The product default is product-owned, not inherited from vanilla
- Rule: ORT's default chat model is the compiled constant `DEFAULT_MODEL`
  (`opencode-go/deepseek-v4.1-flash`). The `model` key loaded from the global
  config is discarded after the global stage; ORT does not read vanilla's
  `~/.local/state/opencode/model.json`.
- Why it matters: a vanilla-generated global config (often OpenRouter) must not
  silently become the Rust product's default (`BUG-011`, `BUG-081`).
- Evidence: `loader.rs:23`, `loader.rs:216-223`; `BUG-081` correction.
- Exceptions: none.
- Drift: `invariants/providers.md` states the product default is independent of
  vanilla config, but the mechanism is a compiled constant, not the centralized
  base file. See the target policy below.

### Resolution order is fixed
- Rule: the effective model is resolved in this order: (1) `OPENCODE_TUI_MODEL`
  when set, else (2) a resumed session's newest recorded model, else (3)
  workspace `opencode.json{,c}`/`.opencode`, else (4) the product default.
  Config-file precedence is global (model discarded) → `OPENCODE_CONFIG` →
  `OPENCODE_CONFIG_CONTENT` → project `opencode.json{,c}` → `.opencode` →
  managed `/etc/opencode`.
- Why it matters: the selection source must be deterministic and explainable in
  `Settings > Provider`.
- Evidence: `routes.rs:9559` (`effective_provider_setup_with_tui_model`),
  `loader.rs:216` (`load_all`), `app.rs:4907` (`apply_session_model`).
- Exceptions: a model-only `OPENCODE_CONFIG_CONTENT` payload is ignored when
  `OPENCODE_CONFIG_DIR` is the protected global dir (`loader.rs:425`).
- Drift: none.

### A tracked workspace config may pin the default; the runtime overlay may not
- Rule: when a workspace ships a tracked `opencode.jsonc` **and** a sibling
  `opencode.json`, the `model` key in `opencode.json` is ignored; all other keys
  (permission grants, etc.) still merge. A workspace with only `opencode.json` is
  honored normally.
- Why it matters: a stale machine-local pin must not silently shadow the fleet
  default (`BUG-081`).
- Evidence: `loader.rs:169-184` plus
  `runtime_overlay_model_does_not_override_tracked_jsonc` and
  `runtime_overlay_model_does_not_override_product_default` tests.
- Exceptions: `opencode.json`-only workspaces intentionally pin their own model.
- Drift: `docs/provider-setup.md:30` still describes `json`→`jsonc` ordering
  without the overlay exception.

### A resumed session runs on its recorded model
- Rule: each assistant turn persists `model_provider`/`model_id`; resuming a
  session (`--continue`/`--session`/attach, or a server prompt that omits
  `model`) uses the newest recorded model. An explicit `--model` /
  `OPENCODE_TUI_MODEL` overrides the restore for that invocation.
- Why it matters: continuation must not silently switch models (`BUG-099`).
- Evidence: `app.rs:4907-4933`, `app.rs:6299`
  (`session_model_from_messages`), server session-prompt fallback in
  `routes.rs`; `BUG-099`.
- Exceptions: in-TUI session switching does not re-run `apply_session_model`;
  the active `current_model` is global (`FEAT-015` dev note).
- Drift: none for resume; per-session isolation while switching is incomplete
  (see gaps).

### With no workspace pin and no explicit override, new sessions use the product default
- Rule: absent `OPENCODE_TUI_MODEL`, session restore, and a workspace pin, a new
  session uses `DEFAULT_MODEL`.
- Why it matters: an unconfigured workspace must be predictable.
- Evidence: `routes.rs:9590-9647` (`else` → product default fallbacks),
  `loader.rs:223`.
- Exceptions: managed config or `OPENCODE_CONFIG`/`_CONTENT` may still set a
  model.
- Drift: none.

### The selection source is reported truthfully
- Rule: `Settings > Provider` reports effective provider, effective model, and
  the stage that produced the selection (`product default`, `project config`,
  `config file (OPENCODE_CONFIG)`, `environment`, `.opencode`, `managed`).
- Why it matters: overrides must be visible, not implicit.
- Evidence: `loader.rs:30-35` (`MODEL_SOURCE_*`),
  `routes.rs:9559-9647`, `settings.rs:331-400`.
- Exceptions: an inherited `OPENCODE_TUI_MODEL` can make the server report a
  model the launched `ort` did not intend (`BUG-081` environment note).
- Drift: `docs/provider-setup.md:20` claims the picker "becomes the default for
  new sessions and future runs"; the overlay rule defeats that in tracked-`jsonc`
  workspaces.

## Decided Target Policy (approved direction; enforcement pending `FEAT-099`)

These are the owner's stated expectations. They are not yet fully implemented and
must not be read as current behavior.

### T1 — One source for the fleet default
- Rule: the fleet default model is declared once in the centralized standards
  config (`opencode/opencode.base.json`) and ORT parity-checks its
  `DEFAULT_MODEL` against it; a mismatch fails. A parity guard (test reading
  `$OPENCODE_STANDARDS_DIR` or `~/standards/opencode/opencode.base.json`, skipped
  cleanly when absent) is chosen over build-time codegen so builds do not depend
  on a standards checkout.
- Why: avoids a hand-synced duplicate and a silent split between ORT and vanilla.
- Status: not implemented (constant is manual today).

### T2 — Only a tracked workspace config may pin the default
- Rule: a model override that changes the default for a workspace must live in
  tracked workspace config (`opencode.jsonc`) and be a recorded, intentional pin;
  the runtime overlay (`opencode.json`) may never control the default chat model.
- Why: machine-local files must not shadow the fleet default (`BUG-081`).
- Status: overlay half is implemented; "tracked-only pin" is documented but not
  enforced as the only in-product persistence path.

### T3 — Picker selection is session-scoped
- Rule: choosing a model affects the current session only. It is persisted on
  the session (durable across leave/return and TUI/server restart) and never
  writes config. A separate, explicit, confirmed "set workspace default" action
  writes the tracked `opencode.jsonc` via a comment-preserving top-level `model`
  setter; `d` reset clears that same tracked pin.
- Why: matches the owner's expectation that a per-session choice is not a global
  or workspace default; removes the dead/misleading overlay write (`FEAT-015`
  behavior is superseded by owner approval 2026-12-15).
- Status: not implemented; current picker writes `<workspace>/opencode.json` and
  shows a "saved for new sessions" toast. `jsonc-parser` has no writer, so the
  tracked-config setter is a small new tested mechanism.

### T4 — No ambient default from the environment
- Rule: a launch model is honored only from the invocation's explicit `--model`
  (launcher-scoped), never from an inherited `OPENCODE_TUI_MODEL`,
  `OPENCODE_CONFIG`, `OPENCODE_CONFIG_CONTENT`, or tmux-global value used as a
  default. Explicit per-invocation profiles remain allowed.
- Why: an inherited env var is the recurring cause of "the model follows me into
  every workspace" (`BUG-081`; standards `opencode-config-centralized.md`).
- Plumbing: remove the `OPENCODE_TUI_MODEL` env transport rather than filtering
  it. Thread the launch model explicitly instead:
  `tui --model` → `run_tui(model)` → TUI argument, and `serve --model` on the
  spawned server's argv, stored on `ServerState` and read by
  `effective_provider_setup`. Update the standards `_opencode_rust_exec` to stop
  exporting `OPENCODE_TUI_MODEL` (the `--model` is already in its argv) while
  keeping its `env -u OPENCODE_CONFIG_CONTENT -u OPENCODE_CONFIG_DIR` isolation.
  `OPENCODE_CONFIG` / `OPENCODE_CONFIG_CONTENT` are upstream-compatible inputs
  for providers/permissions, not ORT-owned plumbing, so the variables stay — but
  their `model` is ignored for the chat model (owner decision D1=A, 2026-12-15).
  ORT launch profiles and the colab scripts already pass `tui --model`, so no
  profile breakage is expected.
- Status: not implemented. The inherited `OPENCODE_TUI_MODEL` still wins, and
  `serve` has no model argument, which is exactly why the launcher exports the
  env as a workaround for `BUG-077`.
- Sequencing: ORT explicit-arg plumbing must land before the standards export is
  removed, or `Settings > Provider` regresses to the config default
  (`BUG-077`).

### T5 — Per-session resolution survives in-TUI switching
- Rule: switching to an existing session resolves that session's recorded model
  rather than a single global `current_model`.
- Why: session A's model must not leak into session B.
- Status: not implemented; `apply_session_model` runs only for the initial
  resumed session.

## Known Conflicts Or Gaps

- **`FEAT-015` vs T3 (resolved).** `FEAT-015` deliberately made manual
  selection workspace-level. The owner approved T3 (session-scoped picker +
  explicit tracked-config default, D2=A repointed reset) on 2026-12-15. Record
  the supersession note on `FEAT-015`; do not alter its lane without owner
  direction.
- **`docs/provider-setup.md` drift.** Lines 20 and 28-30 describe project-level
  persistence and `json`→`jsonc` precedence that the runtime-overlay rule
  (`loader.rs:169`) changed. The doc must be reconciled with either the current
  rule or the adopted target policy.
- **Duplicate default.** `DEFAULT_MODEL` (`loader.rs:23`) duplicates
  `opencode.base.json`. There is no automated parity check today.
- **Model-only env suppression is narrow.** A model-only `OPENCODE_CONFIG_CONTENT`
  is ignored only when the config dir is the protected global dir
  (`loader.rs:425`); a command-scoped content payload can still set the model.
  T4 would close this for defaults while keeping explicit profiles.
- **Env removal must land with explicit plumbing.** Deleting the
  `OPENCODE_TUI_MODEL` transport before the server accepts an explicit model
  regresses `BUG-077` (Settings > Provider would report the config default,
  because `prepare_local_tui_server` spawns the server before the TUI sets the
  env). Ship ORT explicit args first, then drop the standards export.
- **Same env pattern elsewhere.** `OPENCODE_TUI_BASE_URL`,
  `OPENCODE_TUI_SESSION`, `OPENCODE_TUI_PROMPT`, and `OPENCODE_TUI_AGENT` share
  the same CLI→TUI env pass and are equally ambient-seedable. Folding them into
  one explicit `TuiLaunch` struct with the model is a recommended follow-up, but
  is outside T4's model-default scope.
- **Setup paths become dead under T3/T4.** `update_global_config` (no callers),
  the model-only env-content suppression, the picker persistence/reset that
  targets the ignored overlay, and the `OPENCODE_TUI_*` env plumbing are removal
  candidates tracked on `FEAT-099`; deletion must respect the explicit-plumbing-
  before-env-removal sequencing.

## Source Index

- Code: `crates/opencode-config/src/loader.rs`,
  `crates/opencode-server/src/routes.rs`,
  `crates/opencode-tui/src/app/app.rs`,
  `crates/opencode-tui/src/components/settings.rs`,
  `crates/opencode-cli/src/main.rs`.
- Tests: `loader.rs` overlay/parity tests, `app.rs`
  `session_model_from_messages_*`, `routes.rs` model-source tests.
- Board: `FEAT-015`, `BUG-010`, `BUG-077`, `BUG-081`, `BUG-099`, `FEAT-078`,
  `EPIC-001`, `FEAT-099` (this plan).
- Docs: `docs/provider-setup.md`, `invariants/providers.md`,
  `invariants/session-durability.md`.
- Standards: `docs/opencode-machine-config.md`,
  `invariants/opencode-config-centralized.md`.
