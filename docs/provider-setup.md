## Provider Setup

`Settings > Provider` is the authoritative V1 setup path.

Use that screen to:

- choose the active provider
- choose the active model
- review the effective auth state
- review and edit the Ollama host when using local models

Behavior outside that screen is secondary:

- project or global config can still override provider behavior
- environment variables can still override provider behavior
- shell helpers such as local Ollama launch aliases are optional conveniences, not the primary setup flow

The provider screen shows the effective provider, effective model, selection source, auth source, and Ollama host source so overrides are visible instead of implicit. The selection source distinguishes the product default from an explicit launch `--model`, session restore, and tracked config or managed overrides; ambient environment model values are ignored.

When you press `Enter` on a highlighted model in `Settings > Provider`, the choice applies to the **current session only**. It is persisted when the session's next assistant turn records the model, and switching back to or resuming that session restores it; it never writes config. The model-cycle dialog has the same session-scoped behavior. To change the workspace default, press `w` in `Settings > Provider` and confirm: this writes the top-level `"model"` key in the tracked `<workspace>/opencode.jsonc` while preserving comments and other keys (creating the file if absent), and it never writes the gitignored `opencode.json` overlay. Press `d` and confirm to clear that tracked `model` pin so the product/fleet default (`opencode-go/iceman-contributor-free`) is effective again. New sessions use the current workspace/product default (or the launch `--model`, when provided).

Resuming or switching to a stored session (`--continue` / `--session`, attaching, or switching between sessions in the TUI) restores the provider/model that session last ran on instead of reverting to the current default. The newest assistant turn persists `model_provider`/`model_id`, so the model survives quitting the TUI and restarting the local server. An explicit `--model` still wins, which lets a profile launcher such as `ortii` move a resumed session to a different model on purpose. The same fallback is applied server-side for clients that omit `model` (for example `run --continue`). A session with no recorded turn uses the current workspace/product default.

`opencode-go` is the fleet-default provider and is listed in `Settings > Provider`, `GET /provider`, `GET /config/providers`, and `auth list`. Its credential is the stored OpenCode Go connection (from `utilities/opencode-connect-go`); `OPENCODE_API_KEY` is shown as its environment credential. An env-only `OPENCODE_API_KEY` does not activate `opencode-go` on vanilla OpenCode, so the stored connection is what makes it usable.

Do not pin a workspace `model` to a superseded default: a tracked `opencode.jsonc` `model` outranks the product/fleet default, so a stale pin (historically `deepseek/deepseek-flash`) silently keeps the effective model off `opencode-go/iceman-contributor-free`. Leave `model` unset in workspace config unless the workspace intentionally selects a different provider/default. When a workspace has both tracked `opencode.jsonc` and a sibling `opencode.json` runtime overlay, the overlay's `model` is ignored (other keys such as permission grants still merge); a workspace with only `opencode.json` is honored normally.

Manual selection from the picker is **session-scoped**: it applies only to the current session and is never written to config. Only the explicit confirmed "set workspace default" action writes the tracked `<workspace>/opencode.jsonc`; `opencode.json` remains for machine-local permission grants and the Ollama host, not the chat-model default.

ORT does **not** read vanilla OpenCode's `~/.local/state/opencode/model.json`; that file is vanilla state and has no effect on this product. ORT resolves the model as: explicit launch `--model` (passed to the TUI and the spawned `serve --model`; `OPENCODE_TUI_MODEL` is not read) -> the resumed or switched session's recorded model -> tracked workspace config (`opencode.jsonc`; `opencode.json` only when no tracked `opencode.jsonc` exists) / `.opencode` / managed config -> product default `opencode-go/iceman-contributor-free`. `OPENCODE_CONFIG` and `OPENCODE_CONFIG_CONTENT` still load providers and permissions, but their `model` key is ignored for the chat model.

When Ollama is highlighted, press `u` to edit the Ollama host/base URL from the same screen.

### Remote Ollama endpoints

The product resolves the Ollama endpoint at startup; a shell wrapper does not
need to probe it or export state. Precedence, high to low:

1. CLI `--model` (`ollama/<tag>`)
2. `OLLAMA_REMOTE_HOST` / `OLLAMA_REMOTE_MODEL`
3. `~/.config/opencode/ollama.json` (`{ "host": "...", "model": "..." }`)
4. `OLLAMA_HOST`
5. `http://127.0.0.1:11434`

The `ollama` provider is registered as OpenAI-compatible at `<host>/v1`, and
the configured tag is added to the provider catalog. The host and model from
`ollama.json` are provider details, not launch defaults: a bare `ort` keeps the
product/tracked workspace default (`opencode-go/iceman-contributor-free` unless config or
`--model` says otherwise). Select an Ollama model explicitly with `--model ollama/<tag>`
or a workspace config naming it; a launcher that pins a model passes `--model`
explicitly. Ollama is always reached over HTTP; the `ollama` binary is never
required or invoked.

When an endpoint is explicitly configured, startup probes `/v1/models` (falling
back to `/api/tags`) and prints the resolved URL, the config file consulted, and
the exact failure reason when the endpoint is unreachable.

Inspect the effective configuration with:

```sh
opencode-modded-rust debug ollama
opencode-modded-rust debug ollama --probe
```

## Sail Research

Sail Research is a first-class OpenAI-compatible provider with id `sail`. The
`models.dev` catalog has no Sail entry, so the product injects it at startup the
same way it injects Ollama: the provider and its model catalog are merged into
the loaded catalog on every `load_models_dev_cache()` path and into the bundled
fallback catalog.

- Base URL: `https://api.sailresearch.com/v1` (Chat Completions, Bearer auth).
- Credentials: `SAIL_RESEARCH_API_KEY` (preferred) or `SAIL_API_KEY`. An env-only
  key registers the provider; no config file is required. The key is read from
  the environment and is never written to logs or the model catalog.
- Model catalog: taken from the live `GET /v1/models` listing for the account so
  every registered model carries a non-zero context window and output limit.
  Documented ids include `zai-org/GLM-5.3`, `zai-org/GLM-5.3-Flash`,
  `moonshotai/Kimi-K3`, `moonshotai/Kimi-K3.1-Pro`,
  `deepseek-ai/DeepSeek-V4.1-Flash-1017`,
  `deepseek-ai/DeepSeek-V4-Flash-0731`, `google/gemma-4-31B-it`,
  `nvidia/Gemma-4-31B-IT-NVFP4`, `thinkingmachines/Inkling-2-Mini`, and the
  flex-only `Qwen/Qwen3.6-35B-A3B`. Flex-only models run through Sail's
  background Responses API (`background: true`, `service_tier: "flex"`) with
  polling (`OPENCODE_SAIL_BACKGROUND_TIMEOUT_MS`, default 240000 ms); the other
  Sail models use synchronous Chat Completions.

Select a Sail model by id, for example:

```sh
set -a; . ~/.config/opencode/.env; set +a
opencode-modded-rust auth list          # sail  SAIL_RESEARCH_API_KEY  set
opencode-modded-rust run -m sail/zai-org/GLM-5.3 "Reply with exactly: OK"
```

`Settings > Provider` also lists `sail`; the model id keeps its `owner/name`
form after the provider prefix. Sail is not the product default and does not
change `opencode-go/iceman-contributor-free`.

ScopeMux retrieval QA uses `sail/Qwen/Qwen3.6-35B-A3B`: the QA server helper
pins that model and the `qwen-sail-experiment` profile in
`scripts/scopemux-qa-server.sh` (see `.opencode/skills/scopemux-self-qa/`).
Standards also provides the `ort-sail` launcher alias for the same model.

For a repeatable live check, run the env-gated smoke test. It starts an isolated
server and DB, runs one text turn and one tool-bearing turn on a Sail model,
skips cleanly when the key is absent, and never prints the key:

```sh
set -a; . ~/.config/opencode/.env; set +a
scripts/qa/sail-smoke.sh
```

## OpenAI / Codex authentication

Selecting the `openai` provider and pressing `l` opens an auth-method chooser when the plugin reports more than one method. The Rust product mirrors vanilla OpenCode's OpenAI/Codex auth surface:

- `ChatGPT Pro/Plus (browser)` — PKCE browser login. The TUI shows the authorization URL, the plugin starts a localhost callback server on port `1455`, and the login completes without pasting a code.
- `ChatGPT Pro/Plus (headless)` — OpenAI device authorization. The TUI shows the device URL plus the user code; complete it in the browser and press `Enter` to finish polling.
- `Manually enter API Key` — the existing API key input path. Press `a` as a shortcut.

OAuth methods report `method: "auto"`, so completing them does not require a pasted code. When a saved OAuth credential exists, OpenAI/Codex requests are routed through the plugin custom fetch, which rewrites responses/chat-completions traffic to the Codex backend and injects the ChatGPT access token and account id. This path does not require `OPENAI_API_KEY`.

Intentional deviations from vanilla OpenCode:

- The Rust product keeps its existing internal `/provider/{id}/oauth/authorize` and `/provider/{id}/oauth/callback` routes instead of vanilla's newer `/api/integration/*` endpoints. User-facing behavior and persisted auth semantics are equivalent.
- Refreshed OAuth access tokens are refreshed in the plugin host for the lifetime of the session; the refreshed token is not written back to the stored credential. The stored refresh token remains valid and is used on the next session.

Verify auth state with `GET /auth/openai`: an OAuth login reports `auth_type: "oauth"`, and an API key reports `auth_type: "api"`.

### Canonical OpenAI auth: the stored OAuth credential

The canonical OpenAI auth for the Rust product is the per-machine OAuth
credential written by `openai-login` and inspected with `openai-auth-status`
(`~/Library/Application Support/opencode-ort/auth.json` on macOS,
`~/.local/share/opencode-ort/auth.json` on Linux). This credential is
the single source of truth for ORT's OpenAI calls; `OPENAI_API_KEY` is for other
consumers and is not what drives ORT. Treat in-app API-key entry as a secondary
option. Use `openai-logout` only to deliberately de-authenticate ORT, not to
switch it to an API key.

### Model availability with ChatGPT/Codex OAuth

The OAuth plugin routes requests to the Codex backend
(`https://chatgpt.com/backend-api/codex/responses`) and rewrites **both**
`/responses` and `/chat/completions` to that endpoint, so the provider
intentionally skips the chat-completions fallback while the custom fetch proxy is
active.

Which model ids the backend accepts is **account-specific** and is not derivable
from the name — it is *not* "Codex-family only". The authoritative list is the
account's Codex catalog, `GET https://chatgpt.com/backend-api/codex/models`
(with the OAuth bearer + `chatgpt-account-id` headers), filtered by
`visibility: "list"` and the account's plan — the same catalog the Codex model
picker reads. For one measured account the listed models were `gpt-6.1-sol`,
`gpt-6.1-terra`, `gpt-6-sol`, `gpt-6-luna`, `gpt-6-astra`, `gpt-5.6-luna`; there
were no `codex`-named models, and `gpt-5.3-codex` returned
`model_not_in_accessible_catalog`.

The product does not pre-reject ids by name. A request the account cannot use is
answered by the backend, and the upstream error body is surfaced (for example
`model_not_in_accessible_catalog`) instead of an opaque `status 400`.

## Model catalog freshness

Provider and model listings are backed by the vanilla `models.dev` catalog (`https://models.opencode.ai/api.json`), cached at `dirs::cache_dir()/opencode/models.json`. The cache is not frozen after the first fetch:

- A cache older than `MODELS_DEV_TTL` (5 minutes, matching vanilla's `Duration.minutes(5)`) is refetched on the next CLI or server load without requiring manual file deletion.
- `opencode-modded-rust models --refresh` forces an immediate refetch of the catalog and then rebuilds the provider registry from the refreshed file.
- A running server schedules a catalog refresh every `MODELS_DEV_REFRESH_INTERVAL` (~60 minutes, matching vanilla's `Schedule.spaced("60 minutes")`) and rebuilds its provider registry, so long-running sessions pick up new models without a restart.
- A failed fetch is non-fatal: the product keeps serving the existing cached catalog rather than dropping models.

`scripts/compare-openai-model-parity.sh` seeds a freshly written cache, so the parity check remains deterministic and does not depend on the network at comparison time.

