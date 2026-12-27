---
id: "FEAT-111"
title: "Configure the fallback model hierarchy from Settings"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "docs/opencode-config.md"
status: "todo"
created: "2026-12-27"
updated: "2026-12-27"
---

# Configure the fallback model hierarchy from Settings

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
