---
id: "H-024"
title: "BUG-085 settings back-navigation: merge, QA, and release - Handoff"
status: "complete"
created: "2026-12-04"
updated: "2026-12-06"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["BUG-085"]
---

# BUG-085 Settings Back-Navigation - Handoff

## Objective

Land the already-implemented `BUG-085` router fix (leaving
`Settings > Provider` must return to the previous session, not a blank Home) into
`development`, verify it, and drive it to the fleet through the normal release
gate.

The fix is written, tested, pushed, and open as PR #224. The remaining work is
**merge + QA + release/deploy**, not new implementation.

## Scope

**In scope**

- `BUG-085` / PR #224: merge into `development`, verify, release-gate, QA,
  closeout.

**Out of scope (already merged/released or host-only - do not redo)**

- `opencode-go` provider surfaces (`BUG-081`, `FEAT-078`): the allowlist fix is
  merged and shipped in `v0.1.7` (PRs #220/#223, merge `6dc24cb`). Live
  `GET /provider` and `GET /config/providers` include `opencode-go`; `Settings >
  Provider` renders it from `V1_PROVIDER_IDS`. Only re-verify on the new release.
- Recurring "novita is the default" on `matrillobase1`: this was **not** a
  product/config bug. mb1's `~/.bashrc` redefined `ort()` to
  `ort-deepseek-novita` after sourcing `opencode-config`, forcing
  `novita-ai/deepseek/deepseek-r1-0528`. The override was removed on 2026-12-04
  (backup `~/.bashrc.bak-20261204-234740`); a fresh login shell now defines
  `ort () { omr "$@"; }`. No repo change. If it recurs, check for a
  re-introduced shell override **first** (see `BUG-081` root-cause section).

## Current state (2026-12-04)

- Branch: `fix/BUG-085-settings-back-to-session` (commit `54d631a`, pushed).
- PR: https://github.com/cchris-p/opencode-modded-rust/pull/224, base
  `development`, state `OPEN`, `mergeable: MERGEABLE`.
- CI: `fmt`, `check`, `clippy`, `test` pass; `native (ubuntu-22.04)` was still
  pending at handoff time.
- `origin/development` HEAD: `a383481` (board commit) and does **not** contain
  the router fix.
- Card: `boards/qa/BUG-085-settings-back-returns-to-blank-home-not-previous-session.md`
  (`status: qa`).
- Installed artifact on mb1: `v0.1.7` (`6dc24cb`) - still the buggy router until
  a release ships the fix.

## What the fix does

`crates/opencode-tui/src/router.rs`:

- `navigate` stores visited routes with the current route on top.
- `go_back` pops the current route and restores the actual previous screen
  (`Session -> Settings -> Esc` now yields `Session`).
- `Default` delegates to `new()`.
- Five router unit tests cover Settings->session, Settings-on-Home, full-stack
  walk, no-op navigation, and `Default`.

The draw loop already recreates the session view via `ensure_session_view` when
the route is `Session`, so returning to the session renders its
context-backed messages.

## Order of work

1. **Wait for CI green.** `gh pr checks 224` - `native` must pass.
2. **Merge PR #224 into `development`.** This handoff's completion step
   authorizes the `development` merge. Use the repo's normal merge (merge
   commit), never merge into `main`.
3. **Clean up.** Delete the merged branch locally and remotely.
4. **Update `BUG-085`.** Record the merge commit, keep the card in `qa`, note
   that the fix is in `development` but not yet in the installed artifact.
5. **Self-QA on the merged code** (agent-driven):
   - Build the checkout and run it (do not rely on the v0.1.7 artifact):
     `OPENCODE_RUST_USE_CHECKOUT=1 ort-build` then launch from a session.
   - Repro: open a session with messages -> `Settings > Provider` -> `Esc`.
   - Expected: returns to that session with its messages, not `# New session`.
   - Also check `Esc` from Settings opened on `Home` returns to `Home`.
6. **Release gate (human).** `development -> main` is a production release and
   requires the owner's **explicit** confirmation for that specific release. Ask
   the owner. If approved, use the normal release path
   (`production-deploy` / `merge-dev-to-main`), which produces the immutable
   `v<version>` release; the fleet deploy then runs via
   `standards-deploy-ort-poll`.
