---
id: "BUG-119"
title: "Sail flex-only Qwen model fails synchronous Chat Completions; support flex via background Responses polling"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "qa"
created: "2026-12-17"
---

# Sail flex-only Qwen model fails synchronous Chat Completions

## Intake

- Source: owner-discovered while testing ScopeMux on
  `/home/matrillo/apps/c-cpp-projects` with a `qwen-sail-experiment` profile and
  `"model": "sail/Qwen/Qwen3.6-35B-A3B"`.
- Severity: P2 — the advertised Sail Qwen model fails every turn with a 400 and
  blocks the owner's ScopeMux Qwen-via-Sail experiment; other models/providers
  still work.
- Related: `FEAT-094` (Sail Research provider) explicitly scoped out Sail
  Responses-specific behavior, but the Qwen model it registered is flex-only and
  can only run through Sail's background Responses path.

## Reproduction

`opencode.json` pins `sail/Qwen/Qwen3.6-35B-A3B` and a ScopeMux profile for it.
The turn fails with:

```
Provider error: API error: 400 Bad Request: {"error":{"message":"model \"Qwen/Qwen3.6-35B-A3B\" does not support synchronous requests without a sync-compatible service_tier; this model supports: flex","type":"invalid_request_error","param":"service_tier","code":null}}
```

Live probes against `https://api.sailresearch.com` (key from
`~/.config/opencode/.env`, never printed):

- `GET /v1/models`: `Qwen/Qwen3.6-35B-A3B` is the only model with
  `"service_tiers": ["flex"]`; the others list `asap`, `balanced`, `flex`.
- `POST /v1/chat/completions` with `service_tier: "flex"` (stream false or true)
  returns 400: `service_tier "flex" is only available for background responses
  (POST /v1/responses with background=true) or Batch work`.
- `POST /v1/responses` with `background: true, service_tier: "flex"` returns 202
  and a queued response id; `GET /v1/responses/{id}` moves `queued` ->
  `in_progress` -> `completed` in ~2.4s for `Reply with exactly: OK` and
  returns reasoning content plus the text message.
- The same background path accepts a system message in `input`, function tools
  (`{"type":"function","name":...,"parameters":...}`), returns a `function_call`
  item with `call_id`/`name`/`arguments`, and accepts a follow-up
  `function_call_output` turn.
- Foreground `/v1/responses` with `background:false` and `service_tier:"flex"`
  is rejected; `stream:true` is rejected with `background:true`.

## Root cause

`create_concrete_provider("sail", ...)` returns
`OpenAIProvider::openai_compatible`, i.e. synchronous streaming Chat Completions
(`crates/opencode-provider/src/bootstrap.rs`). The bundled Sail catalog
(`sail_models()`) registers `Qwen/Qwen3.6-35B-A3B`, but no route can serve its
flex-only tier. The rest of Sail can stay on Chat Completions.

## Required change

- Keep the bundled Sail catalog (including `Qwen/Qwen3.6-35B-A3B`).
- Add a Sail provider implementation that:
  - delegates non-flex Sail models to the existing OpenAI-compatible Chat
    Completions provider (`OpenAIProvider::openai_compatible`);
  - detects flex-only Sail models (`Qwen/Qwen3.6-35B-A3B`) and uses Sail's
    `/v1/responses` with `background: true`, `service_tier: "flex"`;
  - polls `GET /v1/responses/{id}` with a bounded timeout (env override
    `OPENCODE_SAIL_BACKGROUND_TIMEOUT_MS`, default 240s) and converts the
    completed/incomplete response into ORT's normal `StreamEvent`s and
    `ChatResponse` (reasoning, text, tool calls, usage, finish reason);
  - forwards tools, system messages, max output tokens, temperature/top_p, and
    maps a `none`/`medium` variant to `reasoning.effort` (unsupported variant
    names fall back to the server default);
  - reads Qwen reasoning text from the Responses item's `content`
    (`reasoning_text`) when `summary` is empty.
- Wire `create_concrete_provider("sail", ...)` to the new Sail provider.
- Document the flex-only background path and timeout override in
  `docs/provider-setup.md`.

## Non-goals

- Do not change the product default model or other providers.
- Do not implement Sail Batch or generic Sailbox behavior.
- Do not drop Qwen from the catalog as a workaround.

