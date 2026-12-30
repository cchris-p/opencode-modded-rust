---
id: "FEAT-109"
title: "Exclude providers at both project-local and global (fleet) config levels"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "invariants/opencode-config-centralized.md"
status: "done"
created: "2026-12-26"
updated: "2026-12-30"
---

# Exclude providers at both project-local and global (fleet) config levels

## Summary

Let a workspace exclude model providers with `disabled_providers` in its
project-local `opencode.json{,c}`, and let the fleet exclude providers in the
centralized global config (`~/standards/opencode/opencode.base.json`, which is
generated into `~/.config/opencode/opencode.json`). The two levels must compose:
a project-level list adds to the global list instead of erasing it, so a
fleet-wide exclusion cannot be silently undone by a workspace that excludes a
different provider.

The concrete fleet exclusion for this card is `novita-ai` and `deepseek` (the
request's "novitai" maps to the real provider id `novita-ai`). The product's
fleet-default model is `opencode-go/iceman-contributor-free`, and the active
hosted DeepSeek path is the `sail` provider, so hiding the direct `deepseek` and
`novita-ai` providers keeps model pickers focused without removing Sail.

## Why this exists

`disabled_providers` already parses and already filters the provider registry,
but it uses **replace** merge semantics. A project that sets any
`disabled_providers` list replaces the global list, and the global exclusion is
lost. That was observed directly: with `deepseek` disabled globally and
`anthropic` disabled in a project, the direct `deepseek` provider reappears
(`models deepseek` lists `deepseek-flash`). This makes a fleet-wide exclusion
unreliable. It also means there is no documented way to combine the two levels.

## Scope

- Change `Config::merge` so `disabled_providers` accumulates across config
  sources (union, preserving order, case-sensitive ids) while `enabled_providers`
  keeps its replace/allowlist semantics.
- Confirm the existing bootstrap filter (`is_provider_allowed`) applies the
  combined list to every provider surface.
- Document the key and its merge behavior in `docs/opencode-config.md` and note
  the bootstrap filter in `docs/opencode-provider.md`.
- Set the fleet exclusion in `~/standards/opencode/opencode.base.json`:
  `"disabled_providers": ["novita-ai", "deepseek"]`.
- Make the fleet global config authoritative on macOS: prefer
  `~/.config/opencode/opencode.json{,c}` over `~/Library/Application Support`
  when the fleet file exists, so the standards exclusion actually applies.
- Surface exclusions instead of silently hiding providers: Settings > Provider
  lists the excluded ids, and an excluded provider used by the active model
  returns an explicit "excluded by `disabled_providers` config" error instead of
  hanging the session.

## Acceptance criteria

- [x] A project `opencode.json` with `disabled_providers` excludes those provider
      ids from `models <provider>`, `/provider`, `/config/providers`, the TUI
      Settings > Provider list, and auth/model-selection surfaces.
- [x] A global config with `disabled_providers` excludes those provider ids even
      when a project config also declares a different `disabled_providers` list
      (union, not replace).
- [x] `enabled_providers` still replaces (allowlist) and still intersects with
      `disabled_providers`.
- [x] Unit tests cover the union merge (global list + project list) and the
      existing runtime filter.
- [x] Docs describe `disabled_providers` (union across sources) and
      `enabled_providers` (replace allowlist).
- [x] On macOS, ORT reads the fleet global config at
      `~/.config/opencode/opencode.json` when it exists (previously it read only
      `~/Library/Application Support/opencode/opencode.json`, so the standards
      exclusion was ignored).
- [x] Settings > Provider shows the excluded provider ids ("Excluded by
      config"), and an excluded active provider surfaces an explicit error.
- [x] `opencode/opencode.base.json` in `~/standards` declares
      `["novita-ai", "deepseek"]`, and the generated
      `~/.config/opencode/opencode.json` carries it.
- [x] `cargo test -p opencode-config`, `cargo check -p opencode-provider -p
      opencode-server -p opencode-cli`, `cargo fmt --all --check`, and targeted
      clippy pass.

## Non-goals

- Per-model exclusion (this is provider-level only; `provider.<id>.blacklist`
  covers models).
- Re-enabling a globally excluded provider from a project config.
- A TUI/CLI command to edit `disabled_providers`.
- Changing the fleet default model or removing the `sail` provider.

## Verification

```bash
# Project-only exclusion
mkdir -p /tmp/feat109 && printf '%s' '{"disabled_providers":["deepseek"]}' \
  > /tmp/feat109/opencode.json
(cd /tmp/feat109 && opencode-modded-rust models deepseek)   # empty

# Global + project union: global disables deepseek, project disables anthropic
# => deepseek stays excluded and anthropic is excluded too.
```

## Related items

- `FEAT-067` — Add Novita AI to provider settings and auth surfaces (done).
- `FEAT-099` — Align fleet-default model and per-session selection with the
  centralized config convention (done).
- `BUG-081` — opencode-go missing from selectable provider surfaces and
  workspace pins stale DeepSeek model (qa).
- `BUG-144` — lazy remote Ollama provider registration (todo); sibling work on
  what providers get registered/probed at startup.
- `invariants/opencode-config-centralized.md` — global config is generated from
  `~/standards/opencode/opencode.base.json`.


## Dev Notes (2026-12-26)

- Branch: `feat/FEAT-109-provider-exclusion`; commit `6beb66f`; PR #332
  targeting `development`.
- `crates/opencode-config/src/schema.rs`: `Config::merge` now uses
  `append_unique_keep_order` for `disabled_providers` (union across sources)
  and keeps replace semantics for `enabled_providers`. Replaced the old
  `provider_lists_follow_replace_semantics_instead_of_union` test with
  `disabled_providers_union_while_enabled_providers_replace` and
  `enabled_providers_overlay_replaces_instead_of_union`.
- `crates/opencode-config/tests/config_loaded.rs`: added
  `disabled_providers_accumulate_across_config_sources` (global list +
  project list).
- Docs: `docs/opencode-config.md` provider-exclusion section;
  `docs/opencode-provider.md` bootstrap-filter note.
- Runtime evidence (built CLI): with global `disabled_providers=["deepseek"]`
  and project `disabled_providers=["anthropic"]`, `models deepseek` and
  `models anthropic` are both empty (previously `deepseek` reappeared).
- Verification: `cargo test -p opencode-config` (80 lib + 6 integration pass),
  `cargo check -p opencode-provider -p opencode-server -p opencode-cli`,
  `cargo fmt --all --check`, `cargo clippy -p opencode-config --all-targets`
  (only pre-existing warnings).
- Fleet exclusion `["novita-ai","deepseek"]` is applied in
  `~/standards/opencode/opencode.base.json` (tracked config change), which
  generates `~/.config/opencode/opencode.json`.
- QA: verify on merged `development` build.

### Robustness follow-up (2026-12-26)

- `crates/opencode-config/src/loader.rs`: `get_global_config_path()` now calls
  `select_global_config_path()`, which prefers the XDG `~/.config/opencode`
  file when present and falls back to the platform dir. This fixes the macOS gap
  where the standards-generated fleet config was ignored (evidence: built CLI
  `models deepseek` listed models despite the fleet exclusion). Tests:
  `select_global_config_path_prefers_xdg_file_when_present`,
  `select_global_config_path_falls_back_to_platform_when_xdg_absent`.
- `crates/opencode-server/src/routes.rs`: `ProviderSetupInfo.disabled_providers`
  is populated from the runtime config; `unavailable_provider_message` now
  distinguishes an excluded provider and tells the user to remove it from the
  project/fleet config. Test: `disabled_provider_message_explains_config_exclusion`.
- `crates/opencode-tui/src/api.rs` + `components/settings.rs`: Settings >
  Provider renders an "Excluded by config" line listing the ids.
- Verified with the rebuilt CLI in an empty workspace: `models deepseek` and
  `models novita-ai` are empty, `models sail` still lists models. `session/run`
  never starts for an excluded active provider; the request returns the explicit
  exclusion error instead of hanging.

## Fleet QA closeout (2026-12-30)

- FEAT-109 shipped in `v0.1.34` and is deployed to every reachable active
  machine. The fleet report that opened this follow-up was a separate
  config-precedence defect, tracked and fixed as `BUG-147` (a stale global
  `opencode.jsonc` shadowed the generated `opencode.json`; loader now loads
  both).
- After `v0.1.35` (`2ee05f9`) deployed, every reachable active machine reports
  `0.1.35 (2ee05f9, stable)` and returns 0 models for both `deepseek` and
  `novita-ai`.
- Recurrence QA: re-created a schema-only global `opencode.jsonc` on `jasper`
  and `webapps` under v0.1.35; both still hid `deepseek` and `novita-ai`, then
  the temporary file was removed.
- `xp-farmer` remains active but SSH-unreachable; it is reported/skipped by the
  deploy and has not been verified.
- Evidence: `/home/matrillo/.local/share/ort/deploy-reports/standards-deploy-ort-20261230T163003Z.tsv`,
  `boards/done/BUG-147-legacy-global-jsonc-shadows-generated-json.md`.
