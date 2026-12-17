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

> **Historical note (`STD-234`, 2026-12-16):** the launcher profiles named
> below (`odn`/`ort-deepseek-novita`, `ortsel`) were removed. Only `ort`
> (cloud/fleet default), `orti` (Jasper local Qwen4 Uncensored), and `ortii`
> (OIZG local Qwen4 Uncensored) exist; use `--model <provider>/<model>` for
> other models. See standards `invariants/launcher-aliases.md`. QA evidence
> below is historical.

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

## QA Correction - 2026-12-04 (two prior claims were wrong; stale pin removed; verified)

The earlier "QA verification - 2026-12-04 (NOT fully working)" section contains
two factually **wrong** claims. They are corrected here with the evidence, and
the actual machine-local fix and verification are recorded.

### Claim 1 (WRONG): "`opencode.json` no longer contains a `model` pin"

False at recheck time. Only the tracked `opencode.jsonc` pin was removed by
`7573f04`; the gitignored machine-local
`/home/matrillo/apps/opencode-modded-rust/opencode.json` had the stale pin again:

```text
$ cat opencode.json
{
  "$schema": "https://opencode.ai/config.json",
  "model": "deepseek/deepseek-flash",
  "permission": {
    "external_directory": {
      "/home/matrillo/.config/opencode/*": "allow",
      "/home/matrillo/.local/state/opencode/*": "allow"
    }
  }
}

$ opencode-modded-rust debug config | grep '"model"'
  "model": "deepseek/deepseek-flash"
```

Because project config outranks the product/fleet default (`BUG-010` /
`FEAT-015` precedence: project `opencode.json` > `opencode.jsonc` > product
default), a bare `ort` in this workspace resolved `deepseek/deepseek-flash`
instead of `opencode-go/deepseek-v4.1-flash`.

Provenance of the re-pin: the file is rewritten by `FEAT-015`
`persist_model_selection` (`Settings > Provider` / model-cycle dialog ->
`PATCH /config` -> `update_config`) and by permission-grant writes, both of which
preserve sibling keys. A manual model selection therefore re-adds `model`; that
is expected FEAT-015 behavior, not a code regression, but it means a one-time
delete is not permanent if a model is later selected.

### Claim 2 (WRONG): "`~/.local/state/opencode/model.json` ... the launch-time/persisted model path ... can still override the product default"

False. ORT does not read `~/.local/state/opencode/model.json`; that file is
**vanilla OpenCode** state. There are no references to `model.json`, `recent[0]`
or that path anywhere in the ORT crates. ORT's model resolution is exactly:

1. `OPENCODE_TUI_MODEL` when set (the TUI `--model` / profile launcher), else
2. the loaded workspace `model` (`opencode.json`, then `opencode.jsonc`), else
3. the product default `opencode-go/deepseek-v4.1-flash`
   (`crates/opencode-server/src/routes.rs` `effective_provider_setup_with_tui_model`).

So the `model.json` observation was irrelevant to ORT and did not explain the
override. The real causes of the observed non-default model were:

- the stale project `model` pin above, and
- a separate session launched explicitly through the `odn` /
  `ort-deepseek-novita` profile (`tui --model novita-ai/deepseek/deepseek-r1-0528`),
  which sets `OPENCODE_TUI_MODEL` and is an intentional non-default profile.

That explicit profile's model returned `403 ACCESS_DENY` on this host; that is a
credential/plan problem for the profile, not the default-model path.

### Fix applied (this machine)

- Removed only the `model` key from the gitignored machine-local
  `opencode.json`, preserving its `permission.external_directory` grants.
- The tracked `opencode.jsonc` already had no `model` (`7573f04`), and no other
  config source pins a model for this workspace.

### Verification (this machine)

- Clean temp workspace, installed binary: `debug config` ->
  `"model": "opencode-go/deepseek-v4.1-flash"` (product default intact).
- After removing the pin, this workspace: `opencode-modded-rust debug config` ->
  `"model": "opencode-go/deepseek-v4.1-flash"`.
- Workspace file after the fix (permissions preserved, no model):
  `{"$schema": "...", "permission": {"external_directory": {...}}}`.
- Provider surfaces (`/provider`, `/config/providers`, `auth list`) still include
  `opencode-go` (delivered by `7573f04`; unchanged by this pass).

### Residual

- A later manual model selection re-pins `opencode.json` by design (`FEAT-015`).
  To return to the fleet default use `d` in `Settings > Provider` (reset), or
  avoid selecting a non-default model in this workspace.
- Any session launched with an explicit `--model`/`OPENCODE_TUI_MODEL` (e.g.
  `odn`, `ortsel`) intentionally uses that model and bypasses the default.
- Card may remain in `qa` for the next release/owner check; the default-model
  defect **on this machine** is fixed and verified.

## Release - 2026-12-04 (v0.1.7 shipped; default verified on installed binary)

- The provider-surface allowlist work (#220) and the machine-local pin removal
  shipped in `v0.1.7` (release PR #223, merge `6dc24cb`); all active machines
  verified at that commit.
- The installed `opencode-modded-rust` on this host is now `0.1.7`.
- `debug config` in this workspace resolves `opencode-go/deepseek-v4.1-flash`
  after removing the stale `opencode.json` pin (see QA Correction above).
- Card stays in `qa`; a future manual model selection will re-pin the workspace
  by design (FEAT-015).

## Root cause of the recurring "novita is still the default" on mb1 - 2026-12-04

Owner re-report (the recurring one): on `matrillobase1` a bare `ort`/`opencode`
still launches `novita-ai/deepseek/deepseek-r1-0528` instead of
`opencode-go/deepseek-v4.1-flash`. This was **not** a product/config bug and not
the workspace `opencode.json`. It was a machine-local shell override.

`~/.bashrc` (mb1 only) redefined `ort()` *after* sourcing `opencode-config`:

```sh
# Machine-local override (matrillobase1 only): `ort` launches the Novita AI
# DeepSeek profile by default. Use `ort-deepseek` (or `ortd`) for the native
# DeepSeek provider path. Defined after opencode-config so it wins.
ort() {
  ort-deepseek-novita "$@"
}
```

Because `opencode()` delegates to `ort()`, every bare `ort`/`opencode` on this
host ran the `odn` profile, i.e. `tui --model
novita-ai/deepseek/deepseek-r1-0528`. Confirmed from the live process argv:

```text
opencode-modded-rust tui --model novita-ai/deepseek/deepseek-r1-0528 --port 3188
```

`/config/providers` reported `effective_model=novita-ai/deepseek/deepseek-r1-0528`
with `selection_source=environment (OPENCODE_TUI_MODEL)`. The product default and
the workspace config were never at fault.

This override also violates the centralized-config invariant (machine variance
belongs in the tracked `opencode/host-config.json`, never a hand-edited shell
file) and is why the same report kept resurfacing after every config/precedence
fix.

### Fix applied (this host)

- Removed the `ort()` override block from `~/.bashrc` (backup:
  `~/.bashrc.bak-<timestamp>`), leaving a comment pointing at `odn` for anyone
  who wants the Novita profile explicitly.
- Verified a fresh login shell now defines `ort()` from `opencode-config`:
  `declare -f ort` -> `ort () { omr "$@" }`.

### Provider-menu state on the installed binary (same session)

- Installed artifact is `opencode-modded-rust 0.1.7`
  (`~/.local/share/ort/bin/current` -> `6dc24cb`), which contains the
  allowlist fix.
- Live `GET /provider` ids: `ollama, opencode-go, anthropic, deepseek,
  novita-ai, openai` (opencode-go present).
- Live `GET /config/providers` includes `opencode-go` with 31 models, name
  `opencode-go`; `Settings > Provider` renders the `V1_PROVIDER_IDS` allowlist
  from this response.
- So on v0.1.7 `opencode-go` **is** a selectable provider surface. The reason it
  looked absent/defaulted-away was the `.bashrc` override selecting `novita-ai`
  as the active provider/model. With the override removed, a new shell resolves
  the product default.

### Residual / next step

- Existing shells and already-running TUI sessions keep the old override until
  they are restarted or re-source `~/.bashrc`; `exec bash` / a new terminal is
  enough for the launcher.
- If a *new* shell still lands on a non-default model, capture
  `opencode-modded-rust --version`, the TUI argv, and `GET /config/providers`
  before filing again; those three distinguish a stale binary from a config
  pin from a launcher profile.

## Another attempt - 2026-12-05 (runtime overlay must not control the default model)

Owner re-report: a bare `ort` must always resolve
`opencode-go/deepseek-v4.1-flash`; no machine-local / workspace-local config may
silently make Novita AI, DeepSeek Flash, or any other model the default. This has
recurred repeatedly because the "fix" each time was a one-time deletion of a
machine-local file, and the next manual model selection (or launch profile)
re-created it.

Live evidence for this pass:

- Two running TUIs on this host were launched with
  `tui --model novita-ai/deepseek/deepseek-r1-0528` (the now-removed
  matrillobase1-only `.bashrc` `ort()` override). The first prompt and the
  auto-title request both `403 ACCESS_DENY`'d.
- The workspace's gitignored machine-local `opencode.json` again carried
  `"model": "deepseek/deepseek-flash"` (the FEAT-015 persisted-selection
  artifact), which outranks the tracked `opencode.jsonc` and the product default.
- `~/.local/state/opencode/model.json` (`recent[0] = deepseek/deepseek-flash`) is
  vanilla state; ORT does not read it. It is not the cause here.

This attempt makes the control durable in the product instead of relying on
remembering to delete files:

- `crates/opencode-config/src/loader.rs`: when a workspace ships a tracked
  `opencode.jsonc` **and** a sibling `opencode.json`, the `.json` is treated as
  the machine-local runtime overlay and its `model` key is **ignored**. All other
  keys (permission grants, etc.) still merge. The effective chat model then falls
  through to the tracked `jsonc` (if it pins one) or the product default
  `opencode-go/deepseek-v4.1-flash`. A workspace with only `opencode.json`
  continues to be honored normally.
- Tests: `runtime_overlay_model_does_not_override_tracked_jsonc` and
  `runtime_overlay_model_does_not_override_product_default` (the stale runtime
  pin stays on disk but no longer changes the effective model; permission
  siblings still merge).

### Policy consequence (deliberate)

`FEAT-015` persisted a manual selection into the workspace `opencode.json`. Under
the centralized-default policy that file can no longer change the default chat
model; a manual selection still applies to the current session (the TUI sends it
on the prompt) but does not become the persisted fleet default. Changing the
fleet default is done in the centralized config, not a per-repo file. This
directly satisfies "configs should never be local specific."

### Machine cleanup

- Removed the `model` key from this workspace's gitignored `opencode.json`
  (permission grants preserved).
- The matrillobase1 `.bashrc` `ort()` -> `ort-deepseek-novita` override remains
  removed (comment-only); `ort()` resolves from `opencode-config`.

### Verification

- `cargo test -p opencode-config --lib` -> 68 passed (both new tests included).
- `runtime_overlay_model_does_not_override_product_default` asserts the effective
  model is the product default (`opencode-go/deepseek-v4.1-flash` via
  `DEFAULT_MODEL`) when the runtime overlay pins a stale model.
- Live: after rebuilding/restarting, `opencode-modded-rust debug config` in this
  workspace must print `opencode-go/deepseek-v4.1-flash` even though the runtime
  `opencode.json` still contains a `model` key.
