---
id: "BENCH-002"
title: "Integrate ORT as a Harbor custom agent"
priority: "P1"
type: "feature"
area: "BENCH"
spec: "wiki/harness-benchmarking.md"
status: "todo"
created: "2026-12-24"
updated: "2026-12-24"
---

# Integrate ORT as a Harbor custom agent

## Summary

Add a pinned BaseInstalledAgent adapter so Harbor can run ORT in a task sandbox and record its version, usage, and trajectory.

Parent epic: `BENCH-001`

## Scope

Add an ORT adapter to Harbor so the Rust harness can run as a first-class
benchmark agent alongside Harbor's built-in agents.

As of 2026-12-24 Harbor lists `opencode` and `opencode-v2` but not `ort`. The
adapter is therefore a custom agent, not a registry entry.

## Requirements

- Prefer `BaseInstalledAgent` and run the ORT CLI inside the sandbox.
- Pin the ORT release/commit. Either install a pinned artifact or use a
  pre-built image with `--ak skip_install=true`; never auto-update during a
  benchmark.
- Run non-interactively through the canonical one-shot path
  (`opencode-modded-rust run ...` or the documented headless `task`/`run`
  surface). Never launch the TUI.
- Use a clean task workspace and a benchmark-owned config. Do not read the
  user's sessions, plugins, host config, or OpenBao state.
- Declare provider authentication through Harbor's auth resolution where
  possible; do not hardcode keys.
- Record the exact binary version/commit and all behavior-affecting flags.
- Capture usage and trajectory data after the run; prefer ATIF if feasible,
  otherwise preserve the native transcript and usage record.
- Smoke-test `hello-world` first, then one Terminal-Bench task.

## Acceptance criteria

- `harbor run -t hello-world/hello-world -a <module>:OrtAgent -m <model>`
  succeeds with a recorded ORT version.
- One Terminal-Bench 2.0 task runs end to end and its verifier result is
  captured.
- The adapter does not depend on a host-installed ORT binary unless the image
  is explicitly pinned.
- The exact command and config are committed with the adapter.

## Non-goals

- A full benchmark run (that is `BENCH-004`).
- Product changes to ORT unless the adapter exposes a real blocker; file that
  as its own card.
- Supporting every Harbor feature in the first adapter.
