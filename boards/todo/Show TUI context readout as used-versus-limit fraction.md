---
id: "FEAT-092"
title: "Show TUI context readout as used-versus-limit fraction"
priority: "P3"
type: "feature"
area: "FEAT"
spec: ""
status: "todo"
created: "2026-12-10"
---

# Show TUI context readout as used-versus-limit fraction

## Summary

The TUI already shows current context usage. Change the top-right context
readout to a fraction: **tokens used / total context limit** (e.g.
`12,340 / 262,144`). Numerator = current context tokens used; denominator = the
model's provider-declared `limit.context`.

## Why this exists

A raw "current context" number does not show how close a session is to the
limit. A fraction makes headroom visible at a glance, which matters most for
local models where the served context is set per model/host (e.g. Qwen4
uncensored on OIZG at `n_ctx 262144`).

## Scope

- Find the TUI status/header element that renders current context usage
  (`crates/opencode-tui/src/ui`, `components`; the `TokenUsage` type is in
  `crates/opencode-tui/src/app/app.rs`).
- Render it as `used / limit`: numerator = current context tokens, denominator =
  the model's declared `limit.context` (`crates/opencode-provider/src/bootstrap.rs`
  sets `context_window` from `model.limit.context`).
- Format both sides with the existing token formatter (thousands separators).
- Degrade gracefully when the limit is unknown (show just the used count).

## Non-goals

- Changing how context is calculated, estimated, or compacted.
- Per-model context presets (owned by the launcher/llama-cpp preset).

## Done when

- The top-right context readout shows `used / limit`.
- Total comes from the model's declared context limit; unknown-limit models still render.
- Covered by a TUI snapshot or unit test.

## Notes

- Motivated by OIZG local Qwen4 (`n_ctx 262144`), where the limit varies per model.
- ORT source development happens on `matrillobase1` (this host).
