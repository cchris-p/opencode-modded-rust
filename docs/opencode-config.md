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

## Usage notes

- When adding new config fields, define default behaviour
- Merge behaviour should remain predictable
- Changes to provider/mcp/agent fields should be reflected in docs

## Validation

```bash
cargo check -p opencode-config
```
