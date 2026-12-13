---
id: "BUG-104"
title: "OpenAI model catalog is inaccurate: Codex models missing, API list drifts, and deprecated models are hidden"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "done"
created: "2026-12-12"
updated: "2026-12-12"
---

# OpenAI model catalog is inaccurate across auth modes

## Intake

- Source: owner report (2026-12-12) while using `openai` through the ChatGPT/Codex
  OAuth credential.
- Severity: P1 - under OAuth the picker offers no model that the backend will
  accept, so the provider is unusable; the API-key model list is also not
  verified against what OpenAI actually serves.
- Product: `opencode-modded-rust` (provider catalog / model listing).
- Related: `BUG-100` (deferred picker work), `START-029` (Codex 5.5 setup),
  `START-031` (models.dev auto-refresh), `FEAT-013` (capability/deprecated
  surfacing).

## Symptom

- With the ChatGPT/Codex OAuth credential stored, the OpenAI picker lists dozens
  of models (`gpt-5.6`, `gpt-5.5`, ...) but **no Codex model**. Selecting any of
  them trips `codex_oauth_model_gate` and returns:
  `openai/gpt-5.6 is not available with the stored ChatGPT/Codex OAuth
  credential. The Codex backend serves Codex-family models (for example
  gpt-5.3-codex)...`
- So the gate tells the user to pick `gpt-5.3-codex`, but the picker has no
  `gpt-5.3-codex` to pick. Dead end: no OAuth model can be selected that passes
  the gate.
- Conversely the API-key list is whatever `models.dev` happens to contain (76
  models after `--refresh`), not a verified set of models the account actually
  serves, and retired models may linger.

## Evidence

- `opencode-modded-rust models openai --refresh` -> "Model catalog refreshed from
  models.dev", 76 models, `grep -i codex` = none. The live OpenAI catalog has
  zero Codex models.
- The built-in OpenAI provider **does** hardcode Codex models:
  `crates/opencode-provider/src/bootstrap.rs:517` (`gpt-5.3-codex`) and `:532`
  (`gpt-5.3-codex-spark`), and tests assert they exist
  (`bootstrap.rs:3865`, `:4034`). They are simply not present in the runtime
  list, so the models.dev-derived catalog is overriding/dropping the
  authoritative Codex entries at bootstrap.
- The gate only allows Codex ids:
  `crates/opencode-provider/src/openai.rs:1167` (`is_codex_served_model` ->
  id contains "codex") and `:1171` (`codex_oauth_model_gate`).
- Deprecated models are currently **silently removed** at bootstrap
  (`bootstrap.rs:2343-2344`). Per this card that is wrong: deprecated/unsupported
  models must be listed but marked, for both Codex and API modes (`FEAT-013`).

## Root cause

The OpenAI catalog is populated from `models.dev`, which does not carry the
Codex-family ids the OAuth/Codex backend serves, and that catalog replaces the
hardcoded Codex entries. There is no per-auth-mode model list: the same
(models.dev) list is shown regardless of whether the active auth is OpenAI API
key or ChatGPT/Codex OAuth, and it is not validated against what each backend
actually serves. Separately, deprecated models are dropped rather than surfaced,
so the list is both missing supported Codex ids and hiding retired ones.

## Required outcome (accurate list per auth mode)

Accurate means **complete and correctly labeled**, not pruned: every model that
exists for a mode is listed, and models that are no longer supported are still
shown but marked deprecated (never silently dropped).

1. **OAuth / Codex backend**: list the Codex-family models the backend serves -
   at minimum `gpt-5.3-codex` (and `gpt-5.3-codex-spark` if served) - and surface
   any deprecated/retired Codex ids too (marked), instead of the current empty
   Codex section. Must survive the models.dev merge.
2. **API-key auth**: list OpenAI's currently supported API models **and** any
   deprecated/unsupported ids for that mode, clearly marked deprecated - not a
   silently pruned or stale list. Reconcile against `GET /v1/models` plus a
   deprecated list.
3. **Merge, don't replace**: authoritative Codex (and deprecated) entries must
   survive catalog merges instead of being overwritten/dropped by models.dev.
4. **Picker reflects auth mode (preferred)**: the selectable list should only
   offer models that will actually be accepted for the active auth, while still
   surfacing deprecated ones (disabled/warned). The gate and picker must never
   disagree.

## Fix direction

- Merge the hardcoded Codex models into the models.dev OpenAI catalog instead of
  letting models.dev replace them; build a per-auth-mode list that unions the
  Codex set (OAuth) / API set (key).
- Stop silently removing deprecated models: keep them in the list but mark them
  deprecated/unsupported (and disabled in the picker), for both Codex and API.
- Add a catalog accuracy test: under a simulated OAuth proxy `models openai`
  contains `gpt-5.3-codex`; deprecated ids still appear (marked); under API-key
  auth the list matches supported+deprecated with correct labels.
- If picker-by-auth is implemented, filter/annotate on auth mode rather than
  relying on the request-time gate as the only backstop.

## Verification

- `opencode-modded-rust models openai --refresh` with an OAuth credential lists
  `gpt-5.3-codex` and any deprecated Codex ids (marked); non-Codex models are
  clearly marked API-only rather than selectable dead ends.
- `opencode-modded-rust models openai` with API-key auth matches the supported
  set, with deprecated/unsupported ids still listed and marked.
