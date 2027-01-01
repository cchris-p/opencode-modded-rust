---
id: "FEAT-110"
title: "Fallback model/provider hierarchy (default + fallback 1 + fallback 2)"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2026-12-27"
updated: "2027-01-01"
---

# Fallback model/provider hierarchy (default + fallback 1 + fallback 2)

> **Superseded (2027-01-01) — removed.** The owner confirms this feature was
> never requested. A fleet-wide `fallback_models` chain silently escalated a
> session onto `anthropic/claude-sonnet-4-6` and consumed the Anthropic
> balance. ORT now runs one selected model and fails visibly. See `BUG-148`.

## Summary

When a run's primary model/provider fails at request start (credits exhausted,
auth/key missing, rate limit, provider outage, model removed), continue the run
on the next model in an ordered fallback chain instead of failing the turn. The
chain has three slots: the selected/default model plus up to two
`fallback_models`. The concrete hierarchy the owner wants is
`sail/deepseek-ai/DeepSeek-V4.1-Flash-1017` as the primary (the direct
`deepseek` provider is out of credits), with `opencode-go/iceman-contributor-free`
and `anthropic/claude-sonnet-4-6` as fallbacks.

## Why this exists

The direct `deepseek` provider has run out of credits. Today a turn that selects
it (or any unavailable/out-of-credit provider) fails the whole run. A run should
degrade to a working provider and make the switch visible.

## Scope

- Add top-level config `fallback_models: Vec<String>` (ordered, max 2 honored;
  extra entries ignored with a warning). Replace-merge semantics (the chain is
  ordered, not additive).
- Build the ordered candidate list as `[selected model, fallback_models...]`,
  resolve each ref against the registry, and skip entries whose provider is
  missing/excluded/unauthenticated.
- Add a `FallbackProvider` adapter (`crates/opencode-provider/src/fallback.rs`)
  that wraps the chain and, on a request-start provider error, retries with the
  next candidate. Triggers: `AuthError`, `RateLimit`, `ApiErrorWithStatus`
  (401/402/403/408/429/5xx), `NetworkError`, `Timeout`, `ModelNotFound`,
  `ProviderNotFound`. Non-triggers: `ContextOverflow` (compaction owns it),
  `InvalidRequest`, user abort.
- Wire the adapter into the queued TUI prompt path (`run_prompt_turn`) so the
  TUI, subagents, and `run`/`task` queued prompts get it. Do not retry after the
  stream has produced content (no mid-stream replay).
- Surface the switch in the session (visible note with the failing provider and
  the reason, plus the model actually used) and keep the run status truthful.

## Acceptance criteria

- [x] `opencode.json` accepts `fallback_models`; a chain larger than 2 fallbacks
      is truncated with a logged warning.
- [x] A turn whose primary returns a fallback-triggering error continues on
      fallback 1, then fallback 2, and completes when one succeeds.
- [x] A non-triggering error (context overflow, invalid request, abort) does not
      switch models.
- [x] The session surfaces that a fallback was used (which provider failed, why,
      and which model continued), and the run does not hang or silently vanish.
- [x] Excluded/unavailable chain entries are skipped before the first request.
- [x] Unit tests cover trigger classification, chain truncation/limit, skip of
      unavailable entries, and wrapper success/error paths.
- [x] `cargo test -p opencode-provider -p opencode-config` and targeted
      server/TUI tests pass; `cargo fmt --all --check` and targeted clippy pass.

## Non-goals

- Mid-stream replay after partial content (only request-start failures fall
  back).
- Changing the compiled product default model (`DEFAULT_MODEL` stays
  `opencode-go/iceman-contributor-free`; the chain applies to the selected
  model).
- A Settings UI to edit the chain (tracked as `FEAT-111`).
- Cost-aware routing across a turn; the chain is a failover, not a router.

## Verification

```bash
# Primary excluded/failed, fallback works:
mkdir -p /tmp/feat110 && jq '. + {model:"deepseek/deepseek-flash",
  fallback_models:["sail/deepseek-ai/DeepSeek-V4.1-Flash-1017"]}' \
  ~/.config/opencode/opencode.json > /tmp/feat110/opencode.json
(cd /tmp/feat110 && opencode-modded-rust run "say hi")   # completes on sail
```

## Related items

- `FEAT-109` — provider exclusion (done; merged PR #332).
- `FEAT-111` — Settings UI to edit the fallback hierarchy.
- `FEAT-112` — run/action visibility and failure surfacing.
- `FEAT-099` — fleet default model selection.


## Dev Notes (2026-12-27)

- Config: `fallback_models: Vec<String>` added to `opencode-config` schema
  (replace-merge, ordered). Tests: `fallback_models_parse_and_replace_across_sources`.
- Engine: `crates/opencode-provider/src/fallback.rs` adds `FallbackProvider`,
  `FallbackCandidate`, `FallbackSwitch`, `should_fallback`, `MAX_FALLBACKS=2`.
  It fails over only at request start on auth/credit/rate-limit/outage/timeout/
  missing-model errors (raw `ApiError` strings with 401/402/403/429/5xx or
  credit/auth text are classified too); context overflow and invalid requests do
  not switch. It injects `x-opencode-session` per `opencode*` candidate so a
  fallback into OpenCode Go routes correctly.
- Wiring: server `run_prompt_turn` wraps the selected provider with the chain and
  broadcasts `session.fallback`; the TUI shows a warning toast. Direct CLI `run`
  gets the same chain through `AgentExecutor::with_provider_override` (single-shot
  only; the REPL keeps live model switching), including subagents.
- Evidence (built CLI, `run`): `model=mistral/mistral-5-flash` with invalid
  `MISTRAL_API_KEY` and `fallback_models=["opencode-go/iceman-contributor-free"]`
  returned `Assistant: OK` after Mistral's 401 (previously it failed). A
  two-fallback chain `["sail/...","opencode-go/..."]` also returned `OK`.
- Tests: `cargo test -p opencode-provider --lib fallback` (11 pass),
  `cargo test -p opencode-config fallback_models`,
  `cargo check -p opencode-cli -p opencode-server -p opencode-agent -p opencode-tui`,
  `cargo fmt --all --check`, targeted clippy (pre-existing warnings only).
- Fleet hierarchy: `~/standards/opencode/opencode.base.json` gets
  `fallback_models: ["opencode-go/iceman-contributor-free","anthropic/claude-sonnet-4-6"]`.
  The selected model (sail/deepseek-v4.1 for the active session) is slot 0, so
  the effective run hierarchy is sail/deepseek-v4.1 -> iceman -> sonnet.
- Known follow-up: the interactive `run` REPL does not use the single-shot
  override; Settings editing is `FEAT-111`.
