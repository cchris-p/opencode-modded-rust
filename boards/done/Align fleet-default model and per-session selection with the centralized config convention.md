---
id: "FEAT-099"
title: "Align fleet-default model and per-session selection with the centralized config convention"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "invariants/model-selection.md"
status: "done"
created: "2026-12-13"
updated: "2026-12-16"
---

# Align fleet-default model and per-session selection with the centralized config convention

## Summary

The fleet already has one centralized default-model convention
(`~/standards/opencode/opencode.base.json` + `host-config.json` rendered to
`~/.config/opencode/opencode.json`). ORT's runtime model-resolution and the TUI
picker do not fully honor that convention. This card captures the owner's
expected behavior, the concrete misalignments, and a streamlined plan to make
the product match the convention. It also plans the durable invariants in
`invariants/model-selection.md`.

This is a planning/refinement card. No behavior change may land until the owner
approves the invariant doc and the picker-semantics change below.

## Context recap (for a returning owner)

- The fleet declares defaults once: `~/standards/opencode/opencode.base.json`
  (+ optional per-host `host-config.json`) is rendered by `opencode-config` to
  `~/.config/opencode/opencode.json`. That is the centralized convention.
- ORT today does three things that fight it: (1) uses a compiled
  `DEFAULT_MODEL` instead of the centralized base; (2) lets an inherited
  `OPENCODE_TUI_MODEL` seed a model in every workspace; (3) the TUI picker
  writes `<workspace>/opencode.json`, but the loader ignores that file's
  `model` when a tracked `opencode.jsonc` exists.
- Owner's expected invariant (recorded this session): only a hardcoded workspace
  `opencode.json{,c}` overrides the fleet default; a pick applies to that
  session only (durable across leave/return/restart); no workspace model ⇒ fleet
  default for every new session.
- Approved direction: **T3** (picker is session-scoped; explicit "set workspace
  default" writes the tracked `jsonc`) and **T4** (no ambient env default;
  remove the `OPENCODE_TUI_MODEL` env transport by threading `--model`/`serve
  --model` explicitly). Invariants are in `invariants/model-selection.md`.
- Decisions D1-D3 resolved 2026-12-15 using the recommended option (D1=A,
  D2=A, D3=A). Ready to implement via `handoffs/H-031`.

## Owner expectation (recorded this session)

- The fleet default is declared once for every registered machine by the
  centralized standards config; a workspace inherits it by the standard load
  path, not by a per-machine shell export.
- Only a **hardcoded workspace `opencode.json{,c}`** model may override that
  default.
- A model chosen during a session applies to **that session only** — durable when
  leaving/returning to the session and across TUI/server restarts — and does not
  silently become the default for other sessions or workspaces.
- With no workspace config model, every new session uses the fleet default.

## Current behavior (evidence)

- Precedence at runtime: `OPENCODE_TUI_MODEL` → resumed session's recorded model
  → workspace `opencode.json{,c}` → product `DEFAULT_MODEL`
  (`crates/opencode-server/src/routes.rs:9559`,
  `crates/opencode-config/src/loader.rs:23,223`,
  `crates/opencode-tui/src/app/app.rs:4907`).
- Per-session durability exists: each assistant turn records the model and
  `apply_session_model` restores it on `--continue`/`--session`; the server
  falls back to the recorded model when the request omits `model` (`BUG-099`).
- The TUI picker **persists** the choice by `PATCH /config` →
  `update_config(cwd)` → `<workspace>/opencode.json`, with a
  "saved for new sessions" toast (`crates/opencode-tui/src/app/app.rs:4935`,
  `crates/opencode-config/src/loader.rs:1537`,
  `docs/provider-setup.md:20`).
- When a workspace ships a tracked `opencode.jsonc`, the loader **ignores** the
  `model` key in a sibling `opencode.json` (runtime-overlay rule,
  `crates/opencode-config/src/loader.rs:169`; `BUG-081` "Another attempt").
- ORT does **not** read vanilla `~/.local/state/opencode/model.json`
  (`BUG-081` correction).

## Misalignments

1. **Not actually single-source.** ORT's default is the compiled constant
   `DEFAULT_MODEL = "opencode-go/deepseek-v4.1-flash"`
   (`loader.rs:23`), which duplicates `opencode.base.json`. ORT discards the
   global config's `model` (`loader.rs:223`); the two are aligned only by hand.
