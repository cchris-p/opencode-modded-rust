---
id: "BUG-099"
title: "Continuing a session (`--continue` / `--session`) reverts to the default model instead of the session's model"
priority: "P1"
type: "bug"
area: "BUG"
spec: ""
status: "qa"
created: "2026-12-11"
updated: "2026-12-12"
---

# Continuing a session reverts to the default model

## Summary

Starting ORT with a non-default model (for example `ortii`, which launches the
TUI against a local Qwen4 model with `--model ollama/<tag>`), then exiting and
reopening with `--continue` or `--session <id>`, silently continues the session
on the workspace/product default model instead of the model the session was
using.

The reported reproduction used the `ortii` alias, but the failure is not
specific to it: the resume hint ORT prints (`ort --session <id>`) does not carry
`--model`, and the TUI never restored the session's recorded model.

## Reproduction

1. Launch a session with a non-default model, e.g. `ortii` (`--model ollama/<tag>`).
2. Send at least one prompt (records the model on the assistant turn).
3. Exit, then reopen with `ort --continue` or `ort --session <id>`.
4. Send a prompt: it runs on the current default (e.g. `opencode-go/deepseek-v4.1-flash`),
   not the model from step 1.

## Evidence

Real stored sessions show the model switching mid-session (same session id),
which is the revert:

```text
ses_931ebfc9bf854c5b9fa3c3335533eba1 "Frontend Tests for Board Item on Branch"
  ... 2026-12-02 19:xx  assistant  ollama/inkling-2-mini:latest
  ... 2026-12-02 21:49  assistant  deepseek/deepseek-flash   <- resumed on default
```

Root cause:

- Each assistant turn persists `model_provider`/`model_id` in message metadata
  (`crates/opencode-session/src/prompt.rs`), and message metadata survives a
  server restart.
- The TUI only seeded `context.current_model` from `OPENCODE_TUI_MODEL` or the
  config default; on resume it never read the session's recorded model
  (`crates/opencode-tui/src/app/app.rs`).
- The server `/session/{id}/prompt` route resolved `req.model` then
  `config.model`, never the session's recorded model
  (`crates/opencode-server/src/routes.rs`), so a client that omitted `model`
  (`run --continue`) also reverted.

## Fix

- TUI: on startup with an initial session (`--continue` / `--session` /
  attach), restore the provider/model from the newest assistant turn that
  recorded one. An explicit `--model` / `OPENCODE_TUI_MODEL` still wins.
- Server: `/session/{id}/prompt` falls back to the session's recorded model
  when the request omits `model`, so non-TUI clients (`run --continue`) keep
  the session model too.

## Verification

- `cargo test -p opencode-tui` -> 299 passed (includes new
  `session_model_from_messages` tests).
- `cargo test -p opencode-server` -> 90 passed + 3 integration
  (includes new `session_recorded_model` tests).
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check -p opencode-cli` -> clean.

## Manual QA

- [ ] `ortii` -> send a prompt -> exit -> `ortii --continue` uses Qwen4.
- [ ] `ortii` -> send a prompt -> exit -> `ort --session <id>` restores Qwen4
      (requires the provider to be reachable/registered; otherwise the send
      reports the unavailable model instead of silently switching).
- [ ] `ort run --continue <msg>` after a non-default session keeps that model.
- [ ] Starting a brand-new session still uses the current default/selection.

## Dev Notes

- TUI restore runs only for the initial session resolved by `--continue` /
  `--session` / attach, so the existing manual-selection-to-workspace-default
  behavior for in-TUI session switching (FEAT-015) is unchanged.
- Restore reads the already-loaded messages, so it applies before the first
  draw and does not need a new API field or a second sync.
- Explicit `--model` / `OPENCODE_TUI_MODEL` overrides the restored model.
- Server fallback triggers only when the request omits `model`, keeping the TUI
  and `run --model` behavior unchanged.
- `cargo fmt --all -- --check` clean; `cargo test -p opencode-tui` 299 passed;
  `cargo test -p opencode-server` 94 + 3 integration passed.

## PR

- https://github.com/cchris-p/opencode-modded-rust/pull/260 (`development` base)

## Completion

- Merged into `development` via PR #260 (merge commit `5272492`, 2026-12-12).
- Branch `bug/BUG-099-continue-session-model` deleted locally and remotely.
- QA runs on the merged `development` build; card stays in `qa` until a QA pass
  is recorded or the owner marks it done.

## Next Agent Instructions

**Current state:** Fixed and merged into `development` via PR #260 (`5272492`); no open branch.
**Start here:** `boards/qa/BUG-099-continue-session-does-not-preserve-model.md` and `crates/opencode-tui/src/app/app.rs` (`apply_session_model`).
**Verify:** `cargo test -p opencode-tui -p opencode-server`; then run the Manual QA checklist above on the merged `development` build.
**Known issues:** A local profile's provider endpoint must still be registered (launch through `ortii`) when the restored model is an Ollama remote; the model id itself is restored regardless.
**Gates:** Owner QA / playtest on the merged `development` build. Do not promote to `done` without recorded QA or explicit owner direction.
**Do not:** touch `main`; change FEAT-015 in-TUI session-switch behavior without owner direction.
**References:** PR #260, `docs/provider-setup.md`.
