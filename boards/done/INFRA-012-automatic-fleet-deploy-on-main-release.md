---
id: "INFRA-012"
title: "Automatically deploy every main release to all registered machines"
priority: "P1"
type: "feature"
area: "INFRA"
spec: "invariants/release-deployment.md"
status: "done"
created: "2026-11-05"
updated: "2026-12-15"
---

# Automatically Deploy Every Main Release To All Registered Machines

## Summary

Make fleet deployment part of release completion, not a manual follow-up. Every successful
`main` release is automatically installed on **all active registered machines**, and the
release is not considered complete until every machine reports the new revision and passes
verification.

Interpretation locked with the owner: only `main` releases deploy. `development`/preview
builds refresh the preview channel but never auto-deploy to the fleet.

## Current State

- `standards/standards-machines` is the inventory; lifecycle state (`active`, `pending`,
  `disabled`, `retired`) is read from OpenBao with `standards/standards-machine-status`.
- `standards/utilities/ort-install` installs a pinned release revision into
  `~/.local/share/ort/bin/<rev>/` and maintains `current`.
- `standards/opencode-config` auto-installs/auto-updates `ort` at launch, currently against
  the rolling `native-artifacts` tag.
- There is no programmatic fan-out that installs a specific release on every machine and
  verifies it.
- Deployment requires the registered-machine SSH/OpenBao access model; there is no
  GitHub-hosted path to the mesh today.

## Scope

- Choose the deploy control plane and record the decision:
  - recommended: a self-hosted GitHub Actions runner or a release-triggered systemd job on a
    designated control host (`matrillobase1`) that already has the SSH mesh and OpenBao
    access; or
  - a `standards` deploy driver invoked by the release workflow over SSH.
  - Do not expose mesh keys or OpenBao tokens to GitHub-hosted runners.
- Add a deploy driver (likely `~/standards/utilities/standards-deploy-ort` or a
  `scripts/` script in this repo) that:
  - reads the release manifest from `INFRA-011`;
  - enumerates `standards-machines`, filters by `standards-machine-status` (`active` only;
    report and skip `pending`/`disabled`/`retired` explicitly);
  - deploys a canary machine first, verifies it, then fans out to the rest;
  - installs the pinned revision (`ort-install --rev <sha>` or a stable-channel equivalent);
  - runs the `INFRA-014` verification on each machine;
  - records a per-machine report (name, previous rev, new rev, status, duration, error);
  - fails the release/deploy if **any** active machine fails; retries transient SSH/network
    failures once;
  - serializes deploys and refuses overlapping releases;
  - supports an explicit rollback to the previous revision.
- Trigger the deploy automatically after the stable release is published. Do not require a
  human to run it. A human may still pause a rollout through an explicit release gate.
- Never deploy development/preview builds. A `native-artifacts` preview refresh must not
  invoke the fleet deploy.
- Update `standards` docs/AGENTS and this repo's invariant/runbook with the operating model.

## Acceptance Criteria

- A successful `main` release automatically installs that release on every active
  registered machine.
- No active machine is skipped silently; skipped inactive machines are listed with reasons.
- Any machine failure fails the deploy job and the release is marked not fully deployed.
- A canary machine is verified before the fan-out.
- Overlapping releases cannot run concurrently.
- Development/preview builds never trigger fleet deployment.
- A rollback restores the previous revision on every affected machine.
- The deploy report is retained as a build artifact and summarized on the release.

## Verification

- In a controlled test, publish a throwaway release and confirm the deploy driver installs
  it on the canary and then the fleet (or a scoped subset via an explicit dry-run mode).
- Break one machine's access and confirm the deploy fails, reports that machine, and does
  not report success.
- Confirm a development build does not trigger the deploy.
- Confirm `ort-doctor` on a sample machine shows the expected release revision.

## Human/Admin Gate

The control-host runner, SSH mesh credentials, and OpenBao access are security-sensitive.
Record the control host, credential path, and least-privilege scope before enabling
automatic deployment. If the release workflow cannot reach the mesh, stop at the decision
step rather than weakening key handling.

## Non-Goals

- Client auto-update policy (`INFRA-013`).
- Post-deploy checks themselves (`INFRA-014`).
- Deploying to unregistered/supplementary hosts or NAS appliances.
- Cross-machine map data sharing.

## Related Items

- `INFRA-007` published CLI and `ort-install`.
- `INFRA-011` release manifest.
- `INFRA-013` stable channel.
- `INFRA-014` verification and rollback.
- `INFRA-015` invariant and runbook.
- `H-021` production/fleet deployment handoff (manual interim procedure for the next agent).

## Implementation (2026-11-08)

Implemented the deploy driver in `~/standards` (commit `d34ed93` on `development`):

- `utilities/standards-deploy-ort --rev <sha>`: reads `standards-machines`, filters with
  `standards-machine-status` (active only), reports inactive machines with their state,
  deploys a canary first, verifies it, then fans out serially. Any failure rolls back that
  machine to its previous revision and fails the deploy. Uses `flock` to refuse overlapping
  deploys. Supports `--dry-run` and `--no-rollback`; writes a TSV report.
- Control plane: run on `matrillobase1` (SSH mesh + OpenBao). GitHub-hosted runners never
  receive fleet credentials, so the release→deploy trigger must be a release-triggered job on
  that host (systemd timer/unit or a self-hosted runner), not the hosted release workflow.
- Dry-run validated against the fleet: all active machines enumerated; `webappssub2`
  reported `disabled`; previous revisions captured.

Remaining: the release-triggered control-plane hook (systemd unit on `matrillobase1`), and
the first real deploy of `v0.1.0` with per-machine verification.

