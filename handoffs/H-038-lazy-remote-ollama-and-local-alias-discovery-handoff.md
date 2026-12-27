---
id: "H-038"
title: "Lazy remote Ollama provider/probe and orti/ortii endpoint discovery - Handoff"
status: "ready"
created: "2026-12-26"
updated: "2026-12-26"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["BUG-144", "STD-253"]
---

# Lazy remote Ollama provider/probe and orti/ortii endpoint discovery - Handoff

## Objective

Finish the remaining startup/connection problem identified after the startup TTI
work: ORT/standard launchers must stop querying OIZG/mb1-hosted providers until
those providers/models are actually launched or selected. Implement the two
filed cards:

- `BUG-144` (`opencode-modded-rust`, `todo`) — do not probe or register remote
  Ollama providers (mb1/OIZG) until Ollama is the active provider.
- `STD-253` (`standards`, `todo`) — make `orti`/`ortii` endpoint discovery lazy
  and stop unconditional sequential probing of OIZG/mb1/Jasper candidates.

Owner direction (2026-12-26): “the obvious fix where we don't request OIZG or
mb1 until those are launched as providers (simplest way) via orti/ortii.” No
implementation was made when this handoff was created; only the cards were
filed.

## What already landed (context)

- `H-037` startup TTI implementation is complete:
  - `PERF-001` PR #326, merge `d624969` — startup markers + reproducible TTI
    harness (`scripts/measure-startup-tti.sh`), card in `qa`.
  - `BUG-143` PR #327, merge `2675a62` — prompt-first startup stages A/C/B
    (background bootstrap/history, async `--continue`, prompt before `/health`
    with queued exactly-once submit), card in `qa`.
  - `PERF-002` PR #328, merge `cfeb4c6` — periodic 5 s TUI aux refresh and
    git-branch detection moved off the event loop, card in `qa`.
  - `BUG-139` remains in `refinement`.
- Measured TTI (`input_ready` p50/p95) after BUG-143:
  - macOS OIZG-REM-034: warm 122.9/180.9 ms, cold 102.4/102.9 ms.
  - Linux matrillobase1: warm 497.4/540.7 ms, cold 507.5/545.9 ms.
  - macOS same-machine vanilla comparison: vanilla `opencode` 1.19.0 p50
    ~2837 ms warm / ~2826 ms cold; ORT ~23–27x faster. Linux vanilla 1.18.35
    comparison was not captured because OpenTUI waits on terminal capability
    queries under the scripted PTY; tracked by `FUTURE-PROOFING-007`/`BENCH-005`.
- `PERF-002` verification: `cargo test -p opencode-tui` 365 passed; TTI harness
  within budget; 7.5 s idle loop stayed 59–71 iterations/sec past the 5 s
  refresh.
- The prior fixes did **not** change OIZG/mb1 querying: `BUG-144`/`STD-253` are
  the remaining "elephant". `BUG-098` is the pre-existing non-Ollama probe-noise
  card linked into `BUG-144`.

## Current problem evidence

### ORT side (`BUG-144`)

- `crates/opencode-cli/src/main.rs:843`: for `Run`/`Serve`/`Web`/`Acp`, a
  background `ollama::probe()` runs whenever `ollama.explicitly_configured()`.
  A TUI launch spawns a `serve` child, so the server process still probes at
  startup.
- `crates/opencode-provider/src/ollama.rs:109`: `explicitly_configured()` is
  true when a host OR model is configured; it does not check whether the
  effective provider/model is `ollama`.
- `crates/opencode-provider/src/ollama.rs:299`: probe issues
  `GET <base_url>/models` then `GET <host>/api/tags` with a 3 s timeout.
- `BUG-098` observed a configured
  `http://matrillobase1.tail35841.ts.net:11436/v1` endpoint being probed on
  non-Ollama runs. Current operator config has `~/.config/opencode/ollama.json`
  with a model (`inkling-2-mini:latest`) and standards exports OIZG/mb1 Ollama
  URLs, so a configured remote host/model can trigger probes even on cloud
  default runs.
- `BUG-143`/`PERF-002` made these requests non-blocking for TTI, but they still
  occur and remain the owner's concern.

### Standards side (`STD-253`)

