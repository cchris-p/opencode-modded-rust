---
id: "BUG-147"
title: "Legacy global opencode.jsonc silently shadows the generated opencode.json"
priority: "P1"
type: "bug"
area: "BUG"
spec: "crates/opencode-config/src/loader.rs; docs/opencode-config.md; FEAT-109"
status: "done"
created: "2026-12-30"
updated: "2026-12-30"
---

# Legacy global `opencode.jsonc` silently shadows the generated `opencode.json`

## Intake

- Source: owner report. FEAT-109 provider exclusions (`novita-ai`, `deepseek`)
  configured globally on the fleet were still visible on some machines while
  the same deployed build hid them on others.
- Severity: P1. A fleet-wide policy (provider exclusion) is silently ignored on
  affected hosts, with no warning that the managed config was not loaded.
- Product: `opencode-modded-rust` global config loading.

## Reproduction (confirmed 2026-12-30)

- All active machines ran the same stable build: `0.1.34 (cf1c805, stable)`,
  binary SHA256 `f61734dc…` on `jasper`, `webapps`, and `matrillobase1`.
- All three had `disabled_providers: ["novita-ai", "deepseek"]` in
  `~/.config/opencode/opencode.json`.
- `opencode-modded-rust models deepseek` / `models novita-ai`:
  - `matrillobase1`: no models (correct).
  - `jasper`: DeepSeek models and the full Novita model list (wrong).
  - `webapps`: DeepSeek models; Novita already hidden (wrong for DeepSeek).
- Only `jasper` and `webapps` had a legacy `~/.config/opencode/opencode.jsonc`
  (50 and 356 bytes, just `$schema` / a few permissions) in addition to the
  generated `opencode.json`. Every other machine had no `.jsonc`.

## Root cause

`ConfigLoader::load_global` iterated `["jsonc", "json"]` and `break`-ed on the
first existing extension. When both files exist, only `opencode.jsonc` was
loaded, so the generated `opencode.json` (and its `disabled_providers`) was
never read. This is a config-precedence bug, not a release/deploy or version
ambiguity issue (`INFRA-020`).

The same stale-shadow problem applied to the Settings fallback-hierarchy write
target: `model_hierarchy_write_path_for` preferred an existing `.jsonc`, which
was no longer the effective config.

## Fix

- `load_global` now loads every existing global config file in
  `["jsonc", "json"]` order instead of stopping at the first one. `.json` is
  applied last, so the generated file wins scalar keys while list keys such as
  `disabled_providers` still merge.
- `model_hierarchy_write_path_for` now prefers `.json` when both exist, matching
  load precedence.
- Added `load_global_merges_json_over_jsonc_when_both_exist` (fails before the
  fix: only the `.jsonc` list/model were applied) and updated the write-target
  test.
- Documented the two-file precedence in `docs/opencode-config.md`.

## Fleet mitigation (applied 2026-12-30)

Renamed the shadowing legacy file on the two affected hosts and re-verified:

- `jasper`: `~/.config/opencode/opencode.jsonc` ->
  `opencode.jsonc.pre-bug147-20261230T100424Z`; `models deepseek` 0,
  `models novita-ai` 0.
- `webapps`: `~/.config/opencode/opencode.jsonc` ->
  `opencode.jsonc.pre-bug147-20261230T100426Z`; `models deepseek` 0,
  `models novita-ai` 0.

No other active machine had a global `.jsonc`. The code fix prevents the same
silent shadowing if a `.jsonc` reappears.

## Verification

- `cargo test -p opencode-config`: 88 lib + 6 integration tests pass.
- `cargo fmt --all --check` passes.
- `cargo clippy -p opencode-config --all-targets` passes.
- Fleet evidence above: identical binary/version/config, behavior differs only
  by presence of the stale `.jsonc`; removing it restores the exclusion.

## Related

- `FEAT-109` - provider exclusion (the policy that was silently ignored).
- `INFRA-020` - version/release ambiguity; explicitly **not** the cause here
  (same build and commit on affected and unaffected machines).
- `BUG-010` - config precedence model/default issues (same subsystem).
- Standards `opencode-config` generation writes `~/.config/opencode/opencode.json`.

## Release, deploy, and QA (2026-12-30)

- Release PR #344 (`v0.1.35`) merged to `main` as `2ee05f9`; immutable release
  `v0.1.35` published with Linux + macOS assets, checksums, `.rev` sidecars,
  `release-manifest.json`, and the native bundles.
- Development advanced to `0.1.36` after publish (`f618535`).
- Fleet deploy `standards-deploy-ort-poll` installed `2ee05f92…` on every
  reachable active machine: jasper, webapps, matrillobase1, matrillosub1,
  moldavite, dreamxs, j8rsxy/lapis, panda-express all report
  `0.1.35 (2ee05f9, stable)`. `xp-farmer` is active but unreachable and was
  skipped as before.
- Deploy report: `/home/matrillo/.local/share/ort/deploy-reports/standards-deploy-ort-20261230T163003Z.tsv`
  (v0.1.35 rollout).
- QA on the exact recurrence scenario: re-created a stale
  `~/.config/opencode/opencode.jsonc` (schema only) on `jasper` and `webapps`
  while v0.1.35 was installed. Both still returned 0 models for `deepseek` and
  `novita-ai`, then the temporary file was removed. Before the fix, the same
  file made those providers reappear.