## Acceptance

- `-m sail/Qwen/Qwen3.6-35B-A3B "Reply with exactly: OK"` completes via Sail
  background Responses (reasoning + `OK`).
- A tool-bearing turn on the same model executes a tool and completes the
  follow-up turn (tool call conversion + function_call_output history).
- Non-flex Sail models (e.g. `sail/zai-org/GLM-5.3`) still use synchronous Chat
  Completions and return `OK`.
- Unit tests cover flex model detection, request option mapping, background body
  fields, reasoning-content parsing, and response-to-events conversion.
- `cargo fmt --all --check`, `cargo test -p opencode-provider`, and the live
  Sail smoke (`SAIL_MODEL=sail/Qwen/Qwen3.6-35B-A3B scripts/qa/sail-smoke.sh`)
  pass; the owner's ScopeMux Qwen-Sail workspace turn completes.

## Verification

- `cargo test -p opencode-provider`
- `cargo test -p opencode-provider --lib sail`
- Live: `SAIL_MODEL=sail/Qwen/Qwen3.6-35B-A3B scripts/qa/sail-smoke.sh`
- Live: `-m sail/zai-org/GLM-5.3 "Reply with exactly: OK"`
- ScopeMux Qwen-Sail check in `/home/matrillo/apps/c-cpp-projects`.

## Dev Notes (2026-12-17)

Implemented on `bug/BUG-119-sail-flex-only-qwen`:

- `crates/opencode-provider/src/sail.rs` (new): `SailProvider` keeps the
  OpenAI-compatible Chat Completions delegate for non-flex models and routes
  flex-only models (`Qwen/Qwen3.6-35B-A3B`) through Sail background Responses
  (`service_tier: "flex"`, `background: true`, `store: true`). It polls
  `GET /v1/responses/{id}` every 500 ms, bounded by
  `OPENCODE_SAIL_BACKGROUND_TIMEOUT_MS` (default 240000 ms), and converts the
  result into ORT `StreamEvent`s (reasoning, text, tool calls, usage, finish)
  and `ChatResponse`s. Tools, system messages, max output tokens,
  temperature/top_p, `none`/`medium` variant effort, and extra headers are
  mapped; unsupported variant labels fall back to the server default.
- File attachments: Sail Responses rejects non-PDF `input_file` parts. The Sail
  request sanitizes file parts (text/plain @file parts are dropped because the
  session already injected their text; image files become `image_url` /
  `input_image`; PDF data URLs are kept).
- `crates/opencode-provider/src/responses.rs`: added `do_background()`,
  `parse_generate_body()`, `apply_background_options()`,
  `background_error_message()`, plus reasoning-text fallback for Qwen's
  `content[].reasoning_text` when `summary` is empty. Exposed
  `finish_reason_label` and `usage_to_stream_usage` crate-internally.
- `crates/opencode-provider/src/bootstrap.rs`: Sail provider construction now
  returns `SailProvider`; the bundled catalog keeps all 10 models, including
  `Qwen/Qwen3.6-35B-A3B`.
- `docs/provider-setup.md`: documented the flex-only background path and the
  timeout override.

## QA evidence — 2026-12-17 (self-QA; owner-confirmed running)

Target: `bug/BUG-119-sail-flex-only-qwen`, built binary
`target/debug/opencode-modded-rust` with the pinned native bundle
`linux-x86_64-b116e1e87608`.

- `SCOPEMUX_PREBUILT_DIR=... cargo test -p opencode-provider`
  -> 200 passed (176 unit + 9 + 6 + 2 + 7 integration), 0 failed.
- `cargo fmt --all --check` -> clean.
- `cargo clippy -p opencode-provider --all-targets` -> completed with only
  pre-existing warnings; no new warnings in `sail.rs` or the new
  `responses.rs` functions.
- Live Sail (key from `~/.config/opencode/.env`, never printed):
  - `run -m sail/Qwen/Qwen3.6-35B-A3B "Reply with exactly: OK"` -> `Assistant:
    OK`, exit 0.
  - `run -m sail/Qwen/Qwen3.6-35B-A3B "Use a tool to list ... then reply ..."`
    -> tool turn completed, exit 0.
  - `run -m sail/zai-org/GLM-5.3 "Reply with exactly: OK"` -> `Assistant: OK`,
    exit 0 (non-flex Chat Completions regression).
  - `SAIL_MODEL=sail/Qwen/Qwen3.6-35B-A3B scripts/qa/sail-smoke.sh` ->
    `PASSED (text + tool turn on sail/Qwen/Qwen3.6-35B-A3B)` (isolated server).