- `~/standards/opencode-config`:
  - `_opencode_rust_local_probe` (~2971) calls
    `curl -fsS -m 3 "$base/v1/models"` and parses model/context.
  - `_opencode_rust_local_discover` (~3004) loops all candidate endpoints and
    keeps the best responding one.
  - `_opencode_rust_local_run` (~3071) calls discovery before
    `_opencode_rust_profile` for normal `orti`/`ortii` launches (~3230/~3234).
  - `_OPENCODE_ORTII_ENDPOINTS` (~2954) includes OIZG endpoints
    (`oizg-rem-034.lan`, `.local`, `127.0.0.1:8089`, `192.168.1.19`,
    `192.168.1.54`); `_OPENCODE_ORTI_ENDPOINTS` (~2944) includes Jasper
    Tailscale/local/18089 candidates.
- Every unreachable candidate can add up to 3 s before ORT starts, and
  candidate probing can contact OIZG/mb1 hosts even when they are not the
  intended active provider.
- Related historical context: `INFRA-164`, `INFRA-166`.

## Owner decisions / rules

- Do not request OIZG or mb1 as providers until they are launched/selected
  (e.g. `orti`/`ortii` or explicit `ollama/...`/provider selection).
- Simplest correct approach: lazy/opt-in remote Ollama probing and provider
  registration; avoid blind sequential endpoint discovery in launcher aliases.
- Do not hardcode mb1/OIZG endpoints in ORT; host/transport policy belongs in
  standards.
- Do not edit `~/standards` from this ORT repo; `STD-253` is implemented in its
  own repo following `~/standards/AGENTS.md` (routine script/config/board work
  commits directly on standards `development`; never `main`).
- ORT implementation follows this repo's normal code workflow: one card =
  branch from `development` = PR into `development`; merge when local
  verification passes; QA on merged `development`; move card to `qa`, not
  `done`. Never merge to `main`.
- Preserve existing TTI behavior (`BUG-143`), `BUG-090`/`BUG-122`/`BUG-130`
  paths, provider picker/model limits/session model restoration, `orti`/`ortii`
  aliases and `--start/--stop/--status/--list`, and existing diagnostics in
  logs/debug.

## Execution order

Both cards are independent and in separate repos; do them in this order unless
the owner asks to parallelize across repos:

1. **`BUG-144` (ORT, primary):**
   - Gate Ollama probe and remote Ollama provider activation/registration on
     effective provider/model being `ollama` (explicit `--model ollama/...`,
     `orti`/`ortii` overlay, workspace/provider selection, explicit use).
   - A cloud-model `ort` launch with configured unreachable remote Ollama
     host/model must make zero HTTP requests and emit no Ollama diagnostic.
   - Keep explicit `ollama/...` probe/diagnostics (fixing `BUG-098` noise);
     do not add a second timeout; keep non-blocking TTI behavior.
   - Verify with automated request-counting test (local listener) plus explicit
     Ollama test, targeted tests/clippy/fmt, build, and TTI harness.
   - Branch/PR into ORT `development`, merge, move `BUG-144` to `qa`, record
     commit/PR/evidence.
2. **`STD-253` (standards):**
   - Make normal `orti`/`ortii` launch contact only the selected/known endpoint
     (hardcoded per-host map, explicit config, or cached selection), not every
     candidate; keep discovery only opt-in/bounded for `--list`/`--status` or
     explicit diagnostics.
   - Ensure plain `ort`/shell startup/sourcing issues no OIZG/mb1/Jasper
     provider probe. Preserve model/ctx validation, workspace/AGENTS rules,
     `--start/--stop/--status/--list`, SSH/tunnel paths, and down/start
     messages.
   - Verify request targets and timing before/after with stubbed endpoints or
     instrumentation; update relevant docs/invariants (`invariants/launcher-aliases.md`,
     `docs/orti-profile.md`, `docs/ortii-profile.md` as appropriate).
   - Follow standards repo AGENTS for commit/sync (development, no main), move
     `STD-253` to `qa` after verification, record evidence.
3. **Closeout:** record final cross-repo results on `BUG-139` (refinement) and
   link `H-038` from both cards; keep prior `PERF-001`/`BUG-143`/`PERF-002` in
   `qa` unless owner QA says otherwise. Report measured request counts/timing
   and any remaining endpoint/tunnel follow-ups.

## Implementation map

### ORT (`BUG-144`)

- `crates/opencode-cli/src/main.rs`
  - `resolve_ollama_startup` / `resolve_ollama_startup` callers, background
    `ollama::probe` spawn (~843), `run_server_command`/`run_server_until_shutdown`,
    `DebugCommands::Ollama` probe behavior.
- `crates/opencode-provider/src/ollama.rs`
  - `OllamaResolution::explicitly_configured`, `resolve`, `probe`.
