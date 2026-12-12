---
id: "BUG-100"
title: "Custom-fetch (OAuth/Codex) streaming errors discard the upstream body, surfacing only \"status 400\""
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "qa"
created: "2026-12-12"
updated: "2026-12-12"
---

# Streaming errors through a custom fetch proxy drop the upstream body

## Summary

When the Responses API stream is sent through a plugin-registered custom fetch
proxy (for example a Codex/ChatGPT OAuth plugin bridging `openai`), a `>=400`
response is converted into an error that contains only the status code. The
upstream error body (model/tool/parameter rejection) is thrown away, so the user
sees:

```text
custom fetch stream request failed with status 400
```

with no indication of *why*.

The non-streaming path already keeps the body
(`crates/opencode-provider/src/responses.rs`, `do_generate`), and the non-proxy
streaming path keeps it too; only the custom-fetch streaming branch loses it.

## Reported symptom

Reported against Codex OAuth `gpt-5.6` / `gpt-5.6-luna` runs where `/responses`
returned `400` and every turn failed with the bare status message. Auth was not
the cause (an auth failure would be `401`, and the plugin bridge still loaded).

Provenance note: the original report referenced a board card `BUG-098`, a commit
`d60753f`, and a session `ses_d33040524…` in `/Users/lapis/standards`. None of
those exist in this repository or this machine's session store; `BUG-098` is the
unrelated Ollama-probe-noise card. This card was opened for the code defect that
*is* real and reproducible in-tree. The upstream 400 root cause is still unknown.

## Evidence / root cause

- `crates/opencode-provider/src/responses.rs` (`do_stream`, custom-fetch branch):
  on `response.status >= 400` it returned
  `ProviderError::ApiErrorWithStatus { message: "…status {n}", .. }` without
  reading the response stream, which is where the upstream body lives.
- `CustomFetchStreamResponse` (`crates/opencode-provider/src/custom_fetch.rs`)
  exposes only `status`, `headers`, and a chunk `stream` — there is no `body`
  field, so the body must be drained from the stream on the error path.
- `crates/opencode-provider/src/openai.rs` (`chat_stream`) intentionally skips the
  chat-completions fallback while a custom fetch proxy is active. That is
  correct for OAuth bridging (the legacy path uses the provider `api_key`, not
  the bridged credential), so it is **not** changed here.

## Fix

- On a proxied streaming `>=400`, drain up to 4 KiB of the error stream and
  include it in the `ApiErrorWithStatus` message (falling back to the status-only
  message when the body is empty).
- Add `responses::runtime_tests::test_do_stream_proxy_error_includes_upstream_body`
  covering a `400` proxy response with a JSON error body.

## Verification

- `cargo test -p opencode-provider --lib` -> 166 passed (includes the new test).
- `cargo fmt --all -- --check` clean.

## Not in scope

- Diagnosing why the upstream `/responses` returns `400` for a given model. This
  card only makes that answer visible instead of swallowing it.
- Changing the OAuth fallback policy in `openai.rs`.

## Completion

- Merged directly into `development` (commit `de7f0e3`, 2026-12-12) at owner
  request; no PR/branch.
- Card stays in `qa` until a QA pass reproduces the proxied 400 and confirms the
  upstream body now appears in the error.

## Next Agent Instructions

**Current state:** Fixed and merged into `development` (`de7f0e3`); card in `qa`.
**Start here:** `crates/opencode-provider/src/responses.rs` (`do_stream`,
custom-fetch error branch).
**Verify:** `cargo test -p opencode-provider --lib responses::runtime_tests`.
**Follow-up:** reproduce a Codex OAuth `gpt-5.6` 400 and file the actual upstream
rejection (now readable) as its own card.
