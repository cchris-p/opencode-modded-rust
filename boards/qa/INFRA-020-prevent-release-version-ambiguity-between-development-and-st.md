---
id: "INFRA-020"
title: "Prevent release/version ambiguity between development and stable builds"
priority: "P1"
type: "chore"
area: "INFRA"
spec: "docs/release-deployment.md"
status: "qa"
created: "2026-12-29"
updated: "2026-12-29"
---

# Prevent release/version ambiguity between development and stable builds

## Summary

Stable `v0.1.32` was released on 2026-12-27 before FEAT-109 merged to development, yet development still reports `0.1.32` in Cargo.toml and CLI version output. Operators can therefore install `0.1.32` and believe it contains unreleased development fixes. Add unambiguous build provenance, stop development from advertising the released semver, and add release/deploy guardrails so this confusion cannot recur.

## Problem (confirmed 2026-12-28)

- On `lapis`, `disabled_providers` was configured correctly in `~/.config/opencode/opencode.json`, and the installed ORT binary was stable `0.1.32` from `v0.1.32` (commit `f025f029e3513bf6e6a86e6ee2ec2d8f05027d36`).
- FEAT-109 (`disabled_providers` union + fleet global config + exclusion error) merged to `development` in `5a6464b` at 2026-12-27 05:30Z, after release PR #329 merged to `main` at 01:52Z. It is in `development` but not in `main` or `v0.1.32`.
- The latest stable release is still `v0.1.32`; development is 34 commits ahead. This was not a `main`-vs-release drift: the immutable release tag guard already rejects a tag published for a different commit, and fleet deploy pins the manifest revision.
- The ambiguity: `development` Cargo version stays `0.1.32` after the release until the next manual `chore(release): bump version` commit, so post-release development/preview builds also print `opencode-modded-rust 0.1.32`. `--version`, `version`, and `version --json` expose only `CARGO_PKG_VERSION`; no commit SHA or channel. The installed commit is visible only through the `~/.local/share/ort/bin/current` symlink/`.rev` sidecar.

## Root Cause

1. Normal branch cadence: merged development work is unreleased until the next `development -> main` release PR.
2. No distinct identity for post-release development/preview builds: both stable and unreleased builds can report the same semver.
3. Release process relies on a manual pre-release version bump and a late publish guard; there is no early release-readiness check or automatic next-development version bump after publishing.
4. Operator-facing status does not answer "which commit/channel is installed, and is it a release or development build?"; documentation/status language ("merged to development") is easy to read as "installed in 0.1.32".

## Scope

### 1. Unambiguous build provenance in the product
- Embed the build commit SHA and channel (stable release vs preview/development/checkout) at build time without requiring network access at runtime.
- Include provenance in `opencode-modded-rust --version`, `version`, and `version --json` (for example semver plus short commit and channel); keep the output stable and testable, and make deterministic builds fall back to an explicit unknown value rather than lying.
- Preserve existing semver output compatibility where scripts expect it, or add fields in a backward-compatible way.

### 2. Eliminate semver overlap after a release
- Adopt and automate a post-release development version policy: after a `v<version>` release publishes, advance `development` to the next patch version or next pre-release marker (for example bump-after-release) so development/preview builds never advertise the already-released semver.
- Keep the `v<version>` tag immutable and the release PR `development -> main` flow intact. Update the release runbook and main-protection checklist to match the chosen policy.

### 3. Early release-readiness gate
- Add a pre-merge release check/script for release PRs that fails when: the version is not bumped past the latest release, `v<version>` already exists for another commit, or the release checklist/range summary is incomplete. Run it before `main` merge rather than only in the late publish job.
- Make the production-deploy flow call this preflight and surface the included PR/board range + version identity.

### 4. Operator visibility for installed builds / deploys
- Provide an operator-facing check (extend `ort-install`/`ort-verify` or add a status/doctor surface) that reports installed revision, channel, reported version, and the latest stable tag/revision, and clearly flags development/checkout builds vs installed release artifacts.
- Keep deploy verification pinned to the release manifest commit and preserve `--rev` rollback behavior.

### 5. Documentation and language
- Update `docs/release-deployment.md` and `invariants/release-deployment.md` to state explicitly: merged to `development` is not released or deployed; only a `main` release + fleet deploy ships it. Document how to check whether a commit is in an installed release.

## Recommended Design Notes

- Provenance example: `opencode-modded-rust 0.1.32 (f025f02)` for stable; `opencode-modded-rust 0.1.33-dev (2b54bd0)` or equivalent pre-release version for development. JSON includes `{version, commit, channel}`.
- Prefer bump-after-release so the next development version is already set and the release PR only advances the version/tag; keep the existing tag-immutability failure as defense in depth.
- Provide a single command operators can paste into a support report (version, commit, channel, install path, stable release tag/commit).

## Acceptance Criteria