## First Deployment: v0.1.0 (2026-11-08)

Ran `standards-deploy-ort --rev eeb608f...` on `matrillobase1` (commit of `v0.1.0`).
Report: `~/.local/share/ort/deploy-reports/standards-deploy-ort-20261108T121056Z.tsv`.

Verified at `eeb608f` (`version 0.1.0`, queries `73aa2ff86776cc85`):

- canary `jasper`, then `webapps`, `webappssub1`, `matrillobase1`, `matrillo`,
  `matrillosub1`, `matrillosub2`, `j8rsxy` (macOS arm64).
- `webappssub2` is `disabled` and was reported/skipped.
- `moldavite` (offline ~18 days) and `xp-farmer` (offline ~1h) failed to accept the deploy
  tools (Tailscale offline). The deploy is therefore **not fully complete** per the
  invariant; these need to come online (or be marked `pending`/`disabled`) and be re-verified.

Remaining: resolve the two offline active machines; wire the release-triggered control-plane
job on `matrillobase1`; the macOS release asset still needs a working runner or the manual
`j8rsxy` build path.

## Deployment: v0.1.3 (2026-11-12)

- Ran `standards-deploy-ort --rev e2334a35e2262a48ac1050b623ce7ba759dd59d7 --tag v0.1.3` on
  `matrillobase1`. Report archived under `~/.local/share/ort/deploy-reports/`.
- Verified at `e2334a3` (8/10 active): `jasper` (canary), `webapps`, `webappssub1`,
  `matrillobase1`, `matrillo`, `matrillosub1`, `matrillosub2`, `j8rsxy` (macOS arm64).
- `webappssub2` is `disabled` and was reported/skipped.
- `moldavite` (Tailscale offline 22d) and `xp-farmer` (offline 1h) failed at "could not push
  deploy tools" (SSH connect timeout). They remain on their previous revision; the deploy is
  **not fully complete** per the invariant until they are online and re-verified.

## Deployment: v0.1.5 (2026-11-16)

- `v0.1.5` published at `main` `4292f41`; all reachable active machines were updated to ORT
  `0.1.5` through the in-product `/update` path (`FEAT-080`), which the owner accepted as the
  QA pass. `moldavite` and `xp-farmer` remain Tailscale-offline.
- No `standards-deploy-ort` TSV was produced for this cycle because the rollout was driven by
  the update path, not the deploy driver. The driver remains the canonical path for
  `INFRA-014` verification and rollback.
- Remaining owner-gated item is unchanged: the release-triggered control plane (systemd unit
  or self-hosted runner on `matrillobase1`) so a published `main` release deploys without a
  human. The manual interim procedure is `H-021`.

## Control Plane Live (2026-11-18)

Owner decision: systemd/timer-style polling, not a self-hosted GitHub runner; skip
`moldavite` and `xp-farmer` until they return.

- Added `~/standards/utilities/standards-deploy-ort-poll` (commit in the standards repo):
  reads the stable release list, ignores non-`v<semver>` tags (so the rolling
  `native-artifacts` preview can never trigger a deploy), resolves the release commit from
  `release-manifest.json` (with a tag-commit fallback), and runs
  `standards-deploy-ort --rev <commit>` exactly once per release.
- State and safety: `~/.local/share/ort/deploy-state` (last deployed tag+commit),
  `deploy-paused` (operator pause with reason), `deploy-last-failure` +
  `ORT_DEPLOY_BACKOFF_SECS` (default 3600) to avoid re-hitting a failing fleet every tick,
  `flock` on `deploy-poll.lock`, and per-run TSV reports in `~/.local/share/ort/deploy-reports/`.
- Installed on the control host `matrillobase1` as a user cron entry every 5 minutes
  (`--install-cron`). No GitHub-hosted runner and no fleet credentials leave the host.
  A user `systemd` timer was not used because linger is off and `sudo` needs a password on
  that host; cron is the established non-root scheduling path in standards.
- Fleet state: `moldavite` and `xp-farmer` set to `pending` in
  `secret/standards/machines/<name>` with a reason and date, so the driver reports and
  skips them instead of failing. Promote them back to `active` when they are online.
- Seeded `deploy-state` at `v0.1.5` (`4292f41`) because that release is already installed
  on the reachable fleet, so the first tick is a no-op.

Verification:

- `--status` shows state `v0.1.5 4292f41...`, not paused, 1 cron line.
- Plain poll: `v0.1.5 already deployed; nothing to do`.
- Fresh state dir `--dry-run`: `would deploy v0.1.5 (4292f41c...)`.
- `--pause` / `--resume` round-trip verified.
- `standards-machine-status moldavite` and `xp-farmer` both read `pending` with reasons.

Remaining: owner QA of the release→deploy path on the next real `main` release (watch the
first automatic run), then close.

## v0.1.14 evidence (2026-12-11)

- `standards-deploy-ort-poll` picked up `v0.1.14` on its own cron tick (no manual run) and drove the
  release→deploy path canary-first: all active machines `ok`/`verified` at `d67c27d` (jasper,
  webapps, matrillobase1, matrillosub1/2, j8rsxy, xp-farmer, panda-express); webappssub1/2 skipped
  `disabled`, moldavite skipped `pending`.
- This is the first automatic run the card's remainder was waiting to observe. Report:
  `~/.local/share/ort/deploy-reports/standards-deploy-ort-20261211T211503Z.tsv`.

## QA Lane Audit Closeout — 2026-12-15

- Disposition: Fixed / Done (promoted `qa` -> `done`).
- Evidence: First automatic cron release-to-deploy run observed on v0.1.14; canary plus all active machines verified, inactive skipped with reasons.