- `crates/opencode-provider/src/bootstrap.rs`
  - `ensure_ollama_provider`, `apply_ollama_resolution`, `default_ollama_base_url`,
    provider registry construction and custom loaders.
- `crates/opencode-server/src/server.rs`
  - `new_with_storage_for_url_timed`, `load_provider_bootstrap_config`,
    `refresh_providers`, `spawn_models_dev_refresh`, startup `serve` path.
- `crates/opencode-provider/tests/ollama_remote.rs` and CLI provider tests for
  request/no-request assertions.
- `scripts/measure-startup-tti.sh` for TTI regression check.

### Standards (`STD-253`)

- `~/standards/opencode-config`
  - `_opencode_rust_local_probe`, `_opencode_rust_local_discover`,
    `_opencode_rust_local_list`, `_opencode_rust_local_run`,
    `_OPENCODE_ORTI_ENDPOINTS`, `_OPENCODE_ORTII_ENDPOINTS`, `orti`/`ortii`.
- Related docs/invariants: `invariants/launcher-aliases.md`,
  `docs/orti-profile.md`, `docs/ortii-profile.md`, `docs/llama-cpp.md`
  (only if behavior changes require it).

## Verification checklist

- ORT:
  - `cargo fmt --all --check`, targeted `cargo clippy` and `cargo test`.
  - Add/run test: non-Ollama run with configured unreachable remote Ollama host
    makes **zero** requests/no diagnostic; explicit `-m ollama/<tag>` still
    probes/reports.
  - Build debug/release QA binary; TTI harness warm/cold p50/p95 within budget.
  - Manual/network check on `ort` default launch: no OIZG/mb1/remote Ollama
    requests; `orti`/`ortii` (via standards) still reach the selected provider.
  - Record machine, OS, build/commit, warm/cold, phase/request evidence on card.
- Standards:
  - Stubbed/real endpoint test: `orti`/`ortii` normal launch contacts only the
    selected endpoint; non-selected/unreachable candidates are not requested and
    add no startup wait.
  - `ort` and shell sourcing make no OIZG/mb1 provider requests.
  - Preserve `--start/--stop/--status/--list`, SSH/tunnel behavior, and error
    messages; record before/after timing and request targets on `STD-253`.
- QA runs on merged development in each repo; never merge to `main`.

## Design constraints / pitfalls

- Do not “fix” this by hardcoding OIZG/mb1 hosts or model URLs in ORT.
- Do not make `ollama` provider disappear from the picker when configured; lazy
  behavior must remain truthful and preserve explicit selection/resume/model
  restoration.
- Do not add another independent health/readiness timeout.
- Do not break `BUG-143` prompt-first startup, `BUG-090` non-blocking startup,
  `BUG-122` update dialog, `BUG-130` dead-child fast-fail, detach/attach,
  `server_lost`, `-p` auto-submit, or model/agent overrides.
- Keep probe diagnostics available in server logs/debug; no secrets/prompt text.
- Do not use `git stash` in standards; do not touch unrelated dirty files in
  `~/standards` (there were unrelated in-progress changes at handoff time).
- Do not guess-fix unmeasured phases; capture request/timing evidence before
  and after.

## Stop conditions

- If `BUG-144` requires a provider-architecture change larger than one safe PR,
  land the probe gating/no-request fix first and file a linked follow-up for
  deeper lazy registration.
- If `STD-253` cannot remove candidate polling without breaking an active
  host/tunnel requirement, keep a single explicit fallback with a documented
  reason and file a follow-up; do not silently broaden probes.
- If endpoint/tunnel infrastructure itself needs work, file a standards infra
  card rather than changing topology here.

## Related

- `BUG-144` lazy remote Ollama provider/probe (`opencode-modded-rust`, `todo`).
- `STD-253` lazy `orti`/`ortii` endpoint discovery (`standards`, `todo`).
- `BUG-139` startup TTI umbrella (`opencode-modded-rust`, `refinement`).
- `BUG-143`, `PERF-001`, `PERF-002` completed TTI cards (`qa`).
- `BUG-098` Ollama probe noise on non-Ollama runs.
- `BUG-090`, `BUG-122`, `BUG-130` preserved startup/error behaviors.
- `INFRA-164`, `INFRA-166` ortii/orti LAN/tunnel context.
- `FUTURE-PROOFING-007` / `BENCH-005` vanilla scoreboard (Linux vanilla gap).
- `H-037` completed startup TTI handoff.
