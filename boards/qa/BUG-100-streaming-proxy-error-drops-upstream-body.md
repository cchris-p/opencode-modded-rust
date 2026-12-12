---
id: "BUG-100"
title: "OpenAI Codex OAuth: opaque streamed 400s, and non-Codex models fail without guidance"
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

Provenance: the original report is recorded in `BUG-101` (the duplicate filed
from session `ses_d33040524bd545008b82ca68a0e94ea2`). The stale-checkout note
below is superseded by the `Related / provenance correction` section.

## Evidence / root cause

- `crates/opencode-provider/src/responses.rs` (`do_stream`, custom-fetch branch):
  on `response.status >= 400` it returned
  `ProviderError::ApiErrorWithStatus { message: "…status {n}", .. }` without
  reading the response stream, which is where the upstream body lives.
- `CustomFetchStreamResponse` (`crates/opencode-provider/src/custom_fetch.rs`)
  exposes only `status`, `headers`, and a chunk `stream` — there is no `body`
  field, so the body must be drained from the stream on the error path.
- `crates/opencode-provider/src/openai.rs` (`chat_stream`) intentionally skips the
  chat-completions fallback while a custom fetch proxy is active. This is
  required, not incidental: the bundled `codex-auth.ts` plugin rewrites **both**
  `/v1/responses` and `/chat/completions` to
  `https://chatgpt.com/backend-api/codex/responses`. A chat-completions body sent
  there would always 400, so fallback can never succeed under OAuth.
- The Codex backend serves Codex-family models. The `models.dev` catalog lists
  only `gpt-5.3-codex` in the `gpt-codex` family; `gpt-5.6` and `gpt-5.6-luna`
  are `gpt-sol`/`gpt-luna` platform models that require an OpenAI API key. That
  is the upstream `400`.

## Fix

Two parts, merged directly into `development`:

1. **Surface the body** (`de7f0e3`). On a proxied streaming `>=400`, drain up to
   4 KiB of the error stream and include it in the `ApiErrorWithStatus` message
   (falling back to the status-only message when empty). Test:
   `responses::runtime_tests::test_do_stream_proxy_error_includes_upstream_body`.
2. **Fail fast with an actionable error** (`fca7acf`). When the OpenAI custom
   fetch proxy is active, `chat`/`chat_stream` gate on `is_codex_served_model`:
   a non-Codex id such as `gpt-5.6` is rejected before the request with a message
   naming the model, explaining the Codex backend only serves Codex-family
   models, and pointing at API-key auth. Gate: `codex_oauth_model_gate`; tested
   by `openai::tests::oauth_gate_rejects_non_codex_model_only_when_proxy_active`.
   `docs/provider-setup.md` documents the model-availability rule and why the
   fallback is skipped.

## Verification

- `cargo test -p opencode-provider --lib` -> 168 passed (includes both new
  tests).
- `cargo fmt --all -- --check` clean.

## Out of scope

- Making `gpt-5.6`/`gpt-5.6-luna` work over Codex OAuth. They are not served by
  the Codex backend; the supported path is an OpenAI API key.
- Re-enabling the chat-completions fallback: the OAuth plugin rewrite makes it
  impossible, so this is a non-goal.
- Picker-level filtering of non-Codex ids (the request-time gate is the
  backstop; picker filtering can be a separate UX card).

## Completion

- `de7f0e3` — body surfaced; `fca7acf` — non-Codex models fail fast. Both merged
  directly into `development` at owner request; no PR/branch.
- Card stays in `qa` until a QA pass confirms (a) the actionable error for
  `openai/gpt-5.6` under OAuth and (b) a Codex model (`gpt-5.3-codex`) still
  reaches the backend with the body now visible on failure.

## Next Agent Instructions

**Current state:** Both fixes merged into `development` (`de7f0e3`, `fca7acf`); card in `qa`.
**Start here:** `crates/opencode-provider/src/openai.rs` (`codex_oauth_model_gate`)
and `crates/opencode-provider/src/responses.rs` (`do_stream` custom-fetch branch).
**Verify:** `cargo test -p opencode-provider --lib`; then QA the OAuth path:
`openai/gpt-5.6` must return the actionable error, `openai/gpt-5.3-codex` must
reach the backend.
**Follow-up:** if a Codex model also 400s, the surfaced body now shows the real
reason; file that as its own card.
**Do not:** re-enable the chat-completions fallback under OAuth or promote to
`done` without recorded QA/owner direction.


## Related / provenance correction

- `BUG-101` (`boards/done/BUG-101-openai-codex-oauth-400-opaque-and-no-chat-fallback.md`)
  is the duplicate report filed from the originating session
  `ses_d33040524bd545008b82ca68a0e94ea2` (`~/Library/Application Support/opencode-ort/opencode.db`,
  dir `/Users/lapis/standards`): two failed turns on `provider=openai`, models
  `gpt-5.6-luna` then `gpt-5.6`, both `finish_reason=error` and
  `error=API error (status 400): custom fetch stream request failed with status 400`.
- The provenance note above (session/card "do not exist") was a stale-checkout
  artifact: the session and the card both exist. It also tracks the deferred
  fallback/picker policy decision, which this card intentionally leaves out of
  scope.
