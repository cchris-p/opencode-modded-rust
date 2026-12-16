---
id: "BUG-077"
title: "TUI --model not visible to the spawned server (provider settings show project config)"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "done"
created: "2026-12-02"
---

# TUI --model not visible to the spawned server (provider settings show project config)

## Intake
- Source: owner report
- Severity: P2 (wrong model attribution in Settings > Provider; prompts still carry the CLI model)
- Reported: 2026-12-02
- Product: opencode-modded-rust

## Reproduction
- `ortsel` (or any `ort`/`tui --model <provider>/<model>`) in a workspace whose
  config selects another model.
- Open Settings > Provider.
- Observed: `Effective provider/model` and `Selection source` come from the
  workspace config (for example `deepseek` / `project config`), not the
  `--model` the TUI was launched with.
- Expected: `Selection source: environment (OPENCODE_TUI_MODEL)` and the
  launched model.

## Root cause
`run_tui` calls `prepare_local_tui_server` (which spawns `serve` as a child)
before it calls `std::env::set_var("OPENCODE_TUI_MODEL", model)`
(`crates/opencode-cli/src/main.rs`). The child server therefore never inherits
the variable, and `effective_provider_setup`
(`crates/opencode-server/src/routes.rs`) falls through to `config.model`.

## Second symptom: "Model ... not found for provider ollama"
Sending a prompt after selecting a non-default local tag failed with HTTP 400
`Model \`inkling-2-mini:latest\` not found for provider \`ollama\``.

Root cause: `bootstrap.rs` registers only `OLLAMA_DEFAULT_MODEL_ID`
(`qwen3:30b`) plus whatever `ollama::resolve(None)` returns as the configured
`model`. The installed tags are never enumerated from `/api/tags`, so a tag
that is not the configured model is rejected even though Ollama serves it.
`ollama-select` originally wrote a shell-only `primary_model` key that the Rust
resolver ignores.

Mitigation: `ollama-select` now writes the provider-visible `model` key in
`~/.config/opencode/ollama.json`; the registry then includes that tag and
`/session/<id>/prompt` returns 200 for `ollama/inkling-2-mini:latest`.

## Mitigation already shipped
The standards launcher (`~/standards/opencode-config` `_opencode_rust_exec`)
now parses the TUI `--model` and passes `OPENCODE_TUI_MODEL` in the child
environment, so the detached server inherits it. `ortsel` is correct today.

## Product fix (do on matrillobase1)
Set/clear `OPENCODE_TUI_MODEL` before `prepare_local_tui_server` in `run_tui`
(or add `--model` to `serve` and thread it through explicitly) so direct
`opencode-modded-rust tui --model` launches are correct too.
Add a regression test for the env/config precedence.

## Disposition
Fixed and closed by `FEAT-099` (PR #280: explicit `TuiLaunch` + `serve --model`
plumbing). A direct `tui --model <ref>` now threads the model to the spawned
server explicitly; `/config/providers` and `Settings > Provider` report `<ref>`
with `Selection source: launch arg (--model)`, and inherited
`OPENCODE_TUI_MODEL` is no longer read. The old `environment
(OPENCODE_TUI_MODEL)` env transport is gone.

QA on merged `development` (`675ce37`): direct `tui --model openai/gpt-5` and
`serve --model openai/gpt-5` both report `openai/gpt-5` / `launch arg (--model)`
even with an inherited `OPENCODE_TUI_MODEL`; a bare launch ignores the inherited
env and reports the product default. Source work remains restricted to the mb1
builder (INFRA-006/007).