2. **Ambient env can become a fleet-wide default.** An inherited
   `OPENCODE_TUI_MODEL`, `OPENCODE_CONFIG`, or non-model-only
   `OPENCODE_CONFIG_CONTENT` can seed a model in every workspace, violating
   "only hardcoded workspace config overrides the default". `BUG-081` records
   this recurring root cause (shell/tmux/profile leak).
3. **The picker is not session-scoped.** It writes workspace config and claims
   "saved for new sessions", but the runtime-overlay rule makes that write inert
   in the common tracked-`jsonc` case. Behavior and copy disagree, and the
   persisted selection is dead config.
4. **In-TUI session switching does not restore the target session's model.**
   `current_model` is global; `apply_session_model` runs only for the initial
   resumed session (`app.rs:417`), so switching sessions within one TUI can send
   the wrong model to an existing session.
5. **Docs drift.** `docs/provider-setup.md:20,28,30` claim project-level
   persistence and `json`→`jsonc` precedence that the overlay rule changed.

## Streamlined approach (proposal)

1. **One source for the fleet default — parity guard.** Add a Rust test that
   reads the centralized base (`$OPENCODE_STANDARDS_DIR` or
   `~/standards/opencode/opencode.base.json`) and asserts `DEFAULT_MODEL`
   matches, skipping cleanly when the file is absent (CI hosts without
   standards). Optionally mirror the same check in
   `opencode-config-drift`. Chosen over build-time codegen so builds never
   depend on a standards checkout.
2. **Session-scoped picker.** `Enter` on a model sets the model for the current
   session only; persist it on the next assistant turn; do not write config.
   Reword the toast to session language.
3. **Explicit "set workspace default" action.** A separate, confirmed action
   writes the **tracked** `opencode.jsonc` (never the ignored `opencode.json`
   overlay). This is the only in-product path to a persistent workspace pin.
   Use a minimal comment-preserving top-level `"model"` setter (replace the
   existing value or insert after the opening `{`; remove the key on reset);
   `jsonc-parser` only parses today — there is no writer.
4. **No ambient defaults — remove the model env plumbing (migrate, do not just
   delete).** Thread the launch model explicitly: `tui --model` →
   `run_tui(model)` → TUI argument, and `serve --model` on the spawned server's
   argv (stored on `ServerState` for `effective_provider_setup`). Delete the
   `OPENCODE_TUI_MODEL` set/read/remove path, which also fixes `BUG-077` at the
   source. Update the standards `_opencode_rust_exec` to stop exporting
   `OPENCODE_TUI_MODEL` (the `--model` already travels in its argv) while
   keeping its `env -u OPENCODE_CONFIG_CONTENT -u OPENCODE_CONFIG_DIR`
   isolation. Keep `OPENCODE_CONFIG`/`_CONTENT` as explicit per-invocation
   profile inputs, never as a fleet default.
5. **Per-session resolution.** On session switch, resolve and send that session's
   recorded model instead of the global `current_model`.
6. **Reconcile docs and invariants** (`docs/provider-setup.md`,
   `invariants/model-selection.md`).

## Implementation notes / risks

- **JSONC write is the main new mechanism.** Tracked workspace config is
  `opencode.jsonc` (may have comments); `jsonc-parser` has no editor/writer.
  The explicit set-default and reset paths need a small, tested, text-level
  top-level `model` setter/remover that preserves comments and other keys.
- **D1 is safe for current ORT profiles.** Verified `_opencode_rust_profile`
  (dolphin/local/qwen4) and the colab-glm/colab-qwen4 scripts all launch with
  `tui --model`; `_opencode_rust_exec` also passes args through. The
  `opencode-use-*` functions set `OPENCODE_CONFIG_CONTENT` for vanilla; under
  D1 ORT ignores its `model` (intended).
- **Cross-repo ordering.** Ship ORT explicit-arg plumbing (`serve --model`, TUI
  arg) before removing the standards `_opencode_rust_exec` export of
  `OPENCODE_TUI_MODEL`, or `Settings > Provider` regresses (`BUG-077`).
- **Tests to update.** `routes.rs` `model_selection_source_tests` and the
  `loader.rs` model-only env-content tests assume the env path; convert them to
  explicit-arg/ignored-model assertions. TUI tests using the env are hermetic
  via `OPENCODE_TUI_MODEL` and must use the new arg.
