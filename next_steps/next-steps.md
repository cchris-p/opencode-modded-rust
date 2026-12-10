# Where We Left Off - 2026-12-10 15:31 EST

## Where We Left Off
Release **PR #244** (`development -> main`) was merged to `main` (`796211c`) and
version bumped `0.1.12 -> 0.1.13`, shipping `BUG-092` (#242) and `BUG-093` (#243).
But the **Release workflow cannot publish**: every `macos-15` hosted job is cancelled
("not acquired by Runner of type hosted"), so `publish` is skipped and **no `v0.1.13`
release exists**. `release-retry.yml` (INFRA-017) is auto-retrying (attempt 3/6 in
flight). The Linux asset builds fine. The fleet control plane (`standards-deploy-ort-poll`
on mb1) is healthy and idle at `v0.1.12 7ed64e3`, not paused; it will deploy `v0.1.13`
within ~5 min of publish. **The fleet still runs v0.1.12** — the BUG-092/BUG-093 fixes
are not on any machine yet.

## Needs Human Intervention
- **macOS release runner** (`INFRA-018`, owner hardware-spend gate) — the durable fix for the hosted-macOS shortage now blocking v0.1.13 publish. Alternative: approve the **decouple-publish invariant amendment** so the Linux fleet can ship without the macOS asset. Owner decision required either way.
- **`SCOPE-020`** → **`DECISION-019`**: owner ScopeMux live-usage/QA gate then DECISION confirmation; blocks all `DECISION-*` implementation.
- Stale `qa`/`hold`/`refinement` cards (`bd -ca`): owner QA/clearance or 90-day shipped-unverified auto-close.

## Stale Handoffs
- **H-027** (publish v0.1.10): **archived** this session (superseded by v0.1.11/12). Hardware work remains on `INFRA-018`.
- **H-023**: partial — `FEAT-082` §1 in `qa`; §2 dependency-free; §3/`DECISION-018` gated.
- **H-025**: blocked, owner-gated (`SCOPE-020` → `DECISION-019`).
- **H-026**: in-progress — `FUTURE-PROOFING-018` in `qa`, `STD-199` todo in `~/standards`.

## Doing Review
- No cards in `doing`. Active frontier: v0.1.13 publish (blocked on hosted macOS), then `lapis` QA of `BUG-092`.

## Recommended Order
1. **Get v0.1.13 published** — wait on the auto-retry for a hosted macOS runner; if attempt 6 exhausts, choose `INFRA-018` hardware or the decouple-publish path (owner). [blocked: infra / owner]
2. **`lapis` QA of the fixed build** — after deploy, confirm fast first prompt + no orphan accumulation (`BUG-092`). [follows #1]
3. **`FEAT-082` §2** — claim + card session-context banner; dependency-free quick win that does not touch the release. [quick win, can start now]
4. **`STD-199` / `FUTURE-PROOFING-018`** — finish the perf-telemetry archive ingest side in `~/standards` to close `H-026`. [cross-repo]
5. **Owner gates** — pass `SCOPE-020` then `DECISION-019` to unblock `DECISION-*` (`H-025`). [owner only]

## Best Next Step
- Deploy is in the automation's hands (macOS retry loop); the fleet updates on its own
  once `v0.1.13` publishes. Meanwhile the unblocked, non-release-dependent work is
  **`FEAT-082` §2** (claim + card session-context banner), which does not risk the
  in-flight release.

## Offer
- I can start `FEAT-082` §2 now while the macOS retry runs, and keep an eye on v0.1.13
  publish; or hold and report when the release publishes. Which do you prefer? [awaiting your OK]

## Completed
- 2026-12-10: Archived superseded `H-027`.
- 2026-12-10: Bumped `0.1.13`, opened and **merged** release PR #244 to `main` (`796211c`) under owner deploy authorization; all required checks green.
- 2026-12-10: `BUG-092`/`BUG-093` fixed-build verified on `matrillobase1` (clean bootstrap, orphan reaped, WAL 0 B, DB healthy).

## Notes
- Session role: `agent-1`.
- Render constraint: hosted `macos-15` runner availability is the sole publish blocker; Linux assets build cleanly each attempt.
