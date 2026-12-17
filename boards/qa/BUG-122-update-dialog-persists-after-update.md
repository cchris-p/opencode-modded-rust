---
id: "BUG-122"
title: "Update dialog remains open after updating and can still offer download/install for the same version"
priority: "P2"
type: "bug"
area: "BUG"
spec: "docs/release-deployment.md"
status: "qa"
created: "2026-12-17"
updated: "2026-12-17"
---

# Update dialog remains open after updating and offers install for the same version

## Intake

- Source: owner report
- Severity: P2 — degraded update UX with a workaround (close the dialog manually)
- Reported: 2026-12-17, by owner
- Product: `opencode-modded-rust` (TUI update dialog / update check)

## Reproduction

1. Trigger the in-product update flow from a managed artifact install (for example
   `/update` or the update notice/dialog) and install an available update.
2. Observe the update dialog: it stays visible after the install completes, and
   `Available:` / the `[Enter] Install` action can remain available.
3. In some cases the dialog shows the same semantic version as the running build
   (for example `0.1.21` vs `v0.1.21`) while still offering download/install.

## Impact

The operator cannot trust the update dialog state: it can look like an update is
still pending after it was installed, or offer the same version again. Repeatedly
pressing install is confusing and may re-run the installer against an already
current install.

## Evidence

- Code pointers (to confirm during investigation):
  - `crates/opencode-tui/src/app/app.rs:3045` `apply_update_install_report`:
    on a successful install it sets `applied_update_rev`, clears `pending_update`
    and the update notice, and records a status message, but does not clear the
    dialog's `available` update (`UpdateDialog::set_available`) or close the
    dialog.
  - `crates/opencode-tui/src/components/dialogs/update.rs:84` `can_install`:
    returns `available.is_some() && !installing`; the dialog's `set_status`
    clears `installing` but leaves `available` set, so the Install hint can remain
    active after an install finishes.
  - `crates/opencode-tui/src/app/app.rs:3084` `open_update_dialog` uses the
    `installed_info.version` / `installed_info.rev` captured at App construction
    (`app.rs:367`), not a refreshed value after an install.
  - `crates/opencode-tui/src/app/app.rs:1343` `UpdateChecked` clears the dialog
    update only in specific follow-up outcomes (for example when the returned
    update rev matches `applied_update_rev`); cached/throttled checks and the
    post-install state can leave stale `available`.
  - `crates/opencode-util/src/update.rs` `resolve_published` stores the stable
    tag with its `v` prefix as `Published.version` (`v0.1.21`), while
    `installed_info.version` is `CARGO_PKG_VERSION` (`0.1.21`); `decide` compares
    revisions first and only rejects older semantic versions, and `cached_outcome`
    compares `rev` only — a same-semantic-version update can be offered when the
    rev differs or cached state is stale, with the `v` prefix making the display
    look like the same number.
  - `crates/opencode-util/src/update.rs` `install` treats `ort-install` exit 0 as
    success unconditionally (including a no-op when already at the published rev)
    and reports `Installed ...`.
- Root cause: confirmed. The post-install dialog kept `available` set after
  `set_status`, leaving `can_install()` true; `UpdateChecked` only cleared it on
  a narrow follow-up path; `open_update_dialog` reused startup-captured
  installed info; stable publishing used a `v`-prefixed version while the
  running version had no prefix; `ort-install` no-op success was reported as a
  fresh install.
- Fix reference: PR #295 (merged `a321971`; branch `bug/BUG-122-update-dialog-stale`).
- Verification: local unit/TUI tests passed (see Dev Notes); merged-development QA pending.

## Suggested fix / acceptance

- On a successful install report, clear the dialog's `available` update (so
  `can_install()` is false), keep an installed/restart status, and never show the
  download/install action for the revision that was just installed.
