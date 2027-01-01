---
id: "BUG-148"
title: "Remove the provider fallback chain from ORT: one selected model, hard error"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2027-01-01"
updated: "2027-01-01"
---

# Remove the provider fallback chain from ORT: one selected model, hard error

## Summary

ORT must run the one model the session selected. When that model or its provider
fails (credits, auth/key, rate limit, outage, removed model), the turn fails and
the TUI shows the provider error directly so the owner can fix it. There is no
fallback chain, no silent model switch, and no cost escalation.

## Why this exists (owner directive, 2027-01-01)

The owner reported that an ORT session silently escalated onto
`anthropic/claude-sonnet-4-6` and burned the Anthropic credit balance. The
owner's position: **ORT must not have a provider fallback mechanism at all** —
one model, chosen explicitly, with a direct error.

Provenance correction (the feature was never requested):

- `FEAT-110` (fallback engine, PR #333) and `FEAT-111` (Settings fallback
  hierarchy, PR #336) were created 2026-12-27. The cards were written in the
  same commit as the code (`04fb3de`), and `FEAT-110` claims "the concrete
  hierarchy the owner wants" without any owner request.
- The nearest real owner directive was a *standards* session about the fleet
  default model / `ort-deepseek` alias (`ses_a41612bb`, 2026-12-26), and the
  `iceman` default — model *selection*, not a failover chain.
- No pre-2026-12-27 commit in this repo adds `fallback_models`
  (`git log --all -S fallback_models --before=2026-12-27` is empty), and no
  user-role message in the ORT session store on `matrillobase1` requests a
  fallback chain.
- The authoring session is not present in the ORT session stores on
  `matrillobase1`, `jasper`, `webapps`, `lapis`, `panda-express`, or
  `matrillosub1`. The commits are authored at `-0500` (07:26 UTC 2026-12-27)
  from an Eastern-time host; the only sessions alive on `matrillobase1` at that
  minute are unrelated `watchdog-dev` sessions. **Most likely the session lives
  on `OIZG-REM-034`**, which is out of SSH scope here and was not inspected;
  confirming it there is deferred evidence work, not a blocker for this fix.

The same minute, `~/standards` commit `0ce1de2` armed the chain fleet-wide
(`fallback_models: ["opencode-go/iceman-contributor-free",
"anthropic/claude-sonnet-4-6"]`). It is still live in
`~/.config/opencode/opencode.json` and this repo's `opencode.jsonc`.

Watchdog runners are a separate product surface; this card does not touch them.

## Scope

- Delete `crates/opencode-provider/src/fallback.rs` and its exports
  (`FallbackProvider`, `FallbackCandidate`, `FallbackSwitch`,
  `should_fallback`, `MAX_FALLBACKS`).
- Remove `fallback_models` from `opencode-config` (schema, replace-merge,
  Settings persistence, `save_model_hierarchy`), including validation and
  skip-with-warning behavior.
- Remove `fallback_models` from the loader/settings persistence surface so a
  legacy or fleet config key is ignored rather than resurrecting a chain.
- Remove server wiring in `crates/opencode-server/src/routes.rs`: chain
  construction in `run_prompt_turn`, the `session.fallback` broadcast,
  `last_fallback` session metadata, the model-hierarchy settings endpoints and
  their fallback validation helpers, and the `fallback_models` field on the
  settings/model-status payloads.
- Remove CLI `build_fallback_provider` and the agent
  `with_provider_override` path that exists only to install the chain.
- Remove the TUI surface: `StateChange::FallbackUsed`, the fallback warning
  toast, the Settings > Provider "Fallback Hierarchy" panel, and the mirrored
  `fallback_models` field in `api.rs`.
- Update `docs/opencode-config.md` (drop the fallback hierarchy section, state
  the one-model rule) and re-mark `FEAT-110` / `FEAT-111` (and `FEAT-112`'s
  fallback-exhausted bullet) as superseded.
- Strip the armed chain from this repo's `opencode.jsonc`; the fleet base
  config change is handled in `~/standards` (same window, separate repo commit).

## Required behavior

- A prompt runs exactly one model: the session's selected model. No candidate
  list, no retry on a different model, no `session.fallback` event.
- A provider failure ends the turn with the existing visible error message
  (`Provider error: ...`, `finish_reason=error`) and a terminal run state — never
  a stuck `busy`, never a silent switch.
- `fallback_models` in any config source is ignored (unknown/legacy key), and
  no Settings surface offers or displays a chain.

## Acceptance criteria

- [ ] `fallback.rs` is gone and `cargo check` has no fallback symbols.
- [ ] `fallback_models` is absent from the config schema and from every
      settings/model-status payload.
- [ ] `run_prompt_turn` wraps the provider exactly once; an out-of-credit /
      bad-key / 429 provider produces a visible provider error and a non-busy
      session.
- [ ] A config containing `fallback_models` loads and runs on the selected
      model only (key ignored, no warning spam required).
- [ ] TUI Settings has no fallback slots; no `session.fallback` toast path.
- [ ] `cargo test -p opencode-provider -p opencode-config` plus targeted
      server/TUI tests pass; `cargo fmt --all --check`; targeted clippy.
- [ ] Docs updated; `FEAT-110`/`FEAT-111` marked superseded with a pointer to
      this card and the owner's 2027-01-01 directive.

## Non-goals

- Watchdog-runner model behavior (separate product; owner-requested there).
- Adding retry/backoff within the same provider (existing behavior only).
- Cost-aware routing of any kind.

## Related items

- `FEAT-110`, `FEAT-111`, `FEAT-112`, `H-040` — superseded by this card.
- `FEAT-109` — provider exclusion; keep.
- Owner evidence: session `ses_dba0174623f34024b73c9673d3e3333d` (2027-01-01).

## Merge

- PR #345 merged into `development` as `fb167e1` (all required checks green:
  fmt, check, clippy, test, native).