- ScopeMux owner-workspace path (`/home/matrillo/apps/c-cpp-projects`, workspace
  `opencode.json` untouched: `model` + `qwen-sail-experiment` profile both
  `sail/Qwen/Qwen3.6-35B-A3B`):
  - Cold-map session `ses_ffa0f3dbcc3d4beba369705fdde65663`: prompt
    `@c-alpha-bank/src/database.c can you explain this file?` completed in 10.0s
    with reasoning, a `read` tool call, `tool_result`, and a final explanation;
    no provider error. Cold map logged the expected BUG-116 bounded fallback:
    `provider=generic profile="qwen-sail-experiment" fallback_reason="provider_unavailable"`.
  - Warm-map session `ses_a3b50228f0494e8a8e1fd0e883df87cc`: prompt completed in
    10.0s with final text; log line:
    `retrieval provider selected provider=scopemux profile="qwen-sail-experiment" representation=Search candidates=3 budget=400 fallback_reason="none"`.
  - QA server on port 4198 stopped after checks; no orphaned serve process
    remains.
- Landed: PR #290 merged into `development` as `6c06af7` on 2026-12-17; CI
  `fmt`, `check`, `clippy`, `test`, and `native (ubuntu-22.04)` all passed.
- Machine/owner verification (matrillobase1, 2026-12-17):
  - Artifact-first `ort` was still on stable `v0.1.21` (`cd98299...`), which
    predates BUG-119. Installed the rolling preview artifact with
    `ort-install --channel preview`; `.channel` is `preview` and
    `~/.local/share/ort/bin/current` resolves to
    `6c06af7687b1a4b8e28c90272d0fd5a4ea4feea8` (binary contains
    `OPENCODE_SAIL_BACKGROUND_TIMEOUT_MS`). The channel briefly reverted to
    stable/`cd98299` at 16:21 and was reinstalled preview at 16:30.
  - A fresh `ort -s ses_a4ff4326c6f54cff9becd69058e85b2f` launched from
    `/home/matrillo/apps/c-cpp-projects` ran the TUI/server from
    `bin/6c06af76.../opencode-modded-rust` and loaded the existing session.
  - Sent `Reply with exactly: OK` in that session through the new TUI:
    assistant replied `OK` at 16:32:20 with `finish=stop` and no error; the
    session's earlier failed turns remain in history.
  - Stopped the stale old-binary TUI/server for that session (port 3188,
    PIDs 3813349/3813403) so a relaunch uses the fixed artifact.
  - Owner confirmed: "fantastic, it is running now!!!".
  - Owner test in `/home/matrillo/apps/c-cpp-projects/c-alpha-bank` attached
    `@c-alpha-bank/src/account.c` and asked whether scopemux was working. The
    agent replied that the file has 86 lines with three functions:
    `createAccount()` (appends a new record with `"ab"` mode), `viewAccounts()`
    (reads and prints all records), and `deposit()` (finds a record by account
    number and overwrites it in-place using `fseek` + `fwrite`). It also noted
    that after `fread` the position is at the end of the record, so seeking
    back by `sizeof(Account)` works only if the file is truly fixed-offset
    records, and ended with: "Scopemux is working. What do you want to do
    next?".
  - Keep the host on `preview` (or use `OPENCODE_RUST_USE_CHECKOUT=1` with a
    rebuilt checkout) until a stable release includes BUG-119; if `ort` reverts
    to the old error, rerun `ort-install --channel preview`.

Known limitations: flex background jobs are polled and replayed after
completion (no incremental token streaming; short replies complete in ~2.4s and
the workspace turns in ~10s); the default wait bound is 240s; Sail Batch is not
implemented.

## Disposition

Fixed and owner-confirmed running on matrillobase1 — flex-only Qwen is served
through Sail background Responses with polling; the owner's ScopeMux Qwen-Sail
workspace/session turn completes and the existing session is past the error.
Card remains in `qa` pending explicit completion/acceptance.
