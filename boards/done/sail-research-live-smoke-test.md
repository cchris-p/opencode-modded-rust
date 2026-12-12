---
id: "QA-004"
title: "Add an env-gated live Sail Research smoke test"
priority: "P2"
type: "feature"
area: "QA"
spec: "invariants/coding-session-behavior.md"
status: "done"
created: "2026-12-11"
updated: "2026-12-12"
---

# Add an env-gated live Sail Research smoke test

## Summary

`FEAT-094` adds the Sail provider. Add a repeatable, env-gated live smoke test so the
provider path is verified against the real endpoint, not just unit tests. Follows the
`scripts/qa/stream-smoke.sh` pattern.

## Depends on

- `FEAT-094` (Sail provider registered and selectable). Promote this card from `hold`
  to `todo`/`doing` when `FEAT-094` is merged into `development`.

## Scope

- Add `scripts/qa/sail-smoke.sh` (or a `sail` mode in `stream-smoke.sh`) that:
  - exits 0 with a skip message when `SAIL_RESEARCH_API_KEY` (or `SAIL_API_KEY`) is
    absent;
  - uses an isolated `HOME`/DB so it never touches the operator store (reuse
    `scripts/qa/ort-qa-lib.sh` where possible);
  - starts an isolated ORT server or drives the built CLI;
  - runs a text turn on a registered Sail model and asserts a non-empty reply;
  - runs a tool-bearing turn (for example "List the files in this workspace") and
    asserts the tool executed and the run reached a terminal state;
  - never prints the key; only reports model id and pass/fail.
- Document how to run it in `docs/provider-setup.md` and/or
  `wiki/agent-debugging-without-tui.md`.

## Non-goals

- Replacing manual TUI QA.
- A multi-provider live matrix.
- CI wiring that requires the secret; the script stays env-gated and local.

## Done when

- The script exists, is executable, skips cleanly without a key, and passes live on a
  fleet machine with the key.
- The live run's commit, model id, commands, and outcome are recorded here (never the
  key value).
- A failure produces a linked defect card rather than a silent pass.

## Related items

- `FEAT-094` Add Sail Research as a first-class ORT provider
- `QA-001` `scripts/qa/stream-smoke.sh` precedent

## Dev Notes (2026-12-12)

- Blocked on `FEAT-094`, which merged to `development` as `ab686d2`
  (PR #257). This card was promoted from `hold` and is implemented on
  `qa/QA-004-sail-smoke-test` (commit `2f30d7a`).
- `scripts/qa/sail-smoke.sh` is executable and:
  - exits 0 with a skip message when neither `SAIL_RESEARCH_API_KEY` nor
    `SAIL_API_KEY` is set;
  - sources `scripts/qa/ort-qa-lib.sh` for an isolated `HOME`/XDG tree and DB,
    so it never touches the operator store;
  - starts a fresh isolated ORT server with the key passed only into the server
    process environment (never printed or echoed);
  - runs one text turn (`Reply with exactly: OK`) and asserts a completed,
    error-free assistant reply with non-empty text;
  - runs one tool turn (`List the files in this workspace using a tool.`) and
    asserts a persisted `tool_result` with `is_error: false`, non-empty content,
    and an idle run;
  - reports only the model id and pass/fail.
- `docs/provider-setup.md` documents the run command.

## QA Verification (2026-12-12)

Machine: `matrillobase1`. Model: `sail/zai-org/GLM-5.3` (default in the script).

Live run (key sourced from `~/.config/opencode/.env`, never printed):

```sh
set -a; . ~/.config/opencode/.env; set +a
scripts/qa/sail-smoke.sh
# sail-smoke: starting isolated server on http://127.0.0.1:34137
# sail-smoke: session=ses_c316a717b5f44973a60c334cce5ffe93 model=sail/zai-org/GLM-5.3
# sail-smoke: text turn
# sail-smoke: tool turn
# sail-smoke: PASSED (text + tool turn on sail/zai-org/GLM-5.3)   (exit 0)
```

Skip path:

```sh
env -u SAIL_RESEARCH_API_KEY -u SAIL_API_KEY scripts/qa/sail-smoke.sh
# sail-smoke: SAIL_RESEARCH_API_KEY/SAIL_API_KEY unset; skipping live smoke.  (exit 0)
```

Result: pass. `cargo fmt --all` clean; the change is a shell script plus docs.

## QA Verification addendum (2026-12-12, macOS aarch64)

Re-ran the smoke on macOS (aarch64) from `development` @ `e25c75e`, binary built
with the published native bundle. Key injected from OpenBao `secret/env/shared`
via `openbao-secret-exec` (never printed):

```sh
SAIL_MODEL=sail/deepseek-ai/DeepSeek-V4.1-Flash-1017 scripts/qa/sail-smoke.sh
# sail-smoke: PASSED (text + tool turn on sail/deepseek-ai/DeepSeek-V4.1-Flash-1017)  (exit 0)
```

Skip path with both key vars unset -> exit 0 with the skip message.