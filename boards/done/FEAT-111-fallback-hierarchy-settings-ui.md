---
id: "FEAT-111"
title: "Configure the fallback model hierarchy from Settings"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "docs/opencode-config.md"
status: "done"
created: "2026-12-27"
updated: "2027-01-01"
---

# Configure the fallback model hierarchy from Settings

> **Superseded (2027-01-01) — removed.** The Settings fallback-hierarchy
> editor and its `/config/model-hierarchy` endpoint were deleted with the
> fallback engine. See `BUG-148`.

## Summary

Let the owner set the default model and up to two fallbacks (`fallback_models`)
from the TUI `Settings` surface instead of hand-editing `opencode.json`, and
show the current fallback chain and the last fallback event.

## Scope

- Settings > Models (or a new Fallback section): edit `model` and
  `fallback_models[0..2]` from the selectable model list.
- Persist to the tracked project `opencode.jsonc` when one exists, otherwise to
  the global config path the loader actually reads (FEAT-109).
- Show a read-only "last fallback" line (from `FEAT-110`'s switch event) with
  the failing provider, reason, and the model that continued.
- Reject duplicates and more than two fallbacks; skip excluded/unavailable
  entries with a visible warning.

## Acceptance criteria

- [ ] The three slots are editable and persist to the correct config file.
- [ ] The UI shows the effective chain and the last fallback event.
- [ ] Invalid/excluded entries are rejected or flagged, not silently saved.
- [ ] Unit tests cover persistence target selection and validation.

## Related items

- `FEAT-110` — fallback engine and config key.
- `FEAT-112` — run/action visibility and failure surfacing.

## Dev Notes (2026-12-28)

- Implemented in `H-040` pass 2, merged to `development` in PR #336 (merge `5b62a06`, commit `cac815c`).
- Settings > Provider now includes a **Fallback Hierarchy** panel with three editable slots (`Model`, `Fallback 1`, `Fallback 2`) chosen from the live provider/model list. Keys: `f` cycles slot, `s` assigns the highlighted model to the active slot and saves, `c` clears a fallback slot.
- Persistence uses new `opencode_config::save_model_hierarchy`: writes the tracked project `opencode.jsonc` when present, otherwise the global config file the loader actually reads (`select_global_config_path`; existing `.jsonc`/`.json`, else creates `.json`), preserving JSONC comments and unrelated keys.
- Validation rejects duplicates and more than two fallbacks; excluded/unavailable fallback entries are skipped with returned + toasted warnings and flagged inline in the UI; the selected model itself must be available. Server `PATCH /config/model-hierarchy` validates against the live provider registry and `disabled_providers`, persists, refreshes providers, and returns the saved chain.
- Panel displays the effective chain, the last fallback event (failing provider/model, reason, continuing model from `session.fallback`, with fuller `session.fallback` message formatting), and the persistence target path. `ProviderSetupInfo` carries `model`, `fallback_models`, and `hierarchy_config_path`.
- Docs updated in `docs/opencode-config.md`.
- Verification: `cargo fmt --all --check`; `cargo test -p opencode-config`; `cargo test -p opencode-provider --lib fallback` (11 pass); `cargo test -p opencode-server`; `cargo test -p opencode-tui` (371 pass); `cargo check -p opencode-cli -p opencode-server -p opencode-agent -p opencode-tui`; `cargo clippy -p opencode-config -p opencode-server -p opencode-tui --all-targets` (only pre-existing warnings).
- Ready for QA on merged `development`.
