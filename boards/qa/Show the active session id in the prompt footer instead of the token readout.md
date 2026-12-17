---
id: "FEAT-091"
title: "Show the active session id in the prompt footer instead of the token readout"
priority: "P3"
type: "feature"
area: "FEAT"
spec: ""
status: "qa"
created: "2026-12-07"
---

# Show the active session id in the prompt footer instead of the token readout

## Summary

The prompt footer's bottom-right readout currently shows the context-window token
count and cost (`1.2K (56%) · $0.12`). That information is already shown in the
session header and repeated in the sidebar `Context` section, so it is
redundant. Replace it with the active **session id**, which is directly useful
for resuming a specific session and for identifying the session in bug reports.

- Bottom-right footer shows the active `session_id` while a session route is
  active, in a muted style.
- The token/cost readout is removed from the footer (header + sidebar still show
  it).
- The readout is omitted when the terminal is too narrow to fit it, matching the
  existing graceful-degradation behavior.

## Intake

- Source: owner request (2026-12-07).
- Severity: `P3` (display-only convenience; no behavior change).
- Product: `opencode-modded-rust` (TUI prompt footer).

## Acceptance

- [ ] Footer bottom-right shows the active session id, not tokens/cost.
- [ ] Session header and sidebar still show token/cost (unchanged).
- [ ] No layout regression on narrow terminals; readout is skipped if it does not
      fit.

## Implementation

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/236
- `crates/opencode-tui/src/components/prompt.rs` — the footer's right-side
  readout is now the active `session_id` (`footer_id_text`), replacing the
  token/cost `usage_text`.
- `crates/opencode-tui/src/components/session.rs` — the `FUTURE-PROOFING-018`
  per-turn `tok/s` readout moves from the footer into the session header readout
  (next to context % and cost) so that telemetry is preserved.
- Session header and sidebar `Context` section keep their token/cost display.

## Verification

- Same as FEAT-090: `cargo fmt --all --check`,
  `cargo check -p opencode-tui -p opencode-cli`, and
  `cargo test -p opencode-tui` (285 passed) on the PR branch.

## Merge

- PR #236 merged into `development` as `973157b` (2026-12-07).
- Remaining gate: owner QA of the footer session-id readout and header tok/s;
  not promoted to `done`.

## Regression — 2026-12-17 (owner QA)

- Owner QA found the header's top-right token-consumption and `tok/s` readout
  missing after `FEAT-101` moved the TUI to `GET /session/{id}/messages`.
- Root cause: the paged path round-tripped messages through
  `opencode_types::SessionMessage`, which lacked `usage`, and durable message
  payloads omitted `usage`; `message_to_info` therefore returned zero `tokens`
  and the header hid context/cost/`tok/s`.
- Fix: carry and persist `usage` in `opencode_types::SessionMessage` and the
  storage payload, with a legacy `metadata.usage` fallback for older rows.
- Coverage added: server paged-route usage test, storage round-trip and legacy
  fallback tests, TUI API mapping test, and a rendered-header readout test
  (wide and narrow terminals).