- **Existing cards.** `BUG-077` is closed by T4's `serve --model`; record the
  link/supersession. `FEAT-015`'s project-level persistence is superseded by
  T3; record the note (do not edit its lane without owner direction).

## Invariant plan

Drafted in `invariants/model-selection.md` (uncommitted, pending owner
approval). It separates **current implemented invariants** from the **decided
target policy** so nothing planned is misrepresented as current.

## Scope

- Model-resolution precedence and the single-source fleet default.
- Picker semantics (session vs workspace) and per-session durability.
- Ambient-env override elimination as an implicit default.
- Settings/selection-source reporting accuracy.
- Docs + invariants reconciliation.

## Non-goals

- Changing the fleet default model value itself.
- Provider auth/catalog work (`BUG-081`, `FEAT-067`).
- Reworking the Ollama endpoint path.
- Per-agent model overrides.

## Likely touchpoints

- `crates/opencode-config/src/loader.rs` (default model, overlay rule, sources)
- `crates/opencode-server/src/routes.rs` (`effective_provider_setup`,
  `patch_config`, session prompt fallback)
- `crates/opencode-tui/src/app/app.rs` (`persist_model_selection`,
  `apply_session_model`, session switching, toast)
- `crates/opencode-tui/src/components/settings.rs`
  (`provider_selection_patch`, model picker)
- `crates/opencode-cli/src/main.rs` (`run_tui`, `spawn_detached_tui_server`)
- `crates/opencode-tui/src/lib.rs` (`run_tui` signature)
- `crates/opencode-server/src/server.rs` (`ServerState` launch-model field)
- `docs/provider-setup.md`
- Standards: `opencode/opencode.base.json`, `opencode-config-drift`,
  `scripts/` parity guard, and `opencode-config` `_opencode_rust_exec` (drop the
  `OPENCODE_TUI_MODEL` export).

## Implementation

- PR #279 (`feature/FEAT-099-parity-and-dead-code`): T1 `DEFAULT_MODEL` parity
  guard against centralized base; removed `update_global_config`; inlined
  `run_model_selection`.
- PR #280 (`feature/FEAT-099-explicit-tui-launch`): explicit `TuiLaunch`
  struct + `serve --model`; removed `OPENCODE_TUI_*` launch env plumbing and
  `resolve_tui_base_url` probe; closes `BUG-077`.
- PR #281 (`feature/FEAT-099-env-config-model-ignored`): D1=A ignores `model`
  from `OPENCODE_CONFIG` / `OPENCODE_CONFIG_CONTENT` while still loading
  providers/permissions; removed model-only env suppression helpers.
- PR #284 (`feature/FEAT-099-session-scoped-picker`): T3/D2/T5 session-scoped
  picker, confirmed `w` tracked-`opencode.jsonc` default + confirmed `d` reset
  via comment-preserving JSONC setter/remover, per-session switching restore,
  removed overlay persistence/`provider_selection_patch`, reconciled
  `docs/provider-setup.md` and `invariants/model-selection.md`.
- Standards PR 5 (`STD-235`, standards commit `c189960`), after release
  v0.1.20 `6634276` was deployed to the fleet: removed the
  `OPENCODE_TUI_MODEL` export/parsing from `_opencode_rust_exec` (keeping
  `env -u OPENCODE_CONFIG_CONTENT -u OPENCODE_CONFIG_DIR`); added ORT
  `DEFAULT_MODEL` vs `opencode.base.json` parity to `opencode-config-drift`;
  updated standards docs/invariants.

## QA Verification (2026-12-16, merged `development` `675ce37`)

- Automated: `cargo fmt --all -- --check`;
  `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace`;
  `cargo test -p opencode-config -p opencode-server -p opencode-tui -p opencode-cli`
  (config 77+5, server 102+3, tui 330, cli 55 passed; native bundle
  `b116e1e87608`).
