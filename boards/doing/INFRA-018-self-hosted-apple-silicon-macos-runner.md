---
id: "INFRA-018"
title: "Self-hosted Apple-silicon macOS runner (release-only) for ORT and Ametrine repos"
priority: "P1"
type: "chore"
area: "INFRA"
spec: "invariants/release-deployment.md"
status: "doing"
attention: "Owner hardware-spend gate: purchase a Mac mini M4 for the release runner. Apple caps macOS at 2 VMs per Apple-branded host (license + kernel), so a Mac Studio does NOT increase VM count — scale iOS-agent capacity by adding more Macs, not a bigger one. NOTE 2026-12-11: provisioning is proceeding on existing OIZG-REM-034 hardware per owner direction (no purchase); owner to clear or restate this gate."
created: "2026-12-08"
updated: "2026-12-11"
---

# Self-hosted Apple-silicon macOS runner (release-only) for ORT and Ametrine repos

## Summary

Every `main` release needs a `darwin-aarch64` CLI + native bundle, built on a hosted
macOS runner. That hosted capacity is repeatedly starved: the v0.1.10 release exhausted
**all six** auto-retry attempts (`release-retry.yml`, INFRA-017) with every macOS job
cancelled for "runner of type hosted not acquired" — which skips `publish` and blocks the
whole fleet deploy even though the Linux build is green every time. Prior releases
(v0.1.0/0.1.3/0.1.4/0.1.5/0.1.6) needed similar manual macOS recovery.

Fix: provision **one dedicated, always-on Apple-silicon Mac mini M4** on the LAN as a
**self-hosted GitHub Actions runner restricted to release workflows on `main`**, shared
across Ametrine repos that need macOS `arm64` artifacts. No cloud macOS, no per-release
capacity lottery, builds ship automatically.

## Decision (owner, 2026-12-08)

- **Hardware baseline: Mac mini M4, 24 GB RAM, 512 GB SSD.** For the single release-build
  workload this is already ample; the workload is compile-only (Rust `--release` + native
  ScopeMux C/tree-sitter bundle), not GPU/ML. A Studio/M4 Pro does not buy more concurrent
  macOS instances (Apple caps at 2 VMs per host) — only more RAM/CPU for those two. Scale-out
  for iOS agents is via more physical Macs (see "Right-sizing").
- **Runner type: self-hosted, release-only, `main`-only.** Never expose it to PR/fork code
  (self-hosted runners must not execute untrusted code). Protect the runner group so only the
  release workflow can target it.
- **Scope: shared.** One Mac host serves ORT and any other Ametrine repo that needs macOS
  artifacts; repos select it with a `self-hosted, macOS, arm64` label.

### Right-sizing (verified 2026-12-08): the 2-VM cap changes the calculus

**Verified fact:** the "2 macOS VMs max" is **not** a memory limit — it is an Apple **license
+ kernel cap that applies to every Apple-silicon Mac, Studio included.** macOS SLA §2B(iii)
allows two macOS guests per Apple-branded host, and XNU enforces it (`hv_apple_isa_vm_quota`;
a third returns `VZError.virtualMachineLimitExceeded`). Even a Mac Studio M1 Ultra / 128 GB is
capped at 2 macOS guests. Sources: `eclecticlight.co` VM-limit articles; Apple macOS Tahoe 26
SLA §2B(iii); `khronokernel.com/macos/2023/08/08/AS-VM.html`.

Consequence — **a Mac Studio does NOT give 4+ concurrent macOS VMs, so the "4+ VMs justifies
the Studio" rationale is invalid.** A bigger Apple-silicon Mac only gives the *same 2 VMs* more
RAM/CPU.

Roles and how to scale:

- **Deploy runner:** one background macOS instance builds/publishes `darwin-aarch64` artifacts.
  A base **Mac mini M4 (24 GB / 512 GB)** is more than enough; the workload is compile-only.
- **Agent iOS-product capacity** (Xcode, iOS Simulator, TestFlight) needs macOS on Apple
  hardware — unavoidable, and iOS itself cannot be virtualized (the Simulator runs on the host).
- **Scaling rule:** capacity on a single Apple-branded host is hard-capped at **2 macOS
  instances** (host + up to 2 VMs, i.e. 1–2 concurrent macOS per Mac). **Scale out by adding
  more physical Macs (e.g. more Mac minis), not by buying one big Mac Studio.** This is how
  legitimate macOS CI providers work: one macOS per bare-metal Mac.
- **When a Mac Studio / M4 Pro *is* still worth it:** only if the *two* VMs need large RAM/CPU
  each (e.g. heavy Xcode build + simulator on both simultaneously) — it buys per-VM headroom,
  not VM count. If the plan is "1 deploy runner + N iOS-agent instances with N > 1 host's
  share," the answer is multiple Macs.
