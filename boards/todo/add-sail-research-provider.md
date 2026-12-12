---
id: "FEAT-094"
title: "Add Sail Research as a first-class ORT provider"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "invariants/providers.md"
status: "todo"
created: "2026-12-11"
---

# Add Sail Research as a first-class ORT provider

## Summary

Sail Research (`https://api.sailresearch.com`) is an OpenAI-compatible inference
provider (Chat Completions `/v1/chat/completions`; Responses `/v1/responses`;
Anthropic Messages `/v1/messages` is beta). The fleet credential is already stored
in OpenBao `secret/env/shared` as `SAIL_RESEARCH_API_KEY` and is rendered to
`~/.config/opencode/.env` on every registered machine.

ORT cannot use Sail today. Its provider registry is built from the `models.dev`
catalog, which has no Sail entry, so no `sail` models are registered and the
provider/auth surfaces do not know the id or env var. Add Sail as a curated,
first-class provider so `-m sail/<model>` works and it appears in
`Settings > Provider`, `GET /provider`, `GET /config/providers`, and `auth list`.

## Evidence (2026-12-11)

- `https://models.opencode.ai/api.json` has no provider id/name or model matching
  `sail`/`sailresearch`.
- `crates/opencode-provider/src/bootstrap.rs`: providers come from
  `load_models_dev_cache()`; only `ensure_ollama_provider()` is injected for a
  non-catalog provider. `create_concrete_provider()` has no `sail` arm.
- Provider visibility gates: `is_v1_catalog_provider` in
  `crates/opencode-server/src/routes.rs`, `V1_PROVIDER_IDS` in
  `crates/opencode-tui/src/components/settings.rs`, and the `effective_provider_setup`
  provider list in `routes.rs`.
- Auth/env mappings: `provider_auth_status_from_runtime` in `routes.rs`,
  `AUTH_ENV_PROVIDERS` in `crates/opencode-cli/src/main.rs`; error hints in
  `unavailable_provider_hint` (`routes.rs` and
  `crates/opencode-agent/src/executor.rs`); CLI env/credential help lists in
  `cli/main.rs`.
- Sail docs: `https://docs.sailresearch.com/quickstart` (OpenAI-compatible base URL
  `https://api.sailresearch.com/v1`), `https://docs.sailresearch.com/models` (model
  ids), and `/api-reference/models-api/list-supported-models` (`GET /v1/models`
  returns only `id`/`object`/`created`/`owned_by` — no limits). Sail SDK env name is
  `SAIL_API_KEY`; the fleet's canonical name is `SAIL_RESEARCH_API_KEY`.
- ORT refuses models without declared limits (`BUG-076`,
  `AliasedProvider::ensure_model_has_limits`).

## Scope

### 1. Provider bootstrap

- Add `ensure_sail_provider(&mut ModelsData)` in
  `crates/opencode-provider/src/bootstrap.rs`, modeled on `ensure_ollama_provider()`.
  Provider id `sail`, display name `Sail Research`, npm
  `@ai-sdk/openai-compatible`, base URL `https://api.sailresearch.com/v1`, and
  `env = ["SAIL_RESEARCH_API_KEY", "SAIL_API_KEY"]` (fleet name first).
- Call it on every return path in `load_models_dev_cache()` (cache hit,
  per-provider-drift fallback, and empty-cache/bundled path) so Sail is present even
  when `models.dev` lacks it. Also add Sail to `bundled_v1_models_data()` for the
  no-cache path.
- Add a `sail` arm to `create_concrete_provider()` using
  `provider_secret(provider, &["SAIL_RESEARCH_API_KEY", "SAIL_API_KEY"])` and
  `provider_base_url()` defaulting to `https://api.sailresearch.com/v1`, returning
  `OpenAIProvider::openai_compatible(...)`. The generic `_` fallback may remain.
- Add `("sail", ["SAIL_RESEARCH_API_KEY", "SAIL_API_KEY"])` to
  `register_fallback_env_providers()`.

### 2. Models and limits