- Live isolated HOME/XDG server checks:
  - fresh unconfigured workspace reports
    `opencode-go/deepseek-v4.1-flash` / `product default`;
  - inherited `OPENCODE_TUI_MODEL` is ignored by bare `serve`/`tui` launch;
  - `serve --model` and `tui --model openai/gpt-5` report `openai/gpt-5` /
    `launch arg (--model)` (Settings > Provider shows the source; closes
    `BUG-077`);
  - `OPENCODE_CONFIG` and `OPENCODE_CONFIG_CONTENT` `model` ignored while
    instructions still load; tracked `opencode.jsonc` model wins with
    `project config`;
  - TUI picker Enter leaves tracked config untouched and creates no
    `opencode.json`; confirmed `w` writes tracked `opencode.jsonc` preserving
    comments; confirmed `d` clears only top-level `model`; overlay-only reset is
    a no-op and leaves `opencode.json` untouched;
  - session A on `mock/alt-model`, session B on `mock/mock-model`: TUI switching
    sends each session's recorded model, new session uses tracked default
    `mock/mock-model`, resume A after TUI/server restart restores
    `mock/alt-model`, and server prompt without `model` falls back to A's
    recorded model;
  - `opencode-config-drift` exits 0 (`OK: aligned with the centralized config`).
- Standards QA (`STD-235`): `bash -n opencode-config` passes; drift check exits
  0; a fake ORT checkout with a mismatched `DEFAULT_MODEL` exits 1 with
  `DRIFT: ORT DEFAULT_MODEL ...`; fake-binary launcher test confirms
  `tui --model openai/gpt-5 --port 3999` reaches the binary unchanged with
  `OPENCODE_TUI_MODEL` unset and the config isolation vars unset.
- QA complete; no remaining implementation items.

## Done when

- The fleet default is derived from / parity-checked against the centralized
  base, and a mismatch fails the release.
- Picking a model affects only the current session and survives resume; it does
  not mutate config unless the explicit "set workspace default" action is used.
- A tracked `opencode.jsonc` is the only workspace pin that changes the default,
  and the runtime overlay's `model` stays ignored.
- An inherited env/launcher var cannot seed a default for a bare launch.
- The `OPENCODE_TUI_MODEL` env transport is gone; a direct `tui --model X` with
  no inherited env reports X in `Settings > Provider` (closes `BUG-077`).
- Switching sessions sends/restores that session's recorded model.
- `docs/provider-setup.md` and `invariants/model-selection.md` match the
  implemented behavior.

## Verification

- `cargo test -p opencode-config -p opencode-server -p opencode-tui`.
- Parity test: `DEFAULT_MODEL` == centralized base model (or documented fallback).
- Manual: pick a non-default model in session A, open session B → B keeps its
  own/default model; resume A → A's model; restart TUI → still per-session.
- `env -u OPENCODE_TUI_MODEL ort tui --model <ref>` → `GET /config/providers`
  reports `<ref>` with the launch-arg source (no env required).
- Bare launch in an unconfigured workspace → fleet default, with no ambient env.
- `opencode-config-drift` exits 0 on this host.

## Related items

- `BUG-081` — recurring fleet-default override (shell/workspace/mini-pin).
- `FEAT-015` — manual selection persistence (project-level; superseded in part
  by the overlay rule; this card revisits its semantics).
- `BUG-099` — resume restores the session's recorded model.
- `BUG-077` — `--model` not visible to the spawned server.
- `FEAT-078` — opencode-go DeepSeek product default.
- `BUG-010` — repo default model/config precedence.
- `EPIC-001` — DeepSeek default-model reliability (now stale default).
- `START-035` — product scope config state and env paths.

## Removal candidates (setup-related)

Verified during planning; disposition noted. None removed yet.

Safe / structural (no behavior dependency):
- `update_global_config` (`crates/opencode-config/src/loader.rs:1559`) — **no
  callers** in the workspace; only mentioned in a board note. Delete.
- `run_model_selection` (`crates/opencode-cli/src/main.rs:1630`) — identity
  wrapper (`fn(...) -> Option<String> { cli_model }`); inline `cli_model` at the
  `Run` dispatch (`main.rs:862`).
- `provider_selection_patch` (`crates/opencode-tui/src/components/settings.rs:805`)
  and the model arm of `persist_model_selection` (`app.rs:4935`) — removed by
  T3. Keep `patch_config`/`update_config` for Ollama host and permission grants.

Removed or repointed by T3 (picker is session-scoped):
- `reset_project_model_selection` (`loader.rs:1607`), `DELETE /config/model`
  (`routes.rs:6364,6395`), `ApiClient::reset_model_selection` (`api.rs`), and the
  Settings `d` reset (`app.rs:4004`). The reset currently targets
  `<workspace>/opencode.json`, whose `model` is ignored whenever a tracked
  `opencode.jsonc` exists (`loader.rs:169`), so it is dead/misleading. Repoint to
  the explicit "set workspace default" action on `opencode.jsonc`, or drop.