## Implementation (2027-01-01)

Removed the fallback surface end to end:

- `crates/opencode-provider/src/fallback.rs` deleted; `FallbackProvider`,
  `FallbackCandidate`, `FallbackSwitch`, `should_fallback`, `MAX_FALLBACKS`
  exports removed.
- `opencode-config`: `fallback_models` field + replace-merge removed from
  `schema.rs`; `set_top_level_fallback_models_in_jsonc`, `MAX_FALLBACK_MODELS`,
  `model_hierarchy_write_path(_for)`, and `save_model_hierarchy` removed from
  `loader.rs` (plus their tests). A legacy `fallback_models` key is now just an
  ignored unknown key.
- `opencode-server`: `/config/model-hierarchy` route,
  `validate_and_filter_model_hierarchy`, `SetModelHierarchyRequest`, and
  `set_model_hierarchy` removed; `run_prompt_turn` uses the session provider
  directly; the `session.fallback` broadcast and `last_fallback` session
  metadata are gone; `ProviderSetupInfo` no longer carries
  `fallback_models`/`hierarchy_config_path`.
- `opencode-cli`: `build_fallback_provider` and the single-shot override
  removed; `opencode-agent`: `provider_override` / `with_provider_override`
  removed (including subagent propagation).
- `opencode-tui`: `StateChange::FallbackUsed`, the `session.fallback` parser,
  the fallback toast, the Settings "Fallback Hierarchy" panel, its `f`/`s`/`c`
  keys, `ModelHierarchyResult`, and `set_model_hierarchy` removed.
- Docs: `docs/opencode-config.md` now states the one-model rule and the
  no-fallback decision; `opencode.jsonc` keeps no chain.

## Verification

- `cargo check --workspace --all-targets` clean (only pre-existing warnings in
  `opencode-util/src/filesystem.rs` and a CLI test).
- `cargo test -p opencode-provider -p opencode-config -p opencode-agent
  -p opencode-tui` -> 28/83/6/180/9 pass; `cargo test -p opencode-server
  --lib` -> 121 pass.
- `cargo fmt --all --check` clean; clippy on the six touched crates reports only
  two pre-existing warnings (message_repo `expect`, `filter().next_back()`).
- E2E (freshly built `target/debug/opencode-modded-rust`), `/tmp/bug148` with
  `{"model":"mistral/mistral-5-flash","fallback_models":["opencode-go/hy4-flash"]}`
  and `MISTRAL_API_KEY=invalid-key`:

  ```
  Assistant: Error: Provider error: API error: 401 Unauthorized: {"detail":"Invalid API Key"}
  ```

  The authenticated `opencode-go` fallback was **not** used; the 401 surfaced
  directly.

## Release and fleet deploy (2027-01-01)

- Release PR #346 `development -> main` merged as `175da6e`; `v0.1.36`
  published (Linux + macOS assets, checksums, `.rev`, manifest). The Release
  workflow run ends `failure` because the hosted `macos-15` leg was cancelled,
  but `build (macos-oizg fallback)`, `build (ubuntu-22.04)`, and `publish` all
  succeeded and the release is complete (known `INFRA-018` pattern; the retry
  workflow skips runs that already published).
- Fleet deploy (`standards-deploy-ort-poll`): all active machines verified at
  `175da6e` — jasper, webapps, matrillobase1, matrillosub1, moldavite, dreamxs,
  j8rsxy, panda-express (xp-farmer not in the active set). Report
  `standards-deploy-ort-20270101T153731Z.tsv`.
- Post-deploy QA on the installed stable artifact (`~/.local/share/ort/bin/
  current`, `channel: stable`, `commit: 175da6e`), same invalid-key case:
  `Assistant: Error: Provider error: API error: 401 Unauthorized:
  {"detail":"Invalid API Key"}` — no fallback, error surfaced. `jasper` reports
  the same stable revision.

## Fleet config disarmed (2027-01-01)

- Removed `fallback_models: ["opencode-go/hy4-flash",
  "anthropic/claude-sonnet-4-6"]` from
  `~/standards/opencode/opencode.base.json` and re-rendered this machine
  (`source ~/standards/opencode-config`); `~/.config/opencode/opencode.json` no
  longer contains the key.
- This matters immediately: the fleet still runs `v0.1.35`, which **has** the
  fallback engine, so the standards change is the live mitigation until a build
  containing this fix is released and deployed.
- Open follow-through: the `~/standards` change is not committed/synced yet
  (separate repo, `development` branch, dirty tree), so other machines keep
  their rendered chain until it is committed, pushed, and each host re-renders.
