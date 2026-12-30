# opencode-config

`opencode-config` handles config file discovery, loading, parsing, and merging. It is the configuration entrypoint for runtime behaviour.

## Responsibilities

- Search for config files (project and global)
- Parse JSON/JSONC (comments supported)
- Map config to strongly typed structures
- Provide well-known paths and defaults

## Module structure

- `loader.rs` – Config loading, path lookup, merge flow
- `schema.rs` – Config structure definitions
- `wellknown.rs` – Common directory/file path constants

## Config paths (common)

- Project: `opencode.jsonc` / `opencode.json`
- Project extension: `.opencode/opencode.jsonc` / `.opencode/opencode.json`
- Global: `~/.config/opencode/opencode.jsonc` (or `.json`)

When both a global `opencode.jsonc` and `opencode.json` exist, both are loaded:
`.jsonc` first, then `.json`, so the generated `opencode.json` wins scalar keys
while list keys such as `disabled_providers` still merge. A stale legacy
`.jsonc` can therefore no longer shadow the managed `.json` (BUG-147).

## TUI display defaults (`tui`)

Display toggles can be declared under `tui` in `opencode.json{,c}` and act as
startup defaults. The persisted runtime value (see `opencode-tui`) always wins
over config, and config wins over the built-in default.

| Key | Type | Built-in default |
| --- | --- | --- |
| `thinking` | boolean | `false` |
| `tool_calls` | boolean | `true` |
| `tool_details` | boolean | `true` |
| `terminal_output` | boolean | `true` |
| `timestamps` | boolean | `false` |
| `message_density` | `compact` \| `cozy` | `compact` |
| `semantic_highlight` | boolean | `true` |
| `header` | boolean | `true` |
| `scrollbar` | boolean | `false` |
| `tips_hidden` | boolean | `true` |

Keys are snake_case with no aliases. They do not change the meaning of the
existing slash commands or keybinds, and they do not replace the other `tui`
fields (`mode`, `sidebar`, `scroll_speed`, `diff_style`).

## Provider exclusion (`disabled_providers` / `enabled_providers`)

Two top-level string arrays control which providers the registry exposes.

- `disabled_providers` — provider ids to hide. It **accumulates across config
  sources** (global, `OPENCODE_CONFIG`, inline env config, project, `.opencode`
  dirs, managed config). A project-level list adds to the global list instead of
  replacing it, so a fleet-wide exclusion in
  `~/standards/opencode/opencode.base.json` cannot be silently undone by a
  workspace that excludes a different provider. Ids are case-sensitive and
  de-duplicated in first-seen order.
- `enabled_providers` — an allowlist. When non-empty, only these providers are
  exposed. This list uses **replace** semantics: a later source that sets it
  replaces the earlier list. `disabled_providers` is applied on top, so a
  provider in both lists stays hidden.

Excluded providers are removed from model discovery, so they do not appear in
`models <provider>`, `/provider`, `/config/providers`, the TUI
`Settings > Provider` list, or model selection.

```json
{
  "disabled_providers": ["deepseek", "novita-ai"]
}
```

Place it in a project `opencode.json` for a local exclusion, or in the
fleet/global config for an every-workspace exclusion. The fleet file is
`~/standards/opencode/opencode.base.json` (generated into
`~/.config/opencode/opencode.json` by `~/standards/opencode-config`); see
`invariants/opencode-config-centralized.md`.

## Fallback model hierarchy (`fallback_models`, FEAT-111)

`fallback_models` is an ordered list of up to two models tried after the
selected `model` when its provider fails at request start (FEAT-110). Like
`model`, it uses **replace** merge semantics across config sources, so the
effective chain is `model -> fallback_models[0] -> fallback_models[1]`.

The TUI `Settings > Provider` surface includes a **Fallback Hierarchy** panel
with three editable slots (`Model`, `Fallback 1`, `Fallback 2`) chosen from the
selectable model list:

- `f` cycles the active slot, `s` assigns the highlighted provider/model to the
  active slot and saves, and `c` clears the active fallback slot.
- Persistence target: the tracked project `<workspace>/opencode.jsonc` when it
  exists; otherwise the global config file the loader actually reads
  (`select_global_config_path`, preferring an existing `.jsonc`/`.json`, else
  creating `.json`). JSONC comments and unrelated keys are preserved.
- Duplicate entries and more than two fallbacks are rejected. Excluded
  (`disabled_providers`) or unavailable fallback entries are skipped with a
  visible warning; the selected model itself must be available.
- The panel displays the effective chain and the last fallback event (failing
  provider/model, reason, and the model that continued) captured from the
  `session.fallback` event; the server also stores `last_fallback` in session
  metadata.

## Usage notes

- When adding new config fields, define default behaviour
- Merge behaviour should remain predictable
- Changes to provider/mcp/agent fields should be reflected in docs

## Validation

```bash
cargo check -p opencode-config
```
