---
id: "BUG-077"
title: "TUI --model not visible to the spawned server (provider settings show project config)"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "todo"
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
Open. Source work is restricted to the mb1 builder (INFRA-006/007).