- Register the models the account can use. Preferred source: `GET
  https://api.sailresearch.com/v1/models` at implementation time (use the rendered
  key; never print it). Documented set as of 2026-12-11: `moonshotai/Kimi-K3.1-Pro`,
  `moonshotai/Kimi-K3`, `zai-org/GLM-5.3`, `zai-org/GLM-5.3-Flash`,
  `deepseek-ai/DeepSeek-V4.1-Flash-1017`, `deepseek-ai/DeepSeek-V4-Flash-0731`,
  `google/gemma-4-31B-it`, `nvidia/Gemma-4-31B-IT-NVFP4`,
  `thinkingmachines/Inkling-2-Mini`, and flex-only `Qwen/Qwen3.6-35B-A3B`. Confirm
  against `/v1/models` for the fleet key and drop anything the key cannot use.
- Declare `limit.context` and `limit.output` for every registered model from an
  authoritative source (upstream model config such as HF `config.json`
  `max_position_embeddings`, or Sail docs). Do not guess. If a source is unavailable,
  record the gap and use the upstream model's published limit with a citation. `0`
  limits make ORT refuse the model.
- Keep the bundled table small and documented (source + date) per
  `invariants/providers.md`; add a note to refresh it when Sail adds models. A dynamic
  refresh path is out of scope here.

### 3. Surfaces

- Add `sail` to `is_v1_catalog_provider`, `V1_PROVIDER_IDS`, `AUTH_ENV_PROVIDERS`,
  the `provider_auth_status_from_runtime` env map, the `effective_provider_setup`
  provider list, both `unavailable_provider_hint` maps, and the CLI environment /
  credential help lists.
- Ensure Settings > Provider reports `environment (SAIL_RESEARCH_API_KEY)` when the
  env key is set, and the missing-key hint names `SAIL_RESEARCH_API_KEY`.

### 4. Docs and tests

- Add a Sail section to `docs/provider-setup.md`: base URL, env var, model ids/limits,
  `-m sail/<model>` example, and the note that Sail reasoning models (GLM-5.3,
  Inkling-2-Mini) always reason.
- Tests: Sail models are registered from env only; `is_v1_catalog_provider("sail")`
  is true; auth status source names the env var; the missing-key hint names it;
  `create_concrete_provider` returns a provider when the env key is set; all
  registered Sail models have non-zero context/output limits.

## Non-goals

- Do not change the product default model (`opencode-go/deepseek-v4.1-flash`).
- Do not hardcode, print, or commit the key; do not add it to config. It comes from
  the fleet-rendered env.
- Do not implement Sailbox/Batch/Responses-specific behavior; the OpenAI Chat
  Completions path is the target.
- Do not add a standards `ort-sail` launcher profile here.
- Do not build a dynamic per-account model refresh in this card.

## Acceptance criteria

- `opencode-modded-rust models` (or `models --refresh`) lists the registered
  `sail/*` models with non-zero context/output.
- `opencode auth list` shows `sail  SAIL_RESEARCH_API_KEY  set` when the env key is
  present.
- `Settings > Provider` lists Sail Research and shows environment auth.
- `GET /provider` and `GET /config/providers` include `sail`.
- `./target/debug/opencode run -m sail/zai-org/GLM-5.3 "Reply with exactly: OK"`
  returns `OK` (or the chosen test model).
- With the env key unset, the error names `SAIL_RESEARCH_API_KEY` and does not panic.
- `cargo fmt --all`, `cargo clippy`, and
  `cargo test -p opencode-provider -p opencode-server -p opencode-tui -p opencode-cli`
  pass (set `SCOPEMUX_SKIP_NATIVE_BUILD=1` if the native build is unavailable).

## Verification

```sh
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-provider -p opencode-server -p opencode-tui -p opencode-cli
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-provider -p opencode-server -p opencode-tui -p opencode-cli
set -a; . ~/.config/opencode/.env; set +a
./target/debug/opencode run -m sail/<model> "Reply with exactly: OK"
```

Record the commit/PR and live output in this card (never the key).

## Related items

- `FEAT-067` Add Novita AI to provider settings and auth surfaces (precedent)
- `BUG-076` Models require declared context/output limits
- `QA-004` Env-gated live Sail Research smoke test

## Notes

- The credential is already in OpenBao `secret/env/shared`; do not re-add it.
- ORT reloads `~/.config/opencode/.env` at launch.
- `SAIL_API_KEY` is the Sail SDK's canonical name; accept it as a fallback but keep
  `SAIL_RESEARCH_API_KEY` first.
- If the checkout is behind, fetch `origin/development` first.
