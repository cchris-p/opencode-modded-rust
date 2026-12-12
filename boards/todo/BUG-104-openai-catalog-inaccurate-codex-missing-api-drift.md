---
id: "BUG-104"
title: "OpenAI model catalog is inaccurate: Codex models are missing from the OAuth list and the API list drifts from what is actually supported"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/providers.md"
status: "todo"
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
- Deprecated models are already removed at bootstrap
  (`bootstrap.rs:2343-2344`), so the mechanism to drop retired models exists; it
  is just not applied as a per-auth-mode accuracy rule.

## Root cause

The OpenAI catalog is populated from `models.dev`, which does not carry the
Codex-family ids the OAuth/Codex backend serves, and that catalog replaces the
hardcoded Codex entries. There is no per-auth-mode model list: the same (models.dev)
list is shown regardless of whether the active auth is OpenAI API key or
ChatGPT/Codex OAuth, and it is not validated against what each backend actually
serves.

## Required outcome (accurate list per auth mode)

1. **OAuth / Codex backend**: the catalog must include exactly the Codex-family
   models the backend serves - at minimum `gpt-5.3-codex` (and
   `gpt-5.3-codex-spark` if served), plus any other genuinely Codex-served id -
   and must not be dropped by the models.dev merge.
2. **API-key auth**: the catalog must reflect OpenAI's currently supported API
   model set (reconcile against `GET /v1/models` or an authoritative source),
   dropping retired/unsupported ids rather than showing a stale models.dev list.
3. **Merge, don't replace**: authoritative Codex entries must survive catalog
   merges instead of being overwritten by models.dev.
4. **Picker reflects auth mode (preferred)**: the selectable list should only
   show models that will actually be accepted for the active auth, so the gate
   and the picker can never disagree (the current dead end).

## Fix direction

- Merge the hardcoded Codex models into the models.dev OpenAI catalog instead of
  letting models.dev replace them; or add a per-auth-mode allowlist that unions
  the Codex set (OAuth) / API set (key).
- Add a catalog accuracy test: under a simulated OAuth proxy, `models openai`
  contains `gpt-5.3-codex`; under API-key auth it contains the current API set and
  excludes known-retired ids.
- If picker-by-auth is implemented, filter the list on auth mode rather than
  relying on the request-time gate as the only backstop.

## Verification

- `opencode-modded-rust models openai --refresh` with an OAuth credential present
  lists `gpt-5.3-codex` (and no unusable non-Codex-only dead ends, or clearly
  marks them API-only).
- `opencode-modded-rust models openai` with API-key auth matches the supported API
  set (no retired ids).
- New catalog test(s) pass in `cargo test -p opencode-provider --lib`.

## Not in scope

- Making `gpt-5.6`/`gpt-5.6-luna` work over Codex OAuth (they are API-key models).
- Re-enabling the chat-completions fallback under the OAuth proxy.
- API-key routing when both OAuth and a key are present (separate design).
