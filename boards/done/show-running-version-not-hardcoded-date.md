---
id: "BUG-117"
title: "Show the running ORT version instead of the hardcoded 2026.02.23 date"
priority: "P2"
type: "bug"
area: "BUG"
spec: "docs/opencode-tui.md"
status: "done"
created: "2026-12-06"
updated: "2026-12-17"
---

# Show the running ORT version instead of the hardcoded 2026.02.23 date

> **ID correction (2026-12-16):** originally filed as `BUG-090`; renumbered
> `BUG-117` to remove the collision with the slow-startup Ollama-probe card,
> which owns `BUG-090` in code comments and QA records. The historical branch
> name below is unchanged.

## Summary

The TUI home screen and sidebar render the product identity as
`omr 2026.02.23`. That string comes from a hardcoded `APP_VERSION_DATE`
constant, so it never reflects the version of the binary that is actually
installed and running. The owner wants the display to state the version that is
installed and running instead of the stale build date.

## Reported behavior

Owner report (2026-12-06):

> omr 2026.02.23 - this seems to be hardcoded on the default screen. I want to
> change it to state the version installed and running.

The installed artifact on this host reports `opencode-modded-rust 0.1.9` from
`--version`, while the TUI still shows `omr 2026.02.23`.

## Code evidence

- `crates/opencode-tui/src/branding.rs:3` defines
  `pub const APP_VERSION_DATE: &str = "2026.02.23";`.
- `crates/opencode-tui/src/components/home.rs:233` builds the default-screen
  label as `format!("{} {}", APP_SHORT_NAME, APP_VERSION_DATE)`.
- `crates/opencode-tui/src/components/sidebar.rs:543` renders
  `APP_VERSION_DATE` next to the product name.
- The CLI and server already report the compiled package version:
  `crates/opencode-cli/src/main.rs:969` and
  `crates/opencode-server/src/routes.rs:8085`.
- `crates/opencode-util/src/update.rs:153` already exposes the current package
  version through `env!("CARGO_PKG_VERSION")`.
- `docs/opencode-tui.md:9` documents `APP_VERSION_DATE` as the displayed value,
  so the doc needs updating with the code.

## Required change

- Replace the hardcoded date with the version of the binary that is running.
  `env!("CARGO_PKG_VERSION")` is the correct source for a compiled artifact; it
  reports whatever version the specific binary was built as, independent of any
  network or release-cache state.
- Show the product short name plus the version (for example `omr 0.1.9`) on the
  home/default screen and in the sidebar. Keep the existing layout and theme
  styling.
- If a short revision or channel is already embedded or cheaply available, it
  may be shown as a suffix, but it must be stable, offline, and testable. Do not
  make the display depend on a network update check.
- Remove the now-unused hardcoded constant, or rename it so no call site treats a
  literal date as the product version.
- If the TUI can attach to an already-running server from a different build,
  decide and document whether the footer shows the client version, the server
  version, or both when they differ. At minimum the default-launch path must
  show the running binary's version.

## Non-goals

- Changing the release versioning or upgrade flow (`INFRA-011`, `INFRA-013`).
- Changing what `--version` prints (`CLI-017` already made it print
  `opencode-modded-rust <version>`).
- Adding a new settings surface solely to toggle the version label.

## Done when

- The home/default screen and sidebar show the running binary's version (for
  example `omr 0.1.9`) and no hardcoded `2026.02.23` remains in rendered output.
- No call site uses a literal date as the product version.
- A test asserts the rendered identity uses the package version and not the old
  hardcoded date.
- `docs/opencode-tui.md` matches the implementation.
- `cargo test -p opencode-tui --lib`, `cargo fmt --all -- --check`, and
  `cargo clippy -p opencode-tui --all-targets` pass.

## Recommended verification

- Build the TUI, launch it, and confirm the default screen and sidebar show the
  same version as `opencode-modded-rust --version` for that binary.
- Run the installed `v0.1.9` artifact and confirm it shows `0.1.9`, not
  `2026.02.23`.
- Re-run after a version bump and confirm the label follows the new workspace
  version without touching a constant.

## Related Items

- `CLI-017` Show the ORT version for `ort --version` and `omr --version` - the
  CLI identity string this display should match.
- `FEAT-013` Model capability gating and deprecated model surfacing - adjacent
  settings/identity surface work.
- `START-003` Standardize product name - established `omr` / product naming.
## Dev Notes

- 2026-12-12: Implemented on branch `bug/BUG-090-running-version`.
- Replaced the hardcoded `APP_VERSION_DATE` constant in `crates/opencode-tui/src/branding.rs`
  with `APP_VERSION: &str = env!("CARGO_PKG_VERSION")`, so the rendered identity
  tracks the version the binary was compiled as.
- Home footer (`components/home.rs`) now renders `omr <version>` and the sidebar
  (`components/sidebar.rs`) renders `opencode-modded-rust (omr) <version>`.
- Added `footer_shows_running_package_version_not_hardcoded_date` in
  `components/home.rs`, which renders the home screen via `TestBackend` and
  asserts it contains `omr <CARGO_PKG_VERSION>` and does not contain
  `2026.02.23`.
- Updated `docs/opencode-tui.md` branding section to document `APP_VERSION`.
- Verification: `cargo test -p opencode-tui --lib` (300 passed),
  `cargo fmt --all -- --check`, and `cargo clippy -p opencode-tui --all-targets`
  all pass (clippy warnings are pre-existing).
## QA Handoff

- Merged PR #261 into `development` (merge commit 3cd4284); feature branch deleted (local + remote).
- QA the merged `development` build: run `ort-build` then `ort` and confirm the home footer shows `omr <version>` and the sidebar shows `opencode-modded-rust (omr) <version>`, matching `opencode-modded-rust --version` (currently `0.1.15`). Confirm no `2026.02.23` is rendered.

## QA Closeout — 2026-12-17

- Owner confirmed the running-version display works on the merged `development`
  build (home footer `omr <version>`; sidebar `opencode-modded-rust (omr) <version>`,
  no remaining hardcoded `2026.02.23` date) and directed promotion `qa -> done` on
  2026-12-17. Implementation merged in PR #261 (`3cd4284`); unit test
  `footer_shows_running_package_version_not_hardcoded_date` passes.
