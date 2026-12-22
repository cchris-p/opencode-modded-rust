---
id: "BUG-129"
title: "Plugin host stalls on Content-Length frames larger than the Bun read chunk, breaking OpenAI/Codex OAuth requests with plugin response timeout"
priority: "P1"
type: "bug"
area: "BUG"
spec: "docs/provider-setup.md"
status: "qa"
created: "2026-12-22"
updated: "2026-12-22"
---

# Plugin host stalls on large Content-Length frames

## Intake

- Source: owner report (2026-12-22), observed in session
  `ses_7ea97a6ae4ba4744b4da8d2bfba0c436` on `matrillosub1` (`provider=openai`,
  `model=gpt-6-astra`).
- Severity: P1 — the OpenAI/Codex OAuth path fails every real turn with
  `Network error: plugin subprocess error: plugin response timeout`; other
  providers remain usable as a workaround.
- Product: `opencode-modded-rust` (plugin host framing / OpenAI OAuth plugin
  auth fetch bridge).
- Reporting context: `openai-auth-status` reported the OAuth credential valid
  (~14397 min), and the account's Codex catalog
  (`GET https://chatgpt.com/backend-api/codex/models?client_version=1.0.0`)
  listed `gpt-6-astra` with `visibility: list`; neither auth nor model access
  was the cause.

## Reproduction

1. On `matrillosub1`, have the stored OpenAI OAuth credential and start a
   session with `provider=openai` / `model=gpt-6-astra` (e.g. session
   `ses_7ea97a6ae4ba4744b4da8d2bfba0c436` in `/home/matrillo/apps/aa-studies`).
2. Send a prompt. Every turn fails after ~30s:
   - `~/.local/share/opencode/traces/server.log`:
     `Provider error for session ...: Network error: plugin subprocess error: plugin response timeout`
     with `provider_id=openai model_id=gpt-6-astra`.
   - The Codex auth `bun run ~/.cache/opencode/plugin-host.ts` child is stuck in
     `R` state burning ~100% CPU.
3. Direct plugin-host reproduction (no secret printed) against a local HTTP
   endpoint:
   - a 5,000-byte `auth.fetch.stream` body completes;
   - a 10,000-byte body produces no response and no HTTP request; the plugin
     host hangs.
   - The real Codex request body includes the system prompt/context and is far
     larger than 10 KB.

## Root Cause

`crates/opencode-plugin/host/plugin-host.ts` (`readExact`) called
`process.stdin.resume()` and then read Content-Length frames with
`reader.read(remaining)` and `await once("readable")`. Under Bun, when the body
exceeds the internal read chunk (~4–8 KB), `read(remaining)` returns `null`
while bytes are already buffered, and the awaited `readable` event does not fire
again for those buffered bytes. The frame never finishes, so
`handleAuthFetchStream` never sends the initial status/headers result and ORT's
30s `PluginSubprocess` RPC timeout fires as `plugin response timeout`. The
stuck host also remains alive burning CPU (compounding `BUG-102`).

## Related Items

- `BUG-102` — Orphaned `plugin-host` subprocesses outlive their server and keep
  burning CPU (same stuck-host symptom; lifecycle cleanup is separate).
- `BUG-083` — bounded live plugin-host hook timeout (older plugin-host wedge).
- `BUG-100` — streaming errors through the custom fetch proxy dropped upstream
  body.
- `BUG-101` — OpenAI Codex OAuth opaque 400 / skipped chat fallback.
- `BUG-104` — OpenAI catalog inaccuracy across auth modes.
- `START-032` (archive) — vanilla Codex authentication parity.

Duplicate search: no existing card covers the Content-Length framing stall or
`plugin response timeout`; `BUG-102` covers orphan cleanup only, not why the
host wedges.

## Fix

- `crates/opencode-plugin/host/plugin-host.ts`: replace the
  `resume()`/`read(remaining)`/`readable` loop with a queued `stdin`
  `data`-event buffer. `readExact(n)` waits until at least `n` bytes are queued,
  copies out the frame, and leaves the remainder queued for the next header/body
  read. Remove the `process.stdin.resume()` call; the `data` listener drives the
  stream.
- `crates/opencode-plugin/src/subprocess/loader.rs`: added
  `large_frames_round_trip_through_plugin_host`, which spawns the embedded host
  script against `tests/fixtures/echo-plugin.ts` and round-trips 20 KB and
  128 KB hook frames (skips cleanly when neither Bun nor Deno is available).

## Verification

- Direct host harness (matrillosub1): 10 KB / 50 KB / 200 KB / 500 KB frames
  fail on the old reader and complete with the buffered reader; 500 KB in ~67 ms.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-plugin --lib -- --test-threads=1`
  — 6 passed, 0 failed (includes `large_frames_round_trip_through_plugin_host`,
  ~0.25s).
- `cargo fmt --all --check` — pass.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-plugin --all-targets`
  — pass (pre-existing warnings only).

## PR / Merge / Release

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/314 (base
  `development`) — required CI checks passed.
- Merge commit: `c4d1a6a` (PR #314, merged into `development`).
- Release: `v0.1.27` published from `main` merge `8f434a1`
  (`https://github.com/cchris-p/opencode-modded-rust/releases/tag/v0.1.27`),
  assets + manifest verified. Hosted macOS leg was cancelled for capacity; the
  self-hosted `macos-oizg` fallback built successfully and `publish` succeeded.
- Fleet deploy: `standards-deploy-ort-poll` deployed `8f434a1` using report
  `standards-deploy-ort-20261222T152715Z.tsv`. Verified on `jasper`, `webapps`,
  `matrillobase1`, `matrillosub1`, and `j8rsxy`; skipped unreachable active
  `matrillosub2`, `xp-farmer`, `panda-express`, and inactive `webappssub1`,
  `webappssub2`, `moldavite`.

## Deployment / QA Evidence (2026-12-22)

- `matrillosub1` now has `bin/current ->
  8f434a15eaf3c56f2f9f17cddbf312004d2ba2d0`; `opencode-modded-rust version` =
  `opencode-modded-rust 0.1.27`.
- After running the new binary (`models`), `~/.cache/opencode/plugin-host.ts`
  contains the queued `stdin` data-listener reader (`stdinWaiters`).
- Direct harness against the cached deployed host script with the builtin Codex
  auth plugin and a local streaming endpoint: 10,000-byte body completed in
  0.013s and 200,000-byte body in 0.056s; both returned the stream result and
  `auth.fetch.stream.end`.

## QA Handoff

- After deploying/restarting the affected ORT server: restart the ORT server
  for the affected session (the old `bun plugin-host.ts` child is still running
  the pre-fix script and stays stuck at ~100% CPU until restarted) and confirm
  an OpenAI/Codex OAuth `gpt-6-astra` turn succeeds instead of timing out after
  30s.
- Existing stuck plugin-host processes from pre-fix binaries (`461157` /
  `3821402` on `matrillosub1`) should be reaped/restarted with their servers;
  the deployed binary's startup reaper/restart path does not retroactively fix
  already-running children.

## Disposition

Fix merged into `development` (`c4d1a6a`), shipped in `v0.1.27` (`8f434a1`),
and fleet-deployed/verified on active machines. Card remains in `qa` pending
live-session restart confirmation of an OpenAI/Codex turn.