7. **Post-release verification.** Confirm the new version is installed
   (`opencode-modded-rust --version`), then re-run the QA repro on the installed
   artifact and record it on `BUG-085`.
8. **Close out.** Move `BUG-085` to `done` only after recorded QA on the
   released artifact (or explicit owner direction). Archive this handoff once
   the release is verified.

## Verification commands

```sh
gh pr checks 224
git fetch origin development
git log --oneline origin/development -3
git show origin/development:crates/opencode-tui/src/router.rs | grep -n "history.push(route)"
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib router
cargo fmt --all -- --check
```

Expected: `native` green; development contains `history.push(route)`; 5 router
tests pass; fmt clean.

## Gates / do not

- Do not merge while `native` is red or pending.
- Do not merge into `main` without explicit owner confirmation for that release.
- Do not mark `BUG-085` `done` without QA evidence on the released artifact.
- Do not re-open `BUG-081`/`FEAT-078` for the provider menu or the novita
  default; both are resolved (see Scope).

## Next Agent Instructions (paste this)

> Work in `/home/matrillo/apps/opencode-modded-rust` on `development`.
> Read `handoffs/H-024-BUG-085-settings-back-navigation-handoff.md` and
> `boards/qa/BUG-085-settings-back-returns-to-blank-home-not-previous-session.md`.
>
> The fix is already implemented and pushed as PR #224
> (`fix/BUG-085-settings-back-to-session`, commit `54d631a`). Do not re-implement
> it. Merge PR #224 into `development` once `native` CI is green, delete the
> merged branch, then self-QA the merged code with
> `OPENCODE_RUST_USE_CHECKOUT=1 ort-build`: open a session -> `Settings >
> Provider` -> `Esc` must return to that session, not a blank `# New session`.
> Record the merge commit and QA result on `BUG-085` and keep it in `qa`.
>
> Then stop at the release gate: `development -> main` is a production release
> and needs the owner's explicit confirmation for that release. Ask the owner.
> If approved, run the normal release + fleet deploy and re-verify on the
> installed artifact, then move `BUG-085` to `done`. Never merge to `main`
> without that explicit confirmation.
>
> Out of scope: `opencode-go` provider surfaces and the mb1 novita default are
> already resolved (merged/released or host `.bashrc` fix). Do not redo them.
> Full details are in the handoff.

## Completion

- [x] PR #224 merged into `development` (CI green: fmt, check, clippy, test, native).
- [x] Merged branch deleted (local + remote).
- [x] `BUG-085` updated with merge commit.
- [x] Self-QA the merged code and record it (added `ort-qa.sh tui-settings-back`;
  `all` green on the merged build).
- [ ] Owner approves the `development -> main` release (currently on hold).
- [ ] (If released) fleet on the new version and QA re-verified.
- [ ] `BUG-085` in `done` with released-artifact QA; this handoff archived.

## Completed with

- 2026-12-05: PR #224 merged into `development` as `81383e8`; all required checks
  green. `fix/BUG-085-settings-back-to-session` deleted locally and remotely.
  `origin/development` fast-forwarded to `81383e8` and contains the router fix.
- 2026-12-05: Self-QA passed on the merged build. Added
  `scripts/qa/ort-qa-tui-settings-back.sh` (registered in `ort-qa.sh` and
  `docs/qa-self-qa.md`); it drives the real TUI `/provider` -> `Esc` and asserts
  the session transcript returns. `scripts/qa/ort-qa.sh all` -> ALL CHECKS
  PASSED. No deploy performed (owner hold). `BUG-085` remains in `qa` pending a
  `development -> main` release; the handoff is **partial**, not archive-ready.
- 2026-12-06: **Release gate satisfied.** v0.1.9 shipped (release PR #231, merge
  `aa30164`) and was fleet-deployed; `BUG-085`'s fix (`81383e8`) is in the
  installed artifact (mb1 runs `0.1.9`). Ran the settings-back harness against
  the released artifact (`QA_BIN=~/.local/share/ort/bin/current/opencode-modded-rust
  scripts/qa/ort-qa-tui-settings-back.sh`) -> **PASSED**. `BUG-085` moved to
  `done` (disposition Fixed). Handoff **complete**; archived.
