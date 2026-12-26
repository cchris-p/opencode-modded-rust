---
id: "FEAT-078"
title: "Support OpenCode Go DeepSeek and make it the product default"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "invariants/providers.md"
status: "qa"
created: "2026-11-13"
updated: "2026-12-25"
---

# Support OpenCode Go DeepSeek And Make It The Product Default

## Summary

OpenCode Go (`opencode-go`) was listed from the models.dev catalog but every chat
request failed with `400 MissingSessionID`: OpenCode Go requires a stable
`x-opencode-session` header, and the generic OpenAI-compatible transport never
sent one. A second latent bug made `opencode*` requests hit a random native
endpoint (`/google/v1beta`, `/anthropic/v1`) instead of the provider-level
OpenAI-compatible base URL.

Make OpenCode Go DeepSeek Flash work as a first-class provider, then make it the
product default model.

## Changes

- `opencode-provider::headers`: session-header helper for every `opencode*`
  provider id (`x-opencode-session` + product User-Agent).
- `opencode-provider::openai`: provider-option headers are transport-only
  (never serialized into the JSON body) and are applied on both the legacy
  non-streaming and streaming `/chat/completions` paths.
- `opencode-provider::bootstrap`: preserve the provider-level `api` as
  `baseURL` so `opencode`/`opencode-go` use the gateway's OpenAI-compatible
  endpoint instead of the first model's native endpoint.
- Session request builders attach the header: `SessionPrompt`, `/stream`,
  `LlmProcessor` (compaction), session/message title generation, subtasks, and
  `AgentExecutor` (which now also honors the resolved config model on a bare
  CLI run).
- `DEFAULT_MODEL` is `opencode-go/deepseek-v4.1-flash`; `invariants/providers.md`,
  `AGENTS.md`, `docs/provider-setup.md`, and dependent wiki notes are updated.

## Verification

- `run -m opencode-go/deepseek-v4.1-flash "Reply with exactly: OK"` -> `OK`
  (previously `400 MissingSessionID`).
- Bare `run` in a workspace without `opencode.json{,c}` -> answered with
  `opencode-go/deepseek-v4.1-flash` via the product default.
- `/prompt` on a fresh local server recorded the assistant message as
  `opencode-go/deepseek-v4.1-flash`.
- `cargo test` passes for `opencode-provider` (157), `opencode-session` (185),
  `opencode-config` (66), `opencode-agent` (22), `opencode-server` (77), and the
  CLI default-model test.
- `cargo clippy --all-targets` on touched crates: no errors (pre-existing
  warnings only).

## Merge / Release Status

- Merged into `development` on 2026-11-13 (owner-directed local merge; no PR
  created by the agent). Tip after the release bump: `df7af79`.
- CI on `development` is green (fmt, check, clippy, test, native).
- Workspace version bumped to `0.1.4`; the main checkout built and answered a
  live request on the Go default.
