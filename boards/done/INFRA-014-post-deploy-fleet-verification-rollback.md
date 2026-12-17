---
id: "INFRA-014"
title: "Verify every fleet deployment and roll back on failure"
priority: "P1"
type: "feature"
area: "INFRA"
spec: "invariants/release-deployment.md"
status: "done"
created: "2026-11-05"
updated: "2026-12-17"
---

# Verify Every Fleet Deployment And Roll Back On Failure

## Summary

Every machine that receives a release must prove it is running the release correctly.
Add a post-deploy verification pass and an automatic rollback path so a bad release or a
bad machine does not leave the fleet in a mixed, silent state.

## Current State

- `INFRA-008` adds `opencode-modded-rust debug scopemux-queries`, which resolves and
  materializes the embedded query set.
- `ort-install` verifies the download checksum and installs per revision; `ort-doctor`
  reports the installed revision.
- There is no fleet-wide post-deploy verification or rollback driver today.

## Scope

- Add a verification driver (a `standards` utility or a script in this repo) that, for each
  machine:
  - confirms the installed revision equals the release manifest revision;
  - confirms the binary runs (`opencode-modded-rust version`);
  - confirms `debug scopemux-queries` resolves a directory containing the expected
    language query files (for example `rust/docstrings.scm`);
  - optionally runs a bounded, read-only smoke task and checks `provider=scopemux` when the
    local Qwen profile is active;
  - records a machine-readable result and exit status.
- Integrate it into the `INFRA-012` deploy driver:
  - verify the canary before fan-out;
  - verify every machine after install;
  - aggregate results into a deploy report artifact and a release summary;
  - fail the deploy/release if any active machine fails.
- Rollback:
  - on failure, reinstall the previous revision on the affected machines (or the whole
    canary stage) automatically;
  - mark the release as not fully deployed and surface the failing machines;
  - keep the previous revision/asset available until the release is confirmed.
- Keep verification read-only and bounded; no task-state or source mutation.
- Add a dry-run/report-only mode for audit.

## Acceptance Criteria

- Every deployment produces a per-machine verification report.
- The canary must pass before the fleet fan-out begins.
- Any failed machine fails the deploy and is rolled back or clearly blocked with the previous
  revision restored.
- The release summary lists installed revisions, successes, failures, and skipped inactive
  machines.
- `debug scopemux-queries` proves the portable query bundle works on each machine.
- No verification step mutates task state or user data.

## Verification

- Run the verifier against a healthy machine; it reports the expected revision and query
  files.
- Point it at a machine with a mismatched revision and confirm it fails.
- Simulate a failed install on the canary and confirm the rollback restores the prior
  revision.
- Confirm the report is attached to the release/deploy artifact and summarized.

## Non-Goals

- The deploy fan-out itself (`INFRA-012`).
- Full end-to-end model/tool evaluation on every machine (that remains a separate QA pass).
- Monitoring/alerting integration (candidate follow-up with Zabbix/Healthchecks).

## Related Items

- `INFRA-008` portable query bundle and `debug scopemux-queries`.
- `INFRA-012` automatic fleet deploy.
- `INFRA-015` invariant and runbook.

## Implementation (2026-11-08)

Implemented in `~/standards` (commit `d34ed93` on `development`):

- `utilities/ort-verify`: read-only. Checks the installed revision (`bin/current`),
  `opencode-modded-rust version`, and `debug scopemux-queries` resolving
  `rust/docstrings.scm`. Emits human or tab-separated output; non-zero on failure.
- Integrated into `utilities/standards-deploy-ort`: verifies the canary before fan-out,
  verifies every active machine after install, rolls back failed machines to their previous
  revision, and records a per-machine report (TSV).

Local check on `matrillobase1`: `ort-verify` correctly fails the currently installed
pre-INFRA-008 binary (no `debug scopemux-queries`), which is expected until the first release
with the embedded query set is deployed.

Remaining QA gate: run the verifier against the fleet after the first v0.1.0 deploy and
confirm every active machine passes.

## Verification: v0.1.3 (2026-11-12)

- `ort-verify --rev e2334a35e2262a48ac1050b623ce7ba759dd59d7` passed on 8/10 active machines
  after install: version and `debug scopemux-queries` resolve `rust/docstrings.scm`.
- `moldavite` and `xp-farmer` were unreachable (Tailscale offline), so install/verify could not run;
  these are connectivity failures, not verification regressions.
- `j8rsxy` (macOS arm64) passed with the manually assembled Darwin `.rev=e2334a3` asset, confirming
  the tree-identical macOS fallback is valid.

## Verification: v0.1.4 (2026-11-13)

- `ort-verify --rev cc9befa1b581676a9e6614add9fdf9aa989cae4c` passed on 7/10 active
  machines after install: `webapps`, `webappssub1`, `matrillobase1`, `matrillo`,
  `matrillosub1`, `matrillosub2`, `j8rsxy`.
- `jasper`, `moldavite`, and `xp-farmer` were unreachable (Tailscale offline), so
  install/verify could not run; these are connectivity failures, not verification
  regressions. `webappssub2` is disabled/skipped.
- Canary: `webapps` passed before fan-out. Report:
  `/tmp/standards-deploy-ort-20261113T190453Z.tsv`.

## Verification: v0.1.5 (2026-11-16)

- `v0.1.5` published at `main` `4292f41` (`4292f41c2c4b8bc67c819a21ae98e02cbf17e31d`); assets
  assembled through the manual macOS recovery path documented on `INFRA-011`.
- Installed on `matrillobase1` via `ort-install`; `ort-verify` reports
  `rev=4292f41c2c4b8bc67c819a21ae98e02cbf17e31d version=0.1.5`.
- Owner accepted the fleet install/update run as the QA pass (`FEAT-080`): all reachable
  active machines were updated to ORT `0.1.5`. `webappssub2` is `disabled`/skipped.
- `moldavite` and `xp-farmer` remain Tailscale-offline and still need the `v0.1.5` revision;
  connectivity failures, not verification regressions.
- No per-machine TSV was produced this cycle because the update ran through the in-product
  `/update` path rather than `standards-deploy-ort`; the automated trigger is still
  `INFRA-012`'s owner-gated remainder.

## v0.1.14 verification (2026-12-11)

- `standards-deploy-ort` verified every active machine at `d67c27d` (`v0.1.14`): jasper, webapps,
  matrillobase1, matrillosub1, matrillosub2, j8rsxy, xp-farmer, panda-express all `ok`.
- Inactive machines skipped as designed: webappssub1/sub2 (`disabled`), moldavite (`pending`).
- Report: `~/.local/share/ort/deploy-reports/standards-deploy-ort-20261211T211503Z.tsv`.

## QA Pass — 2026-12-17 (rollback failure simulation)

- Ran a local, isolated simulation of a failed canary install with fake
  `ssh`/`scp`/`flock` and a fake target HOME (no fleet hosts touched):
  - Previous installed rev: `oldrev` (`bin/current -> oldrev`).
  - Fake `ort-install` partially switched `current -> newrev`, then exited 1.
  - `standards-deploy-ort --rev newrev --canary testhost` recorded:
    - `testhost	active	oldrev	newrev	fail	install failed`
    - `testhost	active	newrev	oldrev	rolled-back	restored previous`
  - Exited 1 and aborted before fan-out; `bin/current` was restored to `oldrev`.
- Combined with the recorded v0.1.14 fleet verification above (all active machines
  `ok`, inactive machines skipped), the remaining rollback gate is cleared.
  Promotion `qa -> done` recorded 2026-12-17.