- [ ] Stable and development/preview builds are distinguishable via `--version`/`version` output and `version --json` (at least version + commit + channel).
- [ ] After a `main` release, development no longer reports the released semver; policy is automated and documented.
- [ ] Release preflight fails before merge when version/tag/provenance is invalid, and the production-deploy flow uses it.
- [ ] Operators can confirm an installed binary's commit, channel, and whether it includes a named merge without manually resolving symlinks.
- [ ] Docs/invariants clearly separate development merge, release, and fleet deployment, and include the verification commands.
- [ ] Tests cover build provenance, post-release version policy, preflight rejection, and backward-compatible version output.

## Verification

- Build a local/development binary past a tagged release and confirm its reported identity differs from the release artifact identity.
- Run the release preflight against a correctly bumped release PR and a deliberately stale/unbumped one; confirm pass/fail behavior.
- On a deployed machine (for example `lapis`), confirm the status command reports exact installed commit/channel and latest stable release.
- Run relevant CLI/install/verify tests and a dry-run release/deploy verification.

## Non-Goals

- Auto-deploying preview/development builds to the fleet.
- Encoding a feature checklist in the version string.
- Changing the immutable release, owner-gate, or fleet deploy invariants.
- Re-releasing `v0.1.32` or rewriting existing tags.

## Related Items

- `FEAT-109` - provider exclusion (incident; not in `v0.1.32`)
- `H-040` - FEAT-111/112/104 (merged to development after `v0.1.32`)
- `INFRA-011`, `INFRA-012`, `INFRA-013`, `INFRA-014`, `INFRA-016` - release/deploy automation
- `CLI-017` - `--version` surface (version provenance follow-up noted there)
- `boards/qa/add-version-flag-to-ort-and-omr.md`

## Dev Notes (2026-12-29)

- Implemented on `feat/INFRA-020-release-provenance`, merged to `development` in PR #337 (merge `6b79833`, commit `49267bd`).
- Build provenance: `crates/opencode-cli/build.rs` embeds `ORT_BUILD_COMMIT` / `ORT_BUILD_COMMIT_SHORT` / `ORT_BUILD_CHANNEL` (env override, else git). `--version` and `version` print `semver (short-commit, channel)`; `version --json` exposes version/commit/channel/executable/install info; `version --check` additionally resolves the latest published release tag/revision via `opencode_util::update::latest_release` (blocking call runs under `spawn_blocking`).
- Release/preview CI inject `ORT_BUILD_CHANNEL=stable` / `preview` and `ORT_BUILD_COMMIT=$GITHUB_SHA`; release and native-artifacts smoke tests assert the built binary's provenance.
- Post-release development version: `scripts/release_tools.py bump-dev --after-release <version>` advances `[workspace.package]` + workspace `Cargo.lock` entries to the next patch; `release.yml` adds `advance_development` after successful `publish` (idempotent when development is already ahead, fetch/reset retry on push race).
- Release preflight: `scripts/release_tools.py preflight --base-ref origin/main --pr-body-file ...` rejects version not ahead of latest reachable `v*` release, existing target `v<version>` tag, empty range, or PR body missing `## Summary` / `## Verification` / `## Risks`. Wired as `release-preflight` on `main`-targeting PRs in `main-gate.yml`; `docs/main-ruleset.json` updated to require the context (apply after the workflow is on `main`).
- Tests: `scripts/tests/test_release_tools.py` (6 pass, run in CI `test` job), `opencode-cli` provenance tests (3 new; full 64 pass), local binary smoke proved checkout provenance and latest-release check.
- Docs/invariants updated: `docs/release-deployment.md`, `docs/main-protection.md`, `invariants/release-deployment.md` (development merge != release != deploy; bump-after-release; preflight; version commands).
- Full PR CI passed (`fmt`, `check`, `clippy`, `test`, `native (ubuntu-22.04)`); advisory macOS preview build failed for known hosted-runner capacity, unrelated.
- Ready for QA on merged `development`.

## Follow-up Release Validation (2026-12-29)

- Follow-up fix PR #339 (`9b250fd`) moved the post-release development bump into the `publish` job because the separate `advance_development` job was skipped on the v0.1.33 run even though `publish` succeeded. Development was manually advanced `0.1.33 -> 0.1.34` (`f33c160`) after the release; future releases use the fixed workflow.
- v0.1.33 released via PR #338 (merge `1991689`); Release workflow published immutable `v0.1.33` with Linux/macOS CLI + native assets, checksums, `.rev` sidecars, and `release-manifest.json`.
- Fleet deploy: `standards-deploy-ort-poll` installed `1991689` across all active machines; state is `v0.1.33 1991689937d26cce69e21e85d2a23e5722d2812d` with all machines verified.
- lapis verification: `opencode-modded-rust version` -> `opencode-modded-rust 0.1.33 (1991689, stable)`; `version --json` shows channel stable, commit/rev `1991689...`, artifact installed, requested channel stable; `version --check` reports latest stable `v0.1.33 (1991689...)`; `models deepseek` emits no models (FEAT-109 exclusion working).
- Applied the updated `main` ruleset (`26794977`) from `docs/main-ruleset.json`; `release-preflight` is now a required check alongside the existing checks.
