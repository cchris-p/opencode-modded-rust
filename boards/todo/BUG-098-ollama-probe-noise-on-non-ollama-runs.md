---
id: "BUG-098"
title: "Non-Ollama runs print an Ollama probe failure into output when a configured Ollama host is unreachable"
priority: "P3"
type: "bug"
area: "BUG"
spec: ""
status: "todo"
created: "2026-12-12"
updated: "2026-12-12"
---

# Ollama probe failure pollutes non-Ollama runs

## Summary

Running any non-Ollama model (`-m sail/...`, `-m opencode-go/...`, etc.) still
prints a multi-line `Ollama endpoint connection failed.` diagnostic to output
whenever `OLLAMA_REMOTE_HOST`/`ollama.json` is configured but unreachable. The
probe runs unconditionally when Ollama is explicitly configured, regardless of
which provider the run actually uses.

## Why this exists

The startup probe was added so an unreachable configured Ollama endpoint is
diagnosed. But for a Sail/opencode-go run it is pure noise that gets interleaved
with the assistant output and makes a working run look broken. Observed during
`FEAT-094` live verification:

```text
Assistant: Ollama endpoint connection failed.
  resolved URL: http://matrillobase1.tail35841.ts.net:11436/v1
  config file consulted: /home/matrillo/.config/opencode/ollama.json (found)
  host source: environment (OLLAMA_REMOTE_HOST)
  reason: GET .../v1/models: operation timed out; GET .../api/tags: operation timed out
OK
```

The Sail reply (`OK`) was correct; the diagnostic is unrelated.

## Evidence / root cause

- `crates/opencode-cli/src/main.rs` (~lines 761-775): for
  `Run`/`Serve`/`Web`/`Acp`, a background `ollama::probe()` runs whenever
  `ollama.explicitly_configured()`, then `eprintln!`s
  `connection_failure_message`.
- Nothing checks whether the effective provider for this invocation is `ollama`.
- `crates/opencode-provider/src/ollama.rs:124` builds the multi-line message.

## Scope

- Only probe/emit the Ollama failure when the effective provider is `ollama`
  (or when `ollama` is the runtime default with no explicit model). A non-Ollama
  `-m <provider>/<model>` run must not print the Ollama diagnostic.
- Keep the diagnostic available: put it in the server log (`OPENCODE_SERVER_LOG`)
  and/or behind `RUST_LOG`/`--debug` rather than stdout/stderr of a run.
- Preserve the `Tui` behavior (the spawned `serve` child probes and logs).
- Add a unit/integration test that a non-Ollama model run with an explicitly
  configured but unreachable Ollama host does not emit
  `Ollama endpoint connection failed` to the run's output.

## Acceptance criteria

- `opencode-modded-rust run -m sail/zai-org/GLM-5.3 "Reply with exactly: OK"`
  with an unreachable `OLLAMA_REMOTE_HOST` prints only the model reply (no Ollama
  failure block) to user-facing output.
- An actual `-m ollama/<tag>` run still reports the unreachable endpoint
  diagnostically.
- The failure detail is still discoverable in the server log / debug output.

## Related items

- `FEAT-094` Sail Research provider (observed during live verification)
- `BUG-090` Slow startup from synchronous Ollama probe
- `BUG-144` Do not probe or register remote Ollama providers (mb1/OIZG) until
  Ollama is the active provider — broader lazy-provider/no-request follow-up
  filed 2026-12-26.
- `STD-253` standards `orti`/`ortii` lazy endpoint discovery.
