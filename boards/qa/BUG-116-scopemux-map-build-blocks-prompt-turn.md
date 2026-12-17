---
id: "BUG-116"
title: "ScopeMux initial map build blocks the prompt turn with no timeout or generic fallback (session appears stalled)"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/workspace-intelligence.md"
status: "qa"
created: "2026-12-15"
updated: "2026-12-16"
---

# ScopeMux initial map build blocks the prompt turn (session appears stalled)

> **ID correction (2026-12-16):** this ScopeMux map-build card was originally
> filed/merged as `BUG-111` (H-032, PR #283). It is now `BUG-116` because
> `BUG-111` belongs to the earlier child-task permission card (PR #276).
> Git/PR history may still show the old id.

## Intake

- Source: owner report (2026-12-14). Owner configured a `scopemux` capability
  profile for `opencode-go/deepseek-v4.1-flash` in
  `/home/matrillo/apps/c-cpp-projects/opencode.jsonc`, attached
  `c-alpha-bank/src/account.c`, and the TUI session
  (`ses_88396fce952e470aa1706b43987cec5d`) sat at the user message with no
  assistant reply (session was left ~2h before it was closed).
- Severity: P1 — no assistant output at all; the only workaround is to disable
  the ScopeMux profile. Violates the invariant that provider failure/exhaustion
  MUST degrade to generic retrieval and the task MUST still complete.
- Product: `opencode-modded-rust` (native scopemux provider + prompt retrieval).

## Reproduction (deterministic)

1. In `/home/matrillo/apps/c-cpp-projects` (multi-project sandbox; 24 subprojects
   plus `terminal-chat-llm/vendor/{curl,json-c}`), start the ORT server and send
   one prompt with a file part, using a model that matches a `scopemux` profile:

   ```bash
   sid=$(curl -s -X POST 'http://127.0.0.1:3199/session?directory=/home/matrillo/apps/c-cpp-projects' \
     -H 'content-type: application/json' -d '{}' | jq -r .id)
   curl -s -X POST "http://127.0.0.1:3199/session/$sid/prompt" -H 'content-type: application/json' \
     -d '{"message":"can you explain this file?","model":"opencode-go/deepseek-v4.1-flash",
          "parts":[{"type":"file","url":"file:///home/matrillo/apps/c-cpp-projects/c-alpha-bank/src/account.c","filename":"account.c"}]}'
   ```

2. Observe: `/session/status` reports `busy` for many minutes; no assistant
   message is produced; the `retrieval provider selected` log line is never
   emitted for the turn (retrieval has not returned). CPU is pinned and server
   RSS climbs past 1 GB while the `scopemux-map:<root>` worker thread stays in
   state `R` parsing the workspace.

## Evidence (2026-12-14, installed artifact v0.1.19, native scopemux compiled in)

- `strings` on the shipped binary confirms native symbols: `workspace map
  unavailable`, `scopemux_queries_missing`, `scopemux-map:`.
- Same prompt against a small workspace
  (`/home/matrillo/apps/c-cpp-projects/c-alpha-bank`, 7 C files) completes
  retrieval quickly and logs:
  `retrieval provider selected provider=scopemux profile="deepseek-experiment" representation=Search candidates=20 budget=400`,
  and injects the expected bounded `<system-reminder>ScopeMux search context ...`
  (see BUG-112 for the log-volume side of the same run).
- Against the full workspace the map build parsed 1,112 discovered code files,
  of which **1,038 are under `terminal-chat-llm/vendor`** (vendored curl/json-c),
  e.g. `vendor/curl/lib/vtls/openssl.c`, `vendor/json-c/tests/*.c`. The map
  worker was still parsing `vendor/curl` after ~5.5 minutes, RSS > 1 GB, and
  stderr had grown to ~2.5 GB before the repro was killed.
- The turn's model call never starts because retrieval is awaited before the
  user message/model request proceeds (`crates/opencode-session/src/prompt.rs`
  around the `retrieve(...).await` call).

## Root cause

`opencode_session::retrieval::retrieve()` awaits
`ScopemuxProvider::retrieve()` (`crates/opencode-scopemux/src/provider.rs`),
which calls `crate::shared_registry().acquire(&request.workspace_root)`
**synchronously**. `WorkspaceMapRegistry::acquire` blocks on
`init_rx.recv()` (`crates/opencode-scopemux/src/supervisor.rs`) while
`worker_main` → `build_initial` parses the entire workspace root. There is:

- no timeout / cancellation on the initial build,
- no progress or partial result,
- no degrade-to-generic while it runs (the fallback only triggers after the
  provider returns `Err`), and
- a blocking call inside an async task, occupying a Tokio worker for the whole
  build.

The workspace root is the whole multi-project session directory, and map
discovery does not exclude `vendor/` (it is absent from `EXCLUDED_DIRS` in
`crates/opencode-types/src/workspace.rs`), so the build indexes a full vendored
curl/json-c tree the user never asked about.

## Required changes (decided; implement these, not a workaround)

1. **Never block the prompt turn on initial map build.** `acquire`/`build_initial`
   must not run on a Tokio worker and must not be awaited unbounded. Start/await
   the build via `spawn_blocking` (or make the supervisor capability async), and
   have retrieval wait at most a short bounded timeout for the map to become
   ready. Default timeout: **5 s**, overridable via
   `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS`. On timeout or any build error, the
   provider returns unavailable so `retrieval::retrieve` falls back to the
   generic provider for that turn and the turn completes normally.
2. **Let the build continue off-path.** After a turn falls back, the worker keeps
   building; a later turn can use the map once fresh. Report freshness
   (`Unknown`/`Lagging`/`Fresh`) rather than blocking silently.
3. **Exclude vendored dependency trees from map discovery.** Add `vendor` to
   `EXCLUDED_DIRS` (`crates/opencode-types/src/workspace.rs:94`) — shared by the
   supervisor, watcher, and grep — and add a test that `vendor/` files are not
   discovered. (Do not narrow the session workspace root itself; the root stays
   the session directory.)
4. **Surface the fallback.** Record the fallback reason
   (`ProviderUnavailable` / timeout) and keep the existing
   `retrieval provider selected` log accurate (`provider=generic`, profile
   recorded) so the stall is diagnosable instead of silent.

## Done When

- A file-part prompt on a large workspace with a `scopemux` profile returns an
  assistant reply within the bounded timeout (via ScopeMux when the map is ready,
  otherwise via generic fallback with a recorded reason).
- No prompt turn blocks indefinitely on initial map build; no Tokio worker is
  occupied by `build_initial`.
- `vendor/` code files are excluded from the map. On this workspace the map
  discovery drops from ~1,112 files to ~74 non-vendored files.
- Tests: (a) a slow/unready map build triggers generic fallback and the turn
  completes; (b) `vendor/` is excluded from discovery; (c) supervisor build runs
  off the async runtime thread.

## Links

- `BUG-112` unbounded scopemux-core logging during the same build
- `BUG-103` per-session memory bound (related RSS risk)
- `SCOPE-015` persistent workspace map foundation
- `SCOPE-020` ScopeMux live-usage / owner-QA gate (this defect blocks a clean pass)
- `invariants/workspace-intelligence.md` (degrade-to-generic requirement)
- Session: `ses_88396fce952e470aa1706b43987cec5d` (dir `/home/matrillo/apps/c-cpp-projects`)

## Disposition

Open — filed from owner report 2026-12-14; reproduced 2026-12-14.

## Work note — 2026-12-16 (wrap-up before handoff)

- Implementation not started; no branch or PR created. Local `development` is at
  `d7a23cc` and includes `H-032` plus this card.
- Confirmed the root-cause path in current code: `ScopemuxProvider::retrieve`
  calls `shared_registry().acquire(...)` synchronously; `acquire` blocks on
  `init_rx.recv()` while `worker_main` -> `build_initial` parses the workspace;
  `opencode_session::retrieval::retrieve` awaits the provider before the prompt
  proceeds; `EXCLUDED_DIRS` in `crates/opencode-types/src/workspace.rs` does not
  contain `vendor`.
- Next implementer: follow `H-032` PR 2 (`BUG-116`) after PR 1 (`BUG-112`):
  `spawn_blocking` + bounded wait (`OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS`, default
  5 s), keep the worker building in the background, return unavailable/timeout
  so retrieval falls back to generic, report freshness, add `vendor` to
  `EXCLUDED_DIRS`, and add the slow-build, vendor-exclusion, and off-runtime
  tests.
- Repo note: the main checkout was in use by another session on
  `feature/FEAT-099-explicit-tui-launch`; use a separate worktree on
  `development` for ScopeMux PR flows (AGENTS.md).

## QA evidence — 2026-12-16 (merged development `dc162fe`)

- Merged as PR #283 (`dc162fe`) after PR #282; merged `development` build verified.
- Implementation:
  - supervisor registers the map before readiness and waits with a bounded
    timeout (`TimedOut`, freshness=unknown); the worker keeps building in the
    background and later acquire reuses the ready map.
  - provider runs `acquire_with_timeout` inside `tokio::task::spawn_blocking`
    with `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS` (default 5000 ms).
  - `vendor` added to shared `EXCLUDED_DIRS` (`crates/opencode-types/src/workspace.rs`).
  - generic fallback records `provider_notes` with the timeout/unavailable
    reason; prompt logs `retrieval provider selected` with `provider=generic`,
    profile, and `fallback_reason=provider_unavailable`, and stores
    `retrieval_fallback_reason` metadata.
- Packaged binary: release CLI built with `SCOPEMUX_PREBUILT_DIR` set to the
  clean native bundle `opencode-native-macos-aarch64-b116e1e87608` (core pin
  `b116e1e876088958128b07d23f3822ae7a8b1f5c`); binary
  `~/.shared-target/release/opencode-modded-rust` (51 MB).
- QA workspace: `~/worktrees/scopemux-qa-h032` with `src/account.c` plus 200
  vendored `.c` files under `vendor/curl/lib` and `vendor/json-c`, and
  `opencode.jsonc` `deepseek-experiment` profile (`*/deepseek-v4.1-flash`,
  budget 400, fallback generic).
- Commands/results on QA server port 4098 (`/tmp/h032-qa-server2.log`):
  - `scripts/scopemux-qa-server.sh --binary <release> --workspace <ws> --port 4098`
  - `curl -s http://127.0.0.1:4098/config` (primes server config state from workspace config)
  - `scripts/scopemux-qa-check.sh --url http://127.0.0.1:4098 --workspace <ws> --file src/account.c --log /tmp/h032-qa-server2.log --expect scopemux`
    -> `PASS`, `observed: scopemux`, `candidates: 18`; log line:
    `retrieval provider selected provider=scopemux profile="deepseek-experiment" representation=Search candidates=18 budget=400 fallback_reason="none"`.
  - Non-aborting prompt (`prompt_async`, message referencing `@src/account.c`)
    produced an assistant reply in 6s (`account_balance` returns
    `balance_cents` / 0 on null), confirming the turn completes.
- Forced bounded-fallback run on port 4100 with `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS=0`
  (`/tmp/h032-qa-fallback-fresh.log`): fresh session prompt logged
  `retrieval provider selected provider=generic profile="deepseek-experiment" representation=Search candidates=0 budget=400 fallback_reason="provider_unavailable"`;
  assistant reply produced in 6s. (Generic provider returns no retrieval
  candidate for `file://` seed URLs; the file part itself is still attached and
  the turn completes.) A follow-up turn on port 4099 reused the background-built
  map and logged `provider=scopemux ... candidates=18`.
- Vendor exclusion: `cargo test -p opencode-scopemux --features native vendor_files_are_not_discovered_or_indexed`
  passed; map file count is 1 (only `src/kept.c`) and vendor-edited files do not
  change map revision/search. `cargo test -p opencode-types` 14 passed.
- Other checks: `cargo check --workspace` passed; `cargo test -p opencode-session --lib retrieval::`
  13 passed including `timed_out_map_build_falls_back_to_generic_with_reason`;
  new provider/supervisor tests passed (`slow_initial_build_times_out_and_continues_in_background`,
  `native_slow_map_build_times_out_with_freshness_and_continues_background`,
  `native_retrieval_wait_runs_off_the_tokio_runtime_thread`).
  `cargo test -p opencode-scopemux --features native` had 43 pass and 2
  pre-existing failures (`native_provider_handles_absolute_file_seed`,
  `unlink_removes_nodes`) reproduced on base `development` on this macOS host;
  PR CI native (ubuntu) passed.
- No `main` deployment; card remains in `qa` pending verification on `development`.