- Keep the dialog state consistent after a background `UpdateChecked`: an
  `Available` outcome with the applied revision must clear `available`; a
  `NoUpdate`/current-rev outcome must close or show up-to-date. Re-check/refresh
  installed version and rev rather than relying only on startup-captured values.
- Do not offer an update when the published revision equals the installed
  revision; treat same semantic version + different rev explicitly (show both
  short revs and explain why, or suppress if not a real update). Normalize the
  `v`-prefix/version display so current and available versions compare readably.
- Treat a no-op `ort-install` as already up to date rather than a fresh install.
- Add state-transition tests for the dialog (success clears available and install
  action; failure keeps retry state), the version/rev decision, and a reopening
  dialog after install.

## Disposition

Open — carded 2026-12-17 from owner report. Duplicate search performed across
todo/qa/doing/hold/refinement: related done cards are `FEAT-080` (detect and
suggest updates) and `FEAT-081` (`/update` input command); no existing card covers
the stale post-update dialog/same-version offer.

## Dev Notes (2026-12-17)

- `crates/opencode-util/src/update.rs`:
  - Added `display_version` (strips a leading `v`/`V` on numeric versions).
  - `decide` and `cached_outcome` now suppress downgrades and, on stable, a
    different revision carrying the same semantic version (no same-version
    offer from a development build against a release tag). Preview still
    compares revisions.
  - `install` detects a no-op `ort-install` stdout path (`.../bin/current/...`)
    and reports `Already up to date` instead of `Installed ...`; fresh install
    messages normalize version labels.
  - Tests: `display_version_strips_v_prefix_only_for_versions`,
    `decide_suppresses_same_semantic_version_on_stable`,
    `cached_outcome_suppresses_same_semantic_version_on_stable`,
    `install_stdout_noop_detection`, `install_reports_noop_as_already_up_to_date`.
- `crates/opencode-tui/src/components/dialogs/update.rs`:
  - Added `UpdateDialog::set_installed` (clears `available`, `checking`, and
    `installing`; keeps the dialog open with the installed/restart status).
  - Dialog render normalizes current/available version display.
  - Tests: `successful_install_clears_available_and_install_action`,
    `failed_install_keeps_available_for_retry`,
    `reopening_after_install_has_no_available_update`.
- `crates/opencode-tui/src/app/app.rs`:
  - On a successful `UpdateInstallFinished`, `apply_update_install_report` now
    clears the dialog's installable update via `set_installed`; failure keeps
    `available` for retry.
  - `open_update_dialog` refreshes `installed_info` from the current artifact
    before opening.
  - `UpdateChecked` applied-revision handling uses `set_installed`; notice and
    toast labels use normalized `display_version`.
- `README.md`: documented the stable same-version suppression, normalized
  labels, no-op-install message, and post-install dialog state.
- Verification:
  - `cargo fmt --all --check` — clean.
  - `TMPDIR=<realpath TMPDIR> SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-util` — **28 passed** (the default macOS symlinked `TMPDIR` triggers the pre-existing `installed_rev_requires_artifact_bin_layout` path-canonicalization failure; passes with canonical `TMPDIR`).
  - `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui` — **342 passed**.
  - `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-util -p opencode-tui --all-targets` — clean for touched files; pre-existing warnings remain elsewhere.

## Merge Closeout (2026-12-17)

- PR #295 (`bug/BUG-122-update-dialog-stale`) merged into `development` at
  merge commit `a321971`; CI checks (`check`, `clippy`, `fmt`, `test`, `native`)
  all passed.
- Local and remote `bug/BUG-122-update-dialog-stale` branch deleted; checkout
  returned to synced `development`.
- Card remains in `qa` awaiting a QA report or explicit owner completion.
- QA on merged `development`: open `/update` after an install (and after a no-op
  current install) and confirm the dialog clears the installable update and
  `[Enter] Install`, shows the installed/restart or already-up-to-date status,
  does not offer a stable same-version update, and renders versions without a
  leading `v`.