- New catalog test(s) pass in `cargo test -p opencode-provider --lib`.

## Not in scope

- Making `gpt-5.6`/`gpt-5.6-luna` work over Codex OAuth (they are API-key models).
- Re-enabling the chat-completions fallback under the OAuth proxy.
- API-key routing when both OAuth and a key are present (separate design).


## Dev Notes / Completion

- Fix landed directly on `development` in `33725e7` (2026-12-12).
- `bootstrap.rs`: new `ensure_openai_codex_models()` merges the bundled Codex
  models (`gpt-5.3-codex`, `gpt-5.3-codex-spark`) into the models.dev-derived
  OpenAI catalog; called from every `load_models_dev_cache()` path and from
  `ModelsRegistry::get_with_customization()`. The models.dev catalog no longer
  drops the Codex entries.
- Deprecated surfacing: `openai` deprecated/unsupported models are now retained
  (marked via `status`) instead of removed, in both the bootstrap `init` filter
  and `filter_models_by_status()`; other providers still drop deprecated models.
- Tests: updated the openai parity test to include the deprecated `gpt-4-turbo`;
  added `ensure_openai_codex_models_merges_codex_into_models_dev_catalog`.
- Verification: `cargo test -p opencode-provider --lib` -> **169 passed, 0
  failed**.

## QA (pending)

- Needs a built binary (release/preview) to confirm at runtime:
  - `opencode models openai` lists `gpt-5.3-codex` (and `-spark`) even with a
    models.dev cache present;
  - `openai` deprecated models still appear (marked);
  - selecting `gpt-5.3-codex` under the ChatGPT/Codex OAuth credential reaches
    the backend (with the body now visible on failure).
- Note: `cargo build -p opencode-cli` on `matrillobase1` is currently blocked by
  missing `third_party/scopemux-core` in that checkout (vendoring prerequisite,
  not a code issue); the provider lib and its tests compiled and passed.
- `gpt-5.6`/`gpt-5.6-luna` remain API-key-only; this fix does not make them
  work over Codex OAuth.


## Deployment / runtime evidence (2026-12-13)

- Released `v0.1.17` (main `ba885b1`); `release.yml` built all legs and published.
- lapis installed stable `0.1.17` (`bin/current -> ba885b1`). `opencode models openai`
  now lists `gpt-5.3-codex`, `gpt-5.3-codex-spark`, `gpt-5.3-codex-fast` (previously
  none) with the models.dev cache present.
- Fleet stable auto-updates to `v0.1.17` on next `ort` launch / `standards-sync`.
- Remaining human QA: select `gpt-5.3-codex` under the ChatGPT/Codex OAuth
  credential and confirm it reaches the backend (and that non-Codex ids still
  fail fast with the actionable message).


## Correction (2026-12-13) — authoritative source is the account catalog

The 0.1.17 approach (hardcoded `gpt-5.3-codex` + "id must contain `codex`" gate)
was wrong. Authoritative source is the account's Codex catalog, what the Codex
picker itself reads:

`GET https://chatgpt.com/backend-api/codex/models?client_version=<ver>` with the
OAuth bearer + `chatgpt-account-id` + `originator: codex_cli_rs`; offer
`visibility: "list"` entries available in the account's plan.

Measured for this account (`client_version=0.159.2`, 2026-12-13):
- Accessible (`visibility=list`): `gpt-6.1-sol`, `gpt-6.1-terra`, `gpt-6-sol`,
  `gpt-6-luna`, `gpt-6-astra`, `gpt-5.6-luna`.
- Hidden (not offered): `gpt-5.6-sol`, `gpt-5.6-terra`, `gpt-reserve`,
  `codex-auto-review`.
- `gpt-5.3-codex` is NOT served (`model_not_in_accessible_catalog`); there are no
  `codex`-named models in this account's catalog.

Fix shipped in `v0.1.18` (`6bf91ad`):
- Removed `is_codex_served_model` / `codex_oauth_model_gate` (they rejected every
  real account model) and the incorrect `gpt-5.3-codex` catalog injection.
- Kept upstream-body surfacing (`de7f0e3`) and deprecated-model surfacing.
- lapis on `0.1.18`: gate string absent; the six accessible models are listed.

Remaining follow-up (hardening): drive the OpenAI picker from
`/backend-api/codex/models` so it shows exactly the account's accessible set
(the static list currently also shows non-accessible variants that 400).


## Store=false fix + end-to-end verification (2026-12-13)

- Next error surfaced: `{"detail":"Store must be set to false"}` — the Responses
  body defaulted `store` to `true`. Fixed in `a29b79b` / `v0.1.19`: force
  `store: false` in the Responses body when the Codex custom-fetch proxy is
  active (`crates/opencode-provider/src/responses.rs`), with regression test
  `codex_proxy_forces_store_false`.
- End-to-end verified on lapis with the stored OAuth credential:
  `opencode-modded-rust run --model openai/gpt-5.6-luna "Reply ... PONG"`
  -> `Assistant: PONG`, exit 0. The stored key works and `gpt-5.6-luna` is
  accessible.
- Follow-up (separate): drive the OpenAI picker from
  `/backend-api/codex/models` so only the account's accessible set is offered
  (the static catalog currently also shows non-accessible variants that 400).