- Released as **`v0.1.4`** (`main` merge `cc9befa`, release PR #194); release
  assets published manually because the hosted macOS job never acquired a
  runner. See `INFRA-011` for the recovery record.
- Fleet deploy: 7/10 active machines verified at `cc9befa` (`webapps`,
  `webappssub1`, `matrillobase1`, `matrillo`, `matrillosub1`, `matrillosub2`,
  `j8rsxy`). `jasper`, `moldavite`, and `xp-farmer` were offline; redeploy them
  when reachable. `webappssub2` is disabled/skipped.
- Awaiting owner post-merge QA on `development` (owner will test later).

## Re-verification 2026-11-19

- `cargo test -p opencode-provider --lib` -> 159 passed (session-header tests
  included).
- Bare `run` in a clean `/tmp/og-smoke` workspace (no `opencode.json{,c}`)
  printed `Model: deepseek-v4.1-flash`, answered `OK`, i.e. resolved the
  `opencode-go/deepseek-v4.1-flash` product default live.
- No provider/config behavior commits landed between the tested binary and
  current `development` HEAD (`c2d0702`); later commits are unrelated
  (FEAT-080 update check, CLI-017 `--version`).
- Still awaiting owner confirmation before moving to `done`.

## Follow-up Regression 2026-12-04 (`BUG-081`)

Owner report: the fleet default `opencode-go/deepseek-v4.1-flash` is still not
selectable, and this machine keeps landing on `deepseek/deepseek-flash`.

- The transport/default work in this card was correct, but `opencode-go` was
  never added to the hand-maintained selectable-provider allowlists
  (`is_v1_catalog_provider`, `V1_PROVIDER_IDS`, `AUTH_ENV_PROVIDERS`,
  `provider_auth_status_from_runtime`, `effective_provider_setup` auth map).
  It was therefore absent from `Settings > Provider`, `GET /provider`,
  `GET /config/providers`, and `auth list`. Same gap `FEAT-067` hit for
  `novita-ai`.
- This workspace additionally pinned `"model": "deepseek/deepseek-flash"` in the
  tracked `opencode.jsonc` and in the machine-local `opencode.json`, so project
  config outranked the product default (see `BUG-010`/`FEAT-015` precedence).
- Fixed and tracked in `BUG-081`; regression test added. This card stays in `qa`
  until `BUG-081`'s live provider-surface verification and this card's owner QA
  both complete.

## Release - 2026-12-04 (opencode-go default shipped in v0.1.7)

- `opencode-go/deepseek-v4.1-flash` is the product default and `opencode-go` is
  selectable in all provider surfaces in `v0.1.7` (PRs #220/#221, release PR
  #223, merge `6dc24cb`), deployed to all active machines.
- Per BUG-081, ORT does not read vanilla
  `~/.local/state/opencode/model.json`; resolution is `OPENCODE_TUI_MODEL` ->
  workspace `opencode.json{,c}` -> product default.

## Recurring default regression - 2026-12-04 (mb1 `.bashrc` override)

The repeated "mb1 still defaults to novita" report was a host-local shell
override, not this feature or config precedence: `~/.bashrc` redefined `ort()`
to run `ort-deepseek-novita` (a launcher profile later removed by standards
`STD-234`) after sourcing `opencode-config`, forcing
`novita-ai/deepseek/deepseek-r1-0528` on every bare `ort`/`opencode`. Removed;
see `BUG-081` "Root cause of the recurring ... on mb1" for evidence and the
backup. On `v0.1.7`, `opencode-go` is present in `/provider`,
`/config/providers`, and `Settings > Provider`.

## Addendum (2026-12-24) - product default moved to Iceman Contributor Free

Owner directive set the fleet default model to `opencode-go/iceman-contributor-free`
(Iceman Contributor Free, zero-cost) in `~/standards/opencode/opencode.base.json`
and in ORT `crates/opencode-config/src/loader.rs` `DEFAULT_MODEL`. All
non-historical references and tests for the default were updated. The parity
test `product_default_model_matches_centralized_base_config` and the CLI test
`ollama_config_model_is_not_a_bare_run_default` pass on `matrillobase1`.
`opencode-go/deepseek-v4.1-flash` remains available as an explicit model; it is
no longer the product default.

## Release and fleet deploy (2026-12-25)

- **v0.1.28** published at commit `0df6db0491cb6a952fe83fea741492ada397735` (release `v0.1.28`).
  Hosted macOS capacity was starved and the OIZG self-hosted runner was offline, so the
  macOS CLI asset was built via manual recovery on a Mac from the release commit with the
  cached pinned native bundle; Linux asset came from CI. All release assets, checksums, and
  `release-manifest.json` verified.
- Fleet deploy `standards-deploy-ort-poll` (mb1): all active registered machines verified at
  `0df6db0`; split machine name `dreamxs` was fixed in mb1 SSH mesh first; `xp-farmer` was
  unreachable and skipped. OIZG (`oizg-rem-034`, unregistered) had v0.1.28 installed manually.
- `opencode-modded-rust config` on deployed machines reports
  `Default model: opencode-go/iceman-contributor-free`; `opencode-modded-rust --version`
  reports 0.1.28.