Obsolete once T4 forbids an inherited model default:
- `should_ignore_model_only_env_content`, `is_model_only_config_content`,
  `env_config_dir_is_protected_global` (`loader.rs:400-427`) — the special-case
  "ignore model-only global content" logic disappears when model-from-env-content
  is never a default. **Keep** `protected_global_config_dirs` (still used by the
  `.opencode` directory-scan guard at `loader.rs:240,713`).
- `MODEL_SOURCE_CUSTOM_CONFIG` / `MODEL_SOURCE_ENV_CONFIG_CONTENT` labels and
  their `record_model_change` calls (`loader.rs:30-35,228-236`) — only if
  `OPENCODE_CONFIG`/`_CONTENT` also stop setting the chat model (policy: only
  `--model` and tracked workspace config). **Cross-repo check required:** the
  colab-glm/colab-qwen4 overlays and `opencode-use-auto` use
  `OPENCODE_CONFIG`/`_CONTENT`; those profiles must pass `--model` before this
  lands.
- `effective_provider_setup` env wrapper + `"environment (OPENCODE_TUI_MODEL)"`
  source string (`routes.rs:9549,9575`) — replaced by explicit `serve --model`
  plumbing (also fixes `BUG-077`).
- `OPENCODE_TUI_BASE_URL` / `_SESSION` / `_PROMPT` / `_AGENT` env set/read
  (`main.rs:1060-1084`, `app.rs:222-245`) and the `resolve_tui_base_url`
  localhost probe fallback (`app.rs:6310`) — replaced by one explicit
  `TuiLaunch` struct passed from the CLI. Optional hardening; not required for
  the model invariants.

Likely-dead fallbacks (verify callers before deleting):
- The Ollama `qwen3:30b` and first-listed-model branches in
  `effective_provider_setup_with_tui_model` (`routes.rs:9595-9620`). In
  production `load_all` always sets `config.model` (product default,
  `loader.rs:223`), so the `config.model == None` fallbacks are unreachable;
  tests may pass a default config, so reduce carefully.

Low value, optional:
- `ProviderSetupInfo.authoritative_path` (`routes.rs:9417,9645`) is always the
  literal `"Settings > Provider"`; the UI could render a constant instead.

## Resolved decisions (owner approved 2026-12-15)

- **D1 = A:** `OPENCODE_CONFIG` / `OPENCODE_CONFIG_CONTENT` keep loading
  providers/permissions but their `model` is ignored; only `--model` (per
  launch) and tracked workspace config set the model. Verified ORT profiles and
  colab scripts already pass `--model`, so no immediate profile breakage.
- **D2 = A:** Repoint the `d` reset to clear the tracked `opencode.jsonc`
  "set workspace default" pin (confirmation required).
- **D3 = A:** Fold all TUI launch env vars (`base_url`, `model`, `prompt`,
  `agent`, `session`) into one explicit `TuiLaunch` struct and drop the
  `OPENCODE_TUI_*` set/read path plus the localhost `resolve_tui_base_url` probe.

## Gates

- **Owner approval required** for the invariant doc and for changing the picker
  from project-level to session-scoped (contradicts `FEAT-015` as shipped).
- Do not change the fleet default value; do not edit `main`.
- Standards-side parity guard and the `_opencode_rust_exec` export removal are
  separate repo changes; coordinate via a `standards` board card. Sequence: ORT
  explicit-arg plumbing first, standards export removal second, or `BUG-077`
  regresses.

## Next agent instructions

**Current state:** Planning card; no code changed. `invariants/model-selection.md`
is drafted and uncommitted.
**Start here:** read `invariants/model-selection.md`, `docs/provider-setup.md`,
`crates/opencode-config/src/loader.rs` (lines 23, 169, 223), and
`crates/opencode-tui/src/app/app.rs` (`persist_model_selection`,
`apply_session_model`).
**First action:** Implementation is ready. Execute
`handoffs/H-031-model-default-per-session-selection-handoff.md` (items:
`FEAT-099`). D1-D3 resolved (A/A/A).
**Do not:** change FEAT-015 behavior beyond the approved session-scoped picker,
or change the fleet default, without explicit owner direction.