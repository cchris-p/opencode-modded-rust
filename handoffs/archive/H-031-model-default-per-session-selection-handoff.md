---
id: "H-031"
title: "FEAT-099 Fleet default model and per-session selection - Handoff"
status: "done"
created: "2026-12-15"
updated: "2026-12-16"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["FEAT-099"]
---

# FEAT-099 Fleet default model and per-session selection - Handoff

## Included Board Items

- `FEAT-099` — Align fleet-default model and per-session selection with the
  centralized config convention (`boards/refinement/Align fleet-default model
  and per-session selection with the centralized config convention.md`).
- Design invariants: `invariants/model-selection.md` (current invariants + T1–T5
  target policy, decisions D1–D3 resolved).

Related (do not fold into this handoff unless asked):
- `BUG-077` — `--model` not visible to spawned server; closed by T4's
  `serve --model` plumbing.
- `FEAT-015` — manual selection persistence (project-level); superseded by T3
  session-scoped picker (owner approved 2026-12-15). Record a note on the card.
- `BUG-081` — recurring fleet-default override; residual env/pin paths resolved
  by FEAT-099.
- `BUG-099` — resume restores recorded session model (already shipped).

## Why This Composition

`FEAT-099` is one coherent policy change (owner expectation: centralized fleet
default; only tracked workspace config may pin it; a picker choice is
session-scoped and durable in the session; no ambient env default). The work
splits cleanly into separable, reviewable PRs along its own code surfaces:
parity/dead-code, explicit TUI launch plumbing, env-config model suppression,
and picker/reset semantics. One handoff keeps the strict merge/ordering between
those surfaces (especially the env removal ordering) explicit.

Owner decisions already made (do not reopen):
- **T3 approved:** picker becomes session-scoped; explicit "set workspace
  default" writes tracked `opencode.jsonc`; never the ignored overlay.
- **T4 approved:** no ambient env default; remove the `OPENCODE_TUI_MODEL` env
  transport by threading `--model` / `serve --model` explicitly.
- **D1=A:** `OPENCODE_CONFIG`/`OPENCODE_CONFIG_CONTENT` still load
  providers/permissions, but their `model` is ignored for the chat model.
- **D2=A:** repoint `d` reset to clear the tracked `opencode.jsonc` model pin.
- **D3=A:** fold all `OPENCODE_TUI_*` launch vars (`base_url`, `model`, `prompt`,
  `agent`, `session`) into one explicit `TuiLaunch` struct; drop the
  `resolve_tui_base_url` localhost probe.

## Dependency Order

1. **PR 1 (T1 + dead code)** — independent.
2. **PR 2 (T4/D3 explicit launch plumbing + BUG-077 fix)** — independent of PR 1;
   must land and ship **before** the standards `OPENCODE_TUI_MODEL` export is
   removed.
3. **PR 3 (D1 env-config model ignored)** — touches `loader.rs`; sequence after
   PR 1 to avoid loader conflicts.
4. **PR 4 (T3/D2 session-scoped picker + JSONC setter + reset repoint + docs)** —
   depends on PR 2 (launch model plumbing for the initial model) and PR 3
   (precedence settled); touches `app.rs`/`settings.rs`/`loader.rs`.
5. **PR 5 (standards repo, separate)** — remove the `OPENCODE_TUI_MODEL`
   export from `_opencode_rust_exec`; optional parity check in
   `opencode-config-drift`. Merge only after PR 2 is deployed to the machine
   running the launcher.

Inferred dependency rationale: PR 3 and PR 4 both alter loader precedence and
tests, so ordering avoids conflicting edits; PR 4's picker uses the PR 2 launch
model arg and is QA'd against the settled model precedence.

## PR Plan

| PR | Board Items | Branch | Why this grouping | Merge rule |
|---|---|---|---|---|
| 1 | `FEAT-099` | `feature/FEAT-099-parity-and-dead-code` | T1 parity guard is small; dead helpers (`update_global_config`, `run_model_selection`) are zero-caller cleanups with no behavior change. | Merge independently when green. |
| 2 | `FEAT-099` (closes `BUG-077`) | `feature/FEAT-099-explicit-tui-launch` | One coupled change: they share the launch-arg transport and removing one without the other regresses `Settings > Provider`. | Merge before PR 5; can land with or after PR 1. |
| 3 | `FEAT-099` | `feature/FEAT-099-env-config-model-ignored` | D1 is a single loader-precedence change plus tests; reviewable alone. | Merge after PR 1; before PR 4. |
| 4 | `FEAT-099` | `feature/FEAT-099-session-scoped-picker` | Picker semantics + JSONC setter + reset repoint share the same persistent-config mechanism; splitting them leaves dead/misleading intermediate states. | Merge after PR 2 and PR 3. |
| 5 | `FEAT-099` (standards card) | standards branch | Cross-repo launcher export removal + optional drift check. | Merge only after PR 2 ships to the fleet; independent of ORT repo merge. |

Every PR title/body must reference `FEAT-099` (and `BUG-077` for PR 2).

## Implementation Notes (anchors)

- **T1 parity guard (PR 1):** `crates/opencode-config/src/loader.rs:23`
  (`DEFAULT_MODEL`). Add a test reading `$OPENCODE_STANDARDS_DIR` or
  `~/standards/opencode/opencode.base.json`; assert `DEFAULT_MODEL` equals
  `.model`; return early (skip) if the file is absent so CI passes. No build-time
  codegen. Optionally ask standards to add the same comparison to
  `opencode-config-drift`.
- **Dead code (PR 1):** `update_global_config` (`loader.rs:1559`) has zero
  callers — delete. `run_model_selection` (`crates/opencode-cli/src/main.rs:1630`)
  is an identity wrapper — inline at `main.rs:862` and update its tests at
  `main.rs:8088-8095`.
- **T4/D3 explicit launch (PR 2):**
  - `crates/opencode-cli/src/main.rs:1044-1085`: stop setting/removing
    `OPENCODE_TUI_*` env vars (`BASE_URL`, `MODEL`, `PROMPT`, `AGENT`,
    `SESSION`). Pass a `TuiLaunch` struct into `opencode_tui::run_tui(...)`
    (`crates/opencode-tui/src/lib.rs:52`; only caller `main.rs:1072`).
  - Server: add `--model` to `Commands::Serve` (`main.rs:147`) and thread it
    through `run_server_command` / `spawn_detached_tui_server` /
    `prepare_local_tui_server`; store on `ServerState`
    (`crates/opencode-server/src/server.rs:117`) and read it in
    `effective_provider_setup` (`routes.rs:9549`). Remove the
    `"environment (OPENCODE_TUI_MODEL)"` source string; use a launch-arg source
    label.
  - TUI: replace env reads at `app.rs:222-245` with the `TuiLaunch` fields;
    remove/replace `resolve_tui_base_url` probe (`app.rs:6310`).
  - Update `model_selection_source_tests` (`routes.rs:7429`) to call the helper
    with an explicit launch model (no env).
- **D1 env-config model ignored (PR 3):**
  - In `load_from_env_content` / custom-config loading, strip/ignore the `model`
    key while still merging providers/permissions. Remove
    `should_ignore_model_only_env_content`, `is_model_only_config_content`,
    `env_config_dir_is_protected_global` (`loader.rs:400-427`); keep
    `protected_global_config_dirs` (used at `loader.rs:240,713`).
  - Remove `MODEL_SOURCE_CUSTOM_CONFIG` / `MODEL_SOURCE_ENV_CONFIG_CONTENT`
    labels/calls if unused; update `model_only_env_content_from_standard_home_config_dir_does_not_replace_product_default`
    test (`loader.rs:1981`) to assert env model is ignored generally.
  - Keep `OPENCODE_CONFIG`/`_CONTENT` provider loading intact.
- **T3/D2 picker + JSONC (PR 4):**
  - Verified: `_opencode_rust_profile` passes `tui --model`, colab scripts pass
    `tui --model`; no profile breakage from D1.
  - New comment-preserving JSONC top-level `model` setter/remover (only
    `jsonc-parser` parsing exists today; no writer). Tests: no existing key,
    existing key, comments, nested keys, trailing comma.
  - Picker `Enter` (`app.rs:1998`, `settings.rs` Enter at `app.rs:4087`) sets
    current session only; remove `persist_model_selection` config write and the
    "saved for new sessions" toast. `provider_selection_patch`
    (`settings.rs:805`) becomes dead — remove. Keep `patch_config` for Ollama
    host + permission grants.
  - Add explicit confirmed "set workspace default" action targeting tracked
    `opencode.jsonc`; repoint `DELETE /config/model` /
    `reset_project_model_selection` (`loader.rs:1607`, `routes.rs:6364`) to clear
    that key. Remove the old overlay-targeted reset behavior.
  - Per-session switching (T5): on switching to an existing session, resolve/send
    that session's recorded model instead of the global `current_model`; keep
    resume restore (`BUG-099`).
  - Reconcile `docs/provider-setup.md:20,28,30` (remove project-persistence and
    `json`→`jsonc` claims; document session-scoped picker, tracked default
    action, env-ignored rule, new resolution order) and update
    `invariants/model-selection.md` statuses.
