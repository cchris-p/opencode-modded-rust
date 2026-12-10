---
id: "BUG-090"
title: "ort startup blocks the prompt box on a synchronous remote-Ollama probe"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2026-12-09"
updated: "2026-12-09"
---

# ort startup is slow: the prompt box is delayed up to ~1 minute

## Intake

- Source: owner report
- Severity: P1 — the TUI first prompt (the most important one) is delayed by
  tens of seconds to a minute on every launch when a configured remote Ollama
  endpoint is unreachable; workaround is to wait.
- Product: `opencode-modded-rust` (ORT)

## Summary

On `ort` launch the prompt box can take tens of seconds (up to ~1 minute on a
degraded network) to appear and accept the first prompt. It used to be nearly
instant. The owner reports this started around a recent version/config change.

The launch path now makes a **synchronous** network probe of the configured
remote Ollama endpoint before it does anything else, and the probe is reachable
from both the TUI parent process and the spawned `serve` child. When the endpoint
is unreachable, each probe blocks on its request timeouts, delaying the prompt.

## Reproduction

Environment: a configured remote Ollama endpoint (`OLLAMA_REMOTE_HOST` or
`~/.config/opencode/ollama.json`) that does not answer.

1. Launch `ort` (or `opencode-modded-rust serve`) in a workspace.
2. Observe the delay before the prompt box / server `/health` is ready.

Measured on `matrillobase1` with the current `target/debug` build:

- Baseline (Ollama config disabled via `OPENCODE_OLLAMA_CONFIG=/nonexistent`),
  warm models cache: **~3.0 s** to `/health`.
- Same, stale models cache: **~4.2 s** to `/health`.
- With the configured-but-unreachable remote Ollama endpoint:
  **~8.8–9.0 s** to `/health` (the probe adds ~6 s = 2 × 3 s request timeouts).

The TUI parent process runs the same probe before `run_tui`, so a real `ort`
launch pays the probe cost twice (parent + spawned `serve` child): ~12 s of pure
probe wait before the prompt, and more when DNS/connect is slower than the 3 s
per-request cap (the "up to a minute" case).

## Root cause

`crates/opencode-cli/src/main.rs` runs, before dispatching any command:

```rust
if probes_ollama && ollama.explicitly_configured() {
    if let Err(reason) = opencode_provider::ollama::probe(&ollama, Duration::from_secs(3)).await {
        eprintln!("{}", ollama.connection_failure_message(&reason));
    }
}
```

- The probe (`opencode-provider/src/ollama.rs`, `probe`) tries `/v1/models` and
  then `/api/tags`, each with a 3 s timeout. An unreachable endpoint costs ~6 s
  per process.
- `probes_ollama` includes `Tui` and `Serve`. The TUI parent probes before
  `prepare_local_tui_server`, and the spawned `serve` child probes again before
  it binds. The probe result is **only** used to print a diagnostic warning; it
  has no effect on resolution (which is done separately by
  `resolve_ollama_startup`, which exports `OLLAMA_HOST`).
- Secondary contributor: `ServerState::new_with_storage_for_url` calls
  `ensure_models_dev_cache().await` (a network fetch of the ~6.9 MB catalog when
  the cache is older than 5 min) **before** the listener binds. That is on the
  same critical path and can add up to the request timeout on a degraded network.

## Fix

Keep the diagnostic, remove it from the launch critical path:

- `crates/opencode-cli/src/main.rs`: do not run the Ollama probe synchronously
  before dispatch.
  - Skip it for the interactive `Tui` command (the spawned `serve` child will
    cover the diagnostic in the durable server log).
  - For `Serve`/`Web`/`Acp`/`Run`, run the probe in a background task so it never
    delays server bind or dispatch.
- `crates/opencode-server/src/server.rs`: bind/serve without waiting on the
  models.dev catalog. Build the provider registry from the existing on-disk
  cache (or bundled fallback), and let the existing refresh task do an immediate
  background `refresh_providers()` at startup (then hourly) so the catalog still
  updates without blocking readiness.

## Done when

- `opencode-modded-rust serve` with an unreachable configured Ollama endpoint
  reaches `/health` in roughly the baseline time (no ~6 s probe stall).
- `ort` first prompt is no longer gated by the Ollama probe.
- A stale models.dev cache no longer blocks `/health`.
- `cargo check`, `cargo fmt --check`, and `cargo clippy` pass for the touched
  crates; the Ollama probe diagnostic is still produced in the server log.

## Verification

After the fix, using the same unreachable-configured-endpoint environment and a
freshly built debug binary:

- Warm models cache + unreachable Ollama: `/health` ready in **~2.25 s**
  (was ~8.8 s).
- Stale models cache + unreachable Ollama: `/health` ready in **~2.20 s**
  (was ~9 s plus catalog refetch). The background refresh rewrote the cache
  seconds later.
- The Ollama diagnostic still appears (in the server log / stderr), ~6 s later,
  without blocking readiness.
- `cargo check -p opencode-cli -p opencode-server` — pass.
- `cargo clippy -p opencode-cli -p opencode-server --all-targets` — pass (only
  pre-existing warnings).
- `cargo test -p opencode-provider --lib ollama` — 12 passed.
- `cargo test -p opencode-server --lib` — 87 passed.
- `cargo fmt --all -- --check` — pass.

## Evidence

- Root cause measured locally (see Reproduction): baseline ~3 s vs ~9 s with the
  unreachable endpoint; the delta is the two 3 s probe requests, and the TUI
  parent + `serve` child each paid it.
- PR: https://github.com/cchris-p/opencode-modded-rust/pull/238
- Branch: `fix/BUG-090-startup-ollama-probe`
- Merge into `development`: `95fb512` (fix commit `de28636`)
- Release PR: https://github.com/cchris-p/opencode-modded-rust/pull/239
- Release: `v0.1.11`, `main` merge `6c1c829`; all CI checks green (check,
  clippy, fmt, test, native).
- Fleet deploy: `standards-deploy-ort-poll` deployed `v0.1.11`
  (`6c1c829`) to every active registered machine and verified each
  (jasper, webapps, matrillobase1, matrillosub1, matrillosub2, j8rsxy, xp-farmer,
  panda-express). Report:
  `~/.local/share/ort/deploy-reports/standards-deploy-ort-20261209T041148Z.tsv`.

## Disposition

`Fixed` — 2026-12-09. Startup no longer blocks on the remote Ollama probe or a
models.dev catalog fetch; the first prompt is no longer delayed by an
unreachable configured endpoint.
