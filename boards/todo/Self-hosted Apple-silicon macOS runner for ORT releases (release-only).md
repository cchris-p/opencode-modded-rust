---
id: "INFRA-018"
title: "Self-hosted Apple-silicon macOS runner (release-only) for ORT and Ametrine repos"
priority: "P1"
type: "chore"
area: "INFRA"
spec: "invariants/release-deployment.md"
status: "todo"
attention: "Owner hardware-spend gate: purchase a Mac mini M4 (24GB/512GB) to host the release-only self-hosted macOS runner."
created: "2026-12-08"
updated: "2026-12-08"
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

- **Hardware: Mac mini M4, 24 GB RAM, 512 GB SSD.** A Mac Studio / M4 Max was considered
  and rejected as overkill — this workload is compile-only (Rust `--release` + native
  ScopeMux C/tree-sitter bundle), not GPU/ML. 24 GB/512 GB gives headroom for Cargo caches,
  multiple concurrent runners across repos, and long-term OS/Xcode updates.
- **Runner type: self-hosted, release-only, `main`-only.** Never expose it to PR/fork code
  (self-hosted runners must not execute untrusted code). Protect the runner group so only the
  release workflow can target it.
- **Scope: shared.** One Mini serves ORT and any other Ametrine repo that needs macOS
  artifacts; repos select it with a `self-hosted, macOS, arm64` label.

## Why not a macOS VM on R730-2

Rejected, two independent blockers:

1. **Licensing** — Apple's macOS SLA permits macOS only on Apple-branded hardware. A macOS
   guest on the Dell R730 (Proxmox) is a license violation, not acceptable for the fleet.
2. **Architecture** — the R730 is x86_64; it cannot natively produce the `darwin-aarch64`
   asset the fleet consumes. Apple's `Virtualization.framework` only runs macOS guests on
   Apple-silicon hosts; Intel would require unsupported OpenCore/QEMU "Hackintosh-in-VM".

## Implementation outline

1. **Acquire** Mac mini M4 (24 GB / 512 GB); enroll it as a registered machine; attach to
   the LAN (and Tailscale) with a stable hostname.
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

## Human Gate

Hardware purchase (Mac mini M4, 24 GB / 512 GB) is owner spend — do not order or provision
without explicit owner approval.
