---
id: "BUG-101"
title: "OpenAI Codex OAuth path returns an opaque 400 for non-Codex model ids and skips the chat-completions fallback"
priority: "P1"
type: "bug"
area: "BUG"
spec: "docs/provider-setup.md"
status: "done"
created: "2026-12-12"
updated: "2026-12-16"
---

# OpenAI Codex OAuth path returns an opaque 400 for non-Codex model ids and skips the chat-completions fallback

## Intake

- Source: owner report (2026-12-12), reproduced in ORT session
  `ses_d33040524bd545008b82ca68a0e94ea2` (dir `/Users/lapis/standards`).
- Severity: P1 — with a stored ChatGPT/Codex OAuth credential, any OpenAI model
  that the Codex backend does not serve fails the turn, and the failure carries no
  actionable detail (the provider error body is discarded).
- Product: `opencode-modded-rust` (OpenAI provider: Responses transport +
  custom-fetch proxy + transport selection).
- Related: `START-029` (Codex 5.5 compatibility, still in refinement),
  `BUG-091` (provider stream silently treated as complete),
  `BUG-118` (empty-assistant-turn 400 wedge; formerly BUG-067), held
  `match-vanilla-codex-authentication-parity`.

## Symptoms

- `openai-auth-status` reports the credential valid (`openai: oauth, valid`).
- Sending a prompt on an OpenAI model fails the turn with:

  ```
  Provider error: API error (status 400): custom fetch stream request failed with status 400
  ```

- The message says nothing about *why* (no upstream body, no model name, no hint
  that the model id is the problem).

## Reproduction

1. Have a stored ORT OpenAI OAuth credential
   (`~/Library/Application Support/opencode-ort/auth.json`, type `oauth`).
2. In `/Users/lapis/standards`, launch ORT and select an OpenAI model such as
   `gpt-5.6` or `gpt-5.6-luna`.
3. Send any prompt.

Observed in session `ses_d33040524bd545008b82ca68a0e94ea2`: two assistant turns,
both `finish_reason=error`, both with
`metadata.model_provider=openai`, `metadata.model_id` = `gpt-5.6-luna` then
`gpt-5.6`, and
`metadata.error = "API error (status 400): custom fetch stream request failed with status 400"`.

## Root cause

Two coupled defects in the OpenAI provider when the Codex custom-fetch proxy is
active (i.e. an OAuth credential is stored):

1. **No fallback, so every model is forced through `/responses`.**
   `crates/opencode-provider/src/openai.rs:1111` — when
   `get_custom_fetch_proxy("openai").is_some()`, the `resolve_with_fallback`
   closure returns the Responses error directly ("Responses generate failed while
   custom fetch proxy is active; skipping legacy fallback") instead of trying
   `chat_legacy`. Any model id the Codex backend does not serve is rejected.

2. **The upstream error body is discarded.**
   `crates/opencode-provider/src/responses.rs:1437-1443` — on a custom-fetch
   response with `status >= 400`, it returns
   `ProviderError::ApiErrorWithStatus { message: format!("custom fetch stream
   request failed with status {}", status), .. }` and never reads or includes the
   response body. Contrast the non-proxy branch just below, which returns
   `response.text()` as the message. So the actual 400 reason (e.g. unsupported
   model / invalid parameter) never reaches the user or the log.

Supporting context: the hardcoded OpenAI catalog only lists `gpt-4o`,
`gpt-4o-mini`, `gpt-4-turbo` (`openai.rs:272`), while the Responses transport
recognizes `gpt-5*` / `codex*` ids for reasoning (`openai.rs:1181-1182`). The
Codex/Responses backend only serves a specific model set, so picking a model id it
does not serve (including the `gpt-5.6*` ids used above) produces the 400.

## Impact

- The OpenAI provider path is unusable for any model the Codex backend does not
  serve, with no in-product clue why.
- Users cannot distinguish "auth expired" (also 400-adjacent surface) from
  "model not available" from "bad request", because the body is thrown away.
- `START-029` (Codex 5.5) cannot be validated until the real 400 body is visible.

## Proposed fix

1. Include the upstream response body (bounded, redacted) in the
   `ApiErrorWithStatus` message in `responses.rs` custom-fetch branch, matching the
   non-proxy branch.
2. Detect a model-not-served 400 and surface an actionable message naming the
   selected `provider/model` and listing the models the Codex backend serves
   (or directing the user to `Settings > Provider`).
3. Reconsider the unconditional "skip legacy fallback": either fall back to chat
   completions for model ids that are not Codex/Responses models, or validate the
   selected model against the Codex model set at request time and fail early with a
   clear error.
4. Align the OpenAI model picker with what the active auth mode actually serves so
   `gpt-5.6*`-style ids are not offerable if the Codex backend rejects them.

## Verification

- Re-run the reproduction on `gpt-5.6` / `gpt-5.6-luna`; the turn should fail (or
  fall back) with a message that names the model and the upstream reason, not
  "status 400".
- Confirm the working default path (`opencode-go/deepseek-v4.1-flash`) is
  unaffected.


## Disposition

- **Duplicate** — the defect (custom-fetch streaming `>= 400` discarding the
  upstream body) was fixed directly on `development` in commit `de7f0e3` under
  `BUG-100` (2026-12-12): `boards/qa/BUG-100-streaming-proxy-error-drops-upstream-body.md`.
- Provenance correction: the reproduction here is real. Session
  `ses_d33040524bd545008b82ca68a0e94ea2` lives in the ORT app DB
  `~/Library/Application Support/opencode-ort/opencode.db`, directory
  `/Users/lapis/standards`, with two assistant turns on `provider=openai`
  (models `gpt-5.6-luna` and `gpt-5.6`), both `finish_reason=error` and
  `error=API error (status 400): custom fetch stream request failed with status 400`.
- Not covered by `BUG-100` (owner decision, not fixed): whether to keep skipping
  the chat-completions fallback while the Codex custom-fetch proxy is active, and
  whether to constrain the OpenAI model picker to models the active auth mode
  actually serves.