- **Verify-before-delete (PR 4 or separate cleanup):** Ollama `qwen3:30b` /
  first-model fallbacks (`routes.rs:9595-9620`) — likely unreachable because
  `load_all` always sets `config.model`; tests may pass a default config.
  `ProviderSetupInfo.authoritative_path` is a constant string.

## Merge Target

All implementation PRs in this handoff target `development`.
The purpose is to land dev work there so QA and testing happen on `development`.
This handoff does not define deployment to `main`.

## Merge Strategy

- PR 1 and PR 2 may merge independently in either order.
- PR 3 must merge after PR 1 (shared `loader.rs`).
- PR 4 must merge after PR 2 and PR 3; do not batch PR 4 with PR 2/PR 3 to keep
  the picker/reset semantics reviewable.
- PR 5 (standards) is blocked on PR 2 being deployed to the fleet; it is not a
  prerequisite for PRs 1–4.
- Batch merging is only acceptable for PR 1 + PR 2 if both are green and the
  reviewer wants a single landing; otherwise merge one at a time.

## QA Notes

Run QA from `development` after each merge (owner/agent `ort-self-qa`; no prod
deploy required):

- `cargo fmt --all -- --check`; `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace`;
  `cargo test -p opencode-config -p opencode-server -p opencode-tui -p opencode-cli`.
- Fresh unconfigured workspace, bare `ort`: effective model is
  `opencode-go/deepseek-v4.1-flash`; source `product default`.
- `env -u OPENCODE_TUI_MODEL -u OPENCODE_CONFIG_CONTENT ort tui --model <ref>`:
  `/config/providers` and `Settings > Provider` report `<ref>` from the launch
  arg (closes `BUG-077`); an inherited `OPENCODE_TUI_MODEL` in the shell is
  ignored by a bare launch.
- `OPENCODE_CONFIG=<file with model>` and `OPENCODE_CONFIG_CONTENT={"model":...}`:
  providers/permissions still load, model falls through to tracked config /
  product default.
- Session A on non-default model, session B default: switching keeps each
  session's model; resume A restores it after TUI/server restart; a new session
  uses the current tracked/default model.
- Picker Enter does not create/modify `opencode.json`; explicit set-workspace-
  default writes `opencode.jsonc` preserving comments; `d` reset clears only the
  top-level `model` key; `opencode-config-drift` exits 0.

## Branch Cleanup

- After each PR merges into `development`, delete its local and remote branch:
  `feature/FEAT-099-parity-and-dead-code`,
  `feature/FEAT-099-explicit-tui-launch`,
  `feature/FEAT-099-env-config-model-ignored`,
  `feature/FEAT-099-session-scoped-picker`.
- Delete the standards branch after PR 5 merges in the standards repo.
- Only delete branches for merged handoff PRs; do not delete unrelated branches
  or branches for still-open PRs.

## Execution Sequence

1. Read `FEAT-099`, `invariants/model-selection.md`, and this handoff in full.
   Confirm `git branch --show-current` is `development` and the tree is clean.
2. **PR 1:** add T1 parity-guard test; delete `update_global_config`; inline
   `run_model_selection`; run tests; open/merge PR to `development`; clean branch.
3. **PR 2:** implement the explicit `TuiLaunch` struct + `serve --model` plumbing;
   remove all `OPENCODE_TUI_*` env set/read and the localhost base-url probe;
   update/add tests; verify `Settings > Provider` via direct `tui --model`; land;
   clean branch. Record on `BUG-077` that it is superseded/closed by FEAT-099.
4. **PR 3:** ignore model from `OPENCODE_CONFIG`/`OPENCODE_CONFIG_CONTENT`; remove
   the model-only suppression helpers and dead model-source labels; update tests;
   land; clean branch.
5. **PR 4:** implement session-scoped picker, explicit tracked-`jsonc` default
   action + JSONC setter, repointed reset, per-session switching, remove
   `provider_selection_patch`/overlay persistence, update `docs/provider-setup.md`
   and invariant statuses; land; clean branch. Record the `FEAT-015` supersession
   note.
6. **QA** on `development` per QA Notes; record evidence on `FEAT-099`; keep the
   card in the appropriate QA lane until verified.
7. **PR 5 (standards):** open a standards board card and remove the
   `OPENCODE_TUI_MODEL` export from `_opencode_rust_exec` after PR 2 is deployed;
   optionally add the `DEFAULT_MODEL` vs `opencode.base.json` parity check to
   `opencode-config-drift`.

## Next agent: start here

**Current state:** Planning complete; no implementation started. `FEAT-099` is in
`refinement`; D1–D3 resolved (A/A/A). `handoffs/H-031` is `open`.

**Do not:** change the fleet default value; edit `main`; alter `FEAT-015`'s lane;
or remove the standards `OPENCODE_TUI_MODEL` export before PR 2 ships.

**If blocked on anything:** stop and report the exact gap rather than guessing.

## Completion (2026-12-16)

**Status:** done. `FEAT-099` is in `boards/done`; `BUG-077` is in `boards/done`
(closed by PR #280); `FEAT-015` has the supersession note in its existing `qa`
lane.

- **ORT implementation:** PRs #279 (T1 parity guard / dead code), #280
  (explicit `TuiLaunch` + `serve --model`; closes `BUG-077`), #281 (D1=A env
  config model ignored), and #284 (session-scoped picker, confirmed tracked
  `opencode.jsonc` set/clear, per-session switching, docs/invariants) merged on
  `development`.
- **Board/QA closure:** `boards(FEAT-099, BUG-077, FEAT-015)` and
  `boards(FEAT-099): record STD-235 ... and close card`.
- **Standards (STD-235):** standards commit `c189960` on `development`, card in
  `boards/done/Remove OPENCODE_TUI_MODEL export from ORT launcher after FEAT-099
  deployment.md`: removed `--model` parsing and the `OPENCODE_TUI_MODEL` export
  from `_opencode_rust_exec` (isolated `env -u OPENCODE_CONFIG_CONTENT -u
  OPENCODE_CONFIG_DIR` retained) and added ORT `DEFAULT_MODEL` parity to
  `opencode-config-drift`. Not propagated to other machines (owner said skip).
- **Release/deploy:** v0.1.20 (`6634276`) deployed and verified on active fleet
  machines per owner; PR #280 was therefore deployed before the standards export
  was removed.
- **QA evidence:** recorded in full on `FEAT-099` (automated fmt/check/tests;
  isolated live server and TUI checks for launch args, env config ignoring,
  picker Enter config-free, confirmed `w`/`d` JSONC preserving comments,
  session switch/new-session/resume restore; `opencode-config-drift` exit 0;
  negative ORT-default parity test; fake launcher argv/env check).
- **Cleanup:** all four FEAT-099 feature branches deleted locally and remotely;
  merged stale worktrees (`fix-bug082`, `fix-bug083`, `wrap-h032`) removed and
  their merged local branches deleted; main checkout returned to `development`.
- **Processes:** no session-owned QA servers/mocks/browsers left running; the
  pre-existing shared ORT TUI sessions on ports 3187/3188 were left untouched.

## Next Agent Instructions

**Current state:** FEAT-099/H-031 is complete with no open implementation, QA,
or standards items for this handoff. ORT `development` is clean; standards
`STD-235` is pushed on standards `development` (`c189960`), not fleet-propagated
by owner request.

**Start here:** read `boards/done/Align fleet-default model and per-session
selection with the centralized config convention.md` and
`invariants/model-selection.md` for the durable behavior. Do not reopen planning
unless a new symptom is reported.

**Verify:** on a machine sourced with `~/standards/opencode-config`, run
`opencode-config-drift` (expects `OK: aligned with the centralized config`) and
check `_opencode_rust_exec` has no `OPENCODE_TUI_MODEL` export. For product
checks, run `cargo fmt --all -- --check`,
`SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace`, and the four crate tests
listed in the QA Verification section of `FEAT-099`.

**Known issues:** standards `development` may carry unrelated concurrent work;
do not fold unrelated changes into FEAT-099. Standards propagation to other
machines was intentionally skipped and can run later through the normal
`standards-sync` flow. The archived FEAT-099 snapshot card in `boards/archive`
shares the FEAT-099 id prefix from concurrent planning; it is historical and not
this card.

**Gates:** none for FEAT-099; release/deploy already completed (v0.1.20).

**Do not:** change the fleet default model value, edit `main`, alter
`FEAT-015`'s lane, or re-add the standards `OPENCODE_TUI_MODEL` export.

**References:** `invariants/model-selection.md`, `docs/provider-setup.md`,
ORT PRs #279/#280/#281/#284, standards `STD-235` (`c189960`),
`boards/done/Align fleet-default model and per-session selection with the
centralized config convention.md`.