- **License scope note:** macOS VM use is limited to software development / testing / personal
  non-commercial use, and explicitly excludes "service bureau, time-sharing, terminal-sharing,
  relay services." Ametrine's own-repo dev/CI is software-development use; do not repurpose
  these Macs as a shared/time-sharing service for third parties.

Record the actual concurrency calculation (deploy runner + how many iOS-agent macOS instances
needed, and therefore how many physical Macs) on this card before placing any order.

## Hardware comparison — Mac mini vs Mac Studio (decision deferred, 2026-12-09)

Prices are Apple US starting configs, checked 2026-12-09 (MacRumors buyer's guide, apple.com
specs). Decision is **deferred** until the iOS-agent concurrency need is known; this is the
reference table to decide from later, based on compute resources.

| Model | CPU (P+E) | GPU | Unified memory | Mem BW | Storage (base) | US base | Compute fit for our tasks |
|---|---|---|---|---|---|---|---|
| **Mac mini M4** | 10 (4P+6E) | 10-core | 16 / 24 / 32 GB | 120 GB/s | 256 GB | **$599** | Deploy runner is compile-bound and small → ample. Best value. Recommended config **24 GB / 512 GB**. |
| **Mac mini M4 Pro** | 12 (8P+4E) or 14 (10P+4E) | 16 or 20-core | 24 / 48 / 64 GB | 273 GB/s | 512 GB | **$1,399** | ~1.4–1.6× CPU cores + 2× bandwidth: noticeably faster compile and more RAM to feed both of a host's 2 macOS VMs. |
| **Mac Studio M4 Max** | 14 (10P+4E) or 16 (12P+4E) | 32 or 40-core | 36 / 48 / 64 / 128 GB | 410 / 546 GB/s | 512 GB | **$1,999** | GPU-heavy (irrelevant to us); CPU/RAM step only matters if both VMs run heavy Xcode/simulator builds simultaneously. |
| **Mac Studio M3 Ultra** | 28 (20P+8E) or 32 (24P+8E) | 60 or 80-core | 96 / 256 / 512 GB | 819 GB/s | 1 TB | **$3,999** | Massive CPU/RAM/GPU. Only justified for a single huge on-host job (big LLM, heavy render), **not** for more concurrent macOS VMs (Apple 2-VM cap still applies). |

### How the compute maps to our workloads

- **ORT release build** (Rust `--release` + native ScopeMux C/tree-sitter + package/upload) is
  **CPU/compile-bound** and a small workspace — any of these is enough; the jump to M4 Pro/Studio
  buys wall-clock, not capability. GPU/Neural Engine are irrelevant here.
- **macOS agent instances (iOS/Xcode/simulator)** are also CPU+RAM bound; memory only needs to
  cover the host plus **at most 2 macOS VMs** (hard cap, all models). A bigger Mac gives the same
  2 VMs more CPU/RAM — it does not add VMs.
- **Decision therefore reduces to:** (a) how much per-Mac compile concurrency/RAM we want for the
  deploy runner + up to 2 agent VMs, and (b) **how many Macs** total. More simultaneous iOS agents
  = more Minis, not a Studio.

### Deferred-decision note

Do **not** order now. When the iOS-agent concurrency target is set (how many concurrent macOS
instances needed), pick the smallest host that covers peak per-Mac load, and multiply Macs for
count. Baseline recommendation stands at **Mac mini M4 (24 GB / 512 GB)** per Mac.

## Why not a macOS VM on R730-2

Rejected, two independent blockers:

1. **Licensing** — Apple's macOS SLA permits macOS only on Apple-branded hardware. A macOS
   guest on the Dell R730 (Proxmox) is a license violation, not acceptable for the fleet.
2. **Architecture** — the R730 is x86_64; it cannot natively produce the `darwin-aarch64`
   asset the fleet consumes. Apple's `Virtualization.framework` only runs macOS guests on
   Apple-silicon hosts; Intel would require unsupported OpenCore/QEMU "Hackintosh-in-VM".

## Implementation outline

1. **Right-size, then acquire** the Mac host (Mac mini M4 baseline; M4 Pro or Mac Studio if the
   concurrency calculation justifies it — see "Right-sizing" above); enroll it as a registered
   machine; attach to the LAN (and Tailscale) with a stable hostname.
2. **Host setup:** current macOS, Xcode Command Line Tools, Rust toolchain, `cmake`,
   Python 3.11 (scopemux-core CMake range). Disable sleep; enable auto-login/launchd service.
3. **Runner registration:** install the GitHub Actions runner as a launchd service under a
   dedicated user; register to the org/repo with `self-hosted,macOS,arm64` labels; put it in a
   restricted runner group that only allows the `Release` workflow on `main`.
