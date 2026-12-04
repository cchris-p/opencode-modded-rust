---
id: "BUG-081"
title: "opencode-go missing from selectable provider surfaces and workspace pins stale DeepSeek model"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "qa"
created: "2026-12-04"
---

# opencode-go Missing From Selectable Provider Surfaces And Workspace Pins Stale DeepSeek Model

## Intake

- Source: owner report (2026-12-04): on this machine `opencode` keeps using the
  old `deepseek/deepseek-flash` instead of the fleet default
  `opencode-go/deepseek-v4.1-flash`, and `opencode-go` still does not appear as a
  selectable provider.
- Severity: `P1` (the canonical daily-driver provider/model is not selectable and
  the workspace silently overrides the fleet default; a `--model` workaround
  exists).
- Product: `opencode-modded-rust` (provider surfaces + config precedence).

## Reproduction

Run against the installed `v0.1.6` binary in this workspace:

```sh
opencode-modded-rust debug config | grep '"model"'
# "model": "deepseek/deepseek-flash"

opencode-modded-rust auth list | grep -i opencode
# (no opencode-go row)
```

In the TUI, `Settings > Provider` and `GET /provider` / `GET /config/providers`
omit `opencode-go`, even though it is the product default model and a stored
OpenCode Go credential exists in `~/.local/share/opencode/auth.json`.

## Root Cause

Two independent defects combine into the observed behavior.

### 1. opencode-go is the default but is not in any selectable-provider surface

`FEAT-078` made `opencode-go/deepseek-v4.1-flash` the product default and fixed
the transport (`x-opencode-session`), but it never added `opencode-go` to the
hand-maintained provider allowlists. The same class of omission `FEAT-067`
recorded for `novita-ai`:

- `crates/opencode-server/src/routes.rs` `is_v1_catalog_provider` (gates both
  `GET /provider` and `GET /config/providers`) omitted `opencode-go`.
- `crates/opencode-tui/src/components/settings.rs` `V1_PROVIDER_IDS` omitted it,
  so `Settings > Provider` filtered it out.
- `crates/opencode-cli/src/main.rs` `AUTH_ENV_PROVIDERS` omitted it, so
  `auth list` never showed it.
- `crates/opencode-server/src/routes.rs` `provider_auth_status_from_runtime` env
  map and `effective_provider_setup` auth map omitted it.

### 2. Workspace config pins the old DeepSeek model

The product default only applies when no later config source sets `model`
(`BUG-010` / `FEAT-015` precedence: project config outranks global config and
the product default). This workspace pinned it twice:

- tracked `opencode.jsonc` had `"model": "deepseek/deepseek-flash"` (stale since
  before `FEAT-078` changed the default);
- gitignored machine-local `opencode.json` had a `"model":
  "deepseek/deepseek-flash"` entry, the `FEAT-015` persisted-manual-selection
  artifact from when DeepSeek was the default.

Either one alone keeps the effective model on `deepseek/deepseek-flash`
regardless of the fleet default.

## Fix

- Add `opencode-go` to `is_v1_catalog_provider`, `V1_PROVIDER_IDS`,
  `AUTH_ENV_PROVIDERS`, the `provider_auth_status_from_runtime` env map, and the
  `effective_provider_setup` auth map.
- Remove the top-level `model` pin from the tracked `opencode.jsonc` (keep the
  ScopeMux `workspaceIntelligence` experiment profile; it is not the chat-model
  default).
- Remove the stale `model` key from this machine's gitignored `opencode.json`
  while preserving the permission grants.
- Add `provider_catalog_tests` regression coverage asserting the product default
  provider is selectable and a temporarily hidden provider is not.

## Verification

- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-server -p opencode-tui -p opencode-cli` -> clean.
- `cargo test -p opencode-server --lib` -> 82 passed (including new
  `provider_catalog_tests`); `cargo test -p opencode-tui --lib` -> 261 passed.
- Made the two `model_selection_source_tests` hermetic by resolving
  `OPENCODE_TUI_MODEL` at the wrapper and injecting it into
  `effective_provider_setup_with_tui_model`; they now pass even when this
  machine's shell leaks a stale `OPENCODE_TUI_MODEL`.
- Rebuilt `target/debug/opencode-modded-rust` (v0.1.6).
- `opencode-modded-rust auth list` now shows
  `opencode-go  OPENCODE_API_KEY  set`.
- `opencode-modded-rust debug config` in this workspace reports
  `"model": "opencode-go/deepseek-v4.1-flash"`.
- Live server check (fresh local server, `OPENCODE_TUI_MODEL` unset):
  - `GET /provider` ids include `opencode-go`.
  - `GET /config/providers` ids include `opencode-go`;
    `setup.effective_model=opencode-go/deepseek-v4.1-flash`,
    `setup.selection_source=product default`.
- Pending owner QA in the actual TUI `Settings > Provider` screen.

## Environment Note

This machine's shell/agent process can leak a stale `OPENCODE_TUI_MODEL`
(e.g. `novita-ai/deepseek/deepseek-r1-0528`). When present it wins over config
for the *server report*, which is why the provider endpoints can show a
different effective model than `debug config`. It is not set by
`~/standards/opencode-config`, dotfiles, or the tmux server global env here; it
is inherited from the process that launched the session. A plain `ort` launch
(no `--model`) does not set it. If a session still lands on a non-canonical
model, check `env | grep OPENCODE_TUI_MODEL` and relaunch without it.

## Merge / Closeout

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/220
- Merged into `development` 2026-12-04 via merge commit `d3882e9`.
- CI green (fmt, clippy, check, test, native).
- Feature branch `fix/BUG-081-provider-surfaces` deleted locally and remotely.
- Remains in `qa` pending owner QA in the live TUI `Settings > Provider` screen
  and a fleet release/deploy.

## Related

- `FEAT-078` Support OpenCode Go DeepSeek and make it the product default
- `FEAT-067` Add Novita AI to provider settings and auth surfaces (same allowlist gap)
- `FEAT-015` Preserve manually selected model and provider across sessions
- `BUG-010` Repo default model and provider ignored due to config precedence
- `EPIC-001` DeepSeek default-model reliability hardening (now stale: default is opencode-go)

## QA verification - 2026-12-04 (NOT fully working)

Re-checked on this host after PR #220 merged:

- Good: `opencode.json` no longer contains a `model` pin, and the provider surfaces
  (`/provider`, `/config/providers`, `auth list`) include `opencode-go`.
- Problem: a live ORT TUI was launched with an explicit
  `--model novita-ai/deepseek/deepseek-r1-0528` (PID 1776064, port 3189) and produced
  repeated `403 ACCESS_DENY` provider errors instead of using the fleet default.
- The persisted selection `~/.local/state/opencode/model.json` still lists
  `deepseek/deepseek-flash` as `recent[0]`, so the launch-time/persisted model path
  (`FEAT-015` / the `ort` launcher) can still override the product default.

Conclusion: the config-surface and allowlist parts are delivered, but the end-to-end default
is **not verified**. A fresh `ort` with no `--model` must be shown to land on
`opencode-go/deepseek-v4.1-flash`. The stale launch-time selection is a distinct residual
defect; do not mark this card `done` until that path is fixed/verified. Card stays in `qa`.
