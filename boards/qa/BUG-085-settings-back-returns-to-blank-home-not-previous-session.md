---
id: "BUG-085"
title: "Leaving Settings/Provider returns to a blank Home session instead of the previous session"
priority: "P1"
type: "bug"
area: "BUG"
spec: ""
status: "qa"
created: "2026-12-04"
updated: "2026-12-04"
---

# Leaving Settings/Provider Returns To A Blank Home Session

## Intake

- Source: owner report (2026-12-04).
- Severity: `P1` (daily-driver navigation; no data loss, workaround is to pick
  the session again from the session list).
- Product: `opencode-modded-rust` (TUI router / Settings navigation).

## Reproduction

1. Open a session that has messages.
2. Open `Settings > Provider` (via `/provider`, `/settings`, `/connect`, or the
   settings entry point).
3. Press `Esc`.

Observed: the app returns to `Home`, shown as a blank `# New session`, not the
session that opened Settings. The previous session can still be re-selected from
the session list.

Expected: `Esc` returns to the exact screen that opened Settings (the previous
session), with its messages.

## Root Cause

`crates/opencode-tui/src/router.rs`.

`Router::navigate` pushed the route being *left* onto `history`, then set
`current` to the new route:

```text
Session -> navigate(Settings): history=[Home, Session], current=Settings
go_back(): pop -> history=[Home], current=Home   // skips Session
```

So every `go_back` skipped one level and landed on `Home`. `BUG-072` fixed Esc
being swallowed by the interrupt handler, which exposed this second, deeper bug:
Esc now reaches `Router::go_back`, but `go_back` itself returned to Home.

`Router::default()` was also derived, giving an empty `history` (so `go_back`
would be a no-op after the first navigation).

## Fix

- `navigate` now stores visited routes with the current route on top
  (`history.push(route); current = route`).
- `go_back` pops the current route and restores the actual previous screen
  (`Session -> Settings -> Esc` now yields `Session`).
- `Default` delegates to `new()`.
- The draw loop already re-creates the session view via `ensure_session_view`
  when the route is `Session`, so returning to the session renders its
  context-backed messages.

## Verification

- New router unit tests:
  - `go_back_from_settings_returns_to_previous_session_not_home`
  - `go_back_from_settings_opened_on_home_returns_home`
  - `go_back_walks_the_full_visit_stack`
  - `navigating_to_the_current_route_does_not_grow_history`
  - `default_router_behaves_like_new`
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-tui --lib` -> 268 passed,
  0 failed.
- `cargo fmt --all -- --check` -> clean.

## Merge / Closeout

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/224
- Branch: `fix/BUG-085-settings-back-to-session` (commit `54d631a`).
- **Merged into `development` on 2026-12-05** as merge commit `81383e8`; CI green
  (fmt, check, clippy, test, native). Feature branch deleted locally and
  remotely; `development` fast-forwarded and now contains the router fix.
- Card stays in `qa`: the installed `v0.1.7` artifact predates the merge, so the
  fix is not on the fleet until a `development -> main` release ships and the
  deploy control plane rolls it out. Re-verify on the released artifact, then
  move to `done`.

## Related

- `BUG-072` Esc could not leave Settings (fixed the Esc swallow; this is the
  follow-up return-target bug).
- `FEAT-073` Hide model text outside the model and provider menus.