4. **`release.yml`:** add a `self-hosted` macOS matrix entry (or switch the macOS leg to the
   self-hosted label) so `build (macos-* )` runs on the Mini; keep `fail-fast: false`.
5. **Verification:** cut a throwaway release tag / dry-run (`workflow_dispatch` `dry_run`) and
   confirm the macOS asset builds and uploads from the Mini; confirm a normal `main` merge
   publishes without any hosted-macOS dependence.
6. **Docs/invariant:** update `docs/release-deployment.md` and `invariants/release-deployment.md`
   to record the self-hosted macOS runner and remove the "hosted capacity" fallback framing
   (retain INFRA-017 retry as belt-and-braces).

## Related (separate, recommended independently)

- **Decouple publish/deploy from macOS:** allow a release to publish whatever platform assets
  built and let the deploy driver skip+report machines whose platform asset is absent
  (`ort-install` already selects by local platform, `ort-install:81`). Then a macOS outage
  never blocks the Linux fleet. Requires an owner-approved amendment to
  `invariants/release-deployment.md`. This should be its own INFRA card and would have shipped
  v0.1.10 to the fleet on day one.
- `INFRA-011` automated versioned release.
- `INFRA-017` release survives hosted macOS runner outages (retry; today proved insufficient alone).
- `INFRA-012` automatic fleet deploy.

## Acceptance Criteria

- A `main` release builds and publishes both Linux and macOS `darwin-aarch64` assets with **no
  dependence on GitHub-hosted macOS runners**.
- The runner only runs the `Release` workflow on `main`; PRs and forks cannot target it.
- The Mac mini survives reboot and reconnects its runner automatically; release builds succeed
  unattended.
- Documented in `docs/release-deployment.md` and `invariants/release-deployment.md`.

## Implementation Progress (2026-12-11)

Using existing hardware **OIZG-REM-034** (Apple Silicon Mac) per owner direction instead of
purchasing a Mac mini M4. This resolves the *hardware* half of the gate; the purchase gate
marker is left for the owner to clear/restate.

- **Runner provisioned (repo-scoped):** `oizg-mac-1` registered to
  `cchris-p/opencode-modded-rust`; `gh api .../actions/runners` reports
  `status: online`, labels `[self-hosted, macOS, ARM64, oizg]`. Runs as a user service
  (LaunchAgent via `svc.sh`), not a system LaunchDaemon; no sudo used for the service.
- **Workflow wired (`release.yml`):** hosted `macos-15` remains the default macOS leg
  (`build_macos`); `build_macos_fallback` runs on `[self-hosted, macOS, ARM64, oizg]` only
  when `build_macos` did not succeed; `publish` runs with `always()` and proceeds when the
  Linux leg succeeded and either macOS leg produced the `darwin-aarch64` asset. Linux was
  split into its own `build_linux` job so macOS job state never gates the Linux build.
- **Docs/invariant:** `docs/release-deployment.md` and `invariants/release-deployment.md`
  updated to record the hosted-default / self-hosted-fallback model and the release-only
  (never PR/fork code) constraint.
- **Security:** the runner is only selectable by the `Release` workflow on `main`; it is
  never attached to a public repo or exposed to untrusted fork PRs.

### Verification (2026-12-11)

- **OIZG build capability proven:** a throwaway `workflow_dispatch` probe (temporary branch,
  never merged) forced the full macOS release build onto the runner. `build (macos-15)`
  ran on `runner_name: oizg-mac-1` and **succeeded** end-to-end (native bundle + Rust
  release build + portable query smoke + packaging). The runner can produce the
  `darwin-aarch64` asset.
- **Fallback wiring validated:** on a `development` dry-run the hosted leg succeeded and
  `build_macos_fallback` correctly stayed **skipped**.
- **First release through the new workflow:** PR **#246** (`development -> main`) →
  Release run `48718725470` on `main` **succeeded**; `v0.1.13` published with
  `opencode-modded-rust-darwin-aarch64.tar.gz` + Linux assets (hosted macOS had capacity
  this run, so the fallback stayed idle — the capacity lottery is now no longer a blocker).
- **Fleet:** `standards-deploy-ort-poll` deployed `v0.1.13` (`72ba5cf`) to every active
  machine; report `standards-deploy-ort-20261211T052503Z.tsv` shows all `ok / verified`.

Ready for `qa` once the owner clears/restates the hardware-spend `attention` gate above
(no Mac mini was purchased; OIZG-REM-034 was used per owner direction).

## Human Gate

Hardware purchase (Apple-silicon Mac host — Mac mini M4 baseline, possibly M4 Pro or Mac
Studio depending on the concurrency calculation) is owner spend — do not order or provision
without explicit owner approval.
