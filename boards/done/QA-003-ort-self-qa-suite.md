---
id: "QA-003"
title: "ORT self-QA suite: agent-driven, model-agnostic integrated verification"
priority: "P1"
type: "feature"
area: "QA"
spec: "wiki/agent-debugging-without-tui.md"
status: "done"
created: "2026-12-04"
updated: "2026-12-15"
---

# ORT self-QA suite: agent-driven, model-agnostic integrated verification

## Summary

There is no agent-driven self-QA suite for **ORT** itself. The only self-QA harness that exists is
`scopemux-self-qa` (`.opencode/skills/scopemux-self-qa/`), which is scoped to the ScopeMux retrieval
provider path (local Qwen via Ollama), not to general ORT behavior. The ORT QA assets that do exist
are narrow and model-specific:

- `QA-001` (done): deterministic SSE/stream tests, a 3-turn session-loop test, and
  `scripts/qa/stream-smoke.sh` (live DeepSeek, env-gated).
- `QA-002` (qa): offline DeepSeek SSE fixture harness.
- `EPIC-001` Option C (not built): "extend `stream-smoke.sh`" - still DeepSeek-scoped.

None of these exercise the integrated, user-facing paths that keep regressing (interrupt/abort,
TUI key handling, status transitions, persistence across abort) in a **model-agnostic** and
**headless** way. `BUG-057` is the standing proof: it has been "fixed" several times and still
recurs because there is no repeatable QA that would catch it.

This card builds that missing suite: a repeatable, agent-driven, model-agnostic harness that drives
the real ORT runtime paths headlessly, captures deterministic signals, and is the required QA gate
for this product. The interrupt/abort lifecycle (`BUG-057`) is the first concrete check it must
cover, because that is the live defect that motivated the suite.

## Why this exists

- The human is currently the de-facto QA for ORT: interrupt, TUI behavior, and "does it stop" are
  verified by the operator noticing a failure, not by a harness. That is the root reason defects
  like `BUG-057` are reported ~20 times.
- Existing QA is provider/model-specific (`deepseek`) and layer-specific (parser/loop). It does not
  cover the abort path end-to-end, and it is not reusable for other surfaces.
- `wiki/agent-debugging-without-tui.md` already defines the philosophy ("non-TUI first, then TUI")
  but there is no concrete harness implementing it for ORT.

## Scope

Build a self-QA harness with these layers:

1. **Shared harness library** (`scripts/qa/ort-qa-lib.sh`): isolated `HOME`/DB per run (never the
   operator DB), free-port allocation, start/stop `opencode-modded-rust serve`, health wait, create
   session, `prompt_async`, `abort`, status polling, message fetch, terminal-record assertion, and
   clean teardown (including a trap so a failed run never leaks a server).
2. **Deterministic model-agnostic provider** (`scripts/qa/mock-openai-server.py`): an
   OpenAI-compatible `/chat/completions` SSE mock with selectable scenarios (continuous reasoning
   stream; **quiet reasoning phase with no bytes**, then reasoning; text; tool-call). It records
   connection open/close so a check can prove the client actually **dropped the provider stream** on
   abort (generation stopped), not merely that the session flipped to `idle`.
3. **Interrupt/abort check** (`scripts/qa/ort-qa-interrupt.sh`): the first check. For each mock
   scenario: prompt, wait until running, abort, then assert (a) status -> idle within a bound,
   (b) a durable terminal record (`error`/`finish_reason` = aborted) is persisted, (c) the mock
   observed the provider connection close within a bound, (d) assistant content does not grow after
   abort. This is model-agnostic because it uses the OpenAI-compatible path shared by
   `opencode-go`, `deepseek`, `openrouter`, `groq`, and other custom providers.
4. **TUI client check** (`scripts/qa/ort-qa-tui-interrupt.sh`): drive the real TUI in a pty (tmux)
   against the mock provider, send the interrupt gesture (`Esc` `Esc`), and assert the same
   provider-connection-close signal. This localizes the TUI keypress -> `POST /session/{id}/abort`
   path, which the Oct-2026 probes explicitly left unverified and which is the leading suspect for
   `BUG-057`.
5. **Runner + docs + skill**: a `scripts/qa/ort-qa.sh` entry point listing/selecting checks; a
   `docs/qa.md` (or extend `wiki/agent-debugging-without-tui.md`) describing the suite; and an
   `.opencode/skills/ort-self-qa/SKILL.md` so future agents run QA themselves instead of handing it
   to the human, mirroring `scopemux-self-qa` but scoped to the whole product.

## Non-goals

- Replacing the deterministic unit/integration tests (`QA-001`, `QA-002`); this suite sits on top.
- A full multi-provider live matrix; the mock makes the core path deterministic, and a live
  smoke against the default provider is an optional add-on, not the gate.
- Broad TUI rendering regressions (visual fidelity); the TUI check only covers input -> abort ->
  stop, not layout.
- Production CI wiring in this card; the suite must run locally/headlessly and be CI-ready, but
  enabling it in `.github/workflows/ci.yml` is a follow-up.

## Acceptance criteria

- `scripts/qa/ort-qa.sh --list` enumerates the available checks.
- `scripts/qa/ort-qa.sh interrupt` runs the interrupt check against a freshly built binary and a
  mock provider on an isolated DB, and exits non-zero when the provider stream is not dropped, the
  session does not return to idle, or no terminal record is written.
- The interrupt check fails on a deliberately broken build (e.g., a stubbed abort handler) and
  passes on a correct build - proving it is a real regression net, not a rubber stamp.
- `scripts/qa/ort-qa.sh tui-interrupt` (may land as a follow-up pass if pty driving is unstable)
  drives the real TUI and asserts the provider connection closes on `Esc` `Esc`.
- The suite is documented and there is an `ort-self-qa` skill that tells agents to run it.
- `BUG-057` uses the harness as its reproduction/verification evidence.

## Done when

- The interrupt/abort regression is caught deterministically, model-agnostically, and headlessly.
- The harness is reusable for other ORT surfaces (session continuity, tool loops, persistence).
- Future ORT QA is run by the agent via `scripts/qa/ort-qa.sh`, not by the human.

## Related items

- `BUG-057` - interrupt does not stop thinking; primary motivating defect and first check.
- `QA-001` - baseline non-TUI debug/QA suite (done).
- `QA-002` - deterministic DeepSeek fixture harness (qa).
- `EPIC-001` - DeepSeek reliability epic; Option C is the live gate this suite generalizes.
- `.opencode/skills/scopemux-self-qa/SKILL.md` - the scopemux-scoped harness this mirrors.
- `wiki/agent-debugging-without-tui.md` - the non-TUI-first philosophy this implements.

## Notes

- Created 2026-12-04 at the operator's direction: the self-QA suite for ORT does not exist (the
  existing one is scopemux-scoped), so it must be carded and implemented before continuing the
  `BUG-057` fix.
- Prefer the HTTP/server path for deterministic signals; use the pty/TUI check only for the
  client-layer path that the server path cannot cover.

## Dev Notes - 2026-12-04

Implemented the first working pass of the suite on `development`:

- `scripts/qa/mock-openai-server.py` - deterministic OpenAI-compatible SSE mock
  (reasoning stream, quiet thinking phase, text); records provider connection
  open/close so a check can prove generation stopped.
- `scripts/qa/ort-qa-lib.sh` - isolated `HOME`/XDG/DB, free port, scrubbed
  environment, mock/server start/stop, session + prompt + abort + status +
  terminal-record + mock-close helpers.
- `scripts/qa/ort-qa-interrupt.sh` - server-side abort check, scenarios
  `reasoning_stream` and `reasoning_quiet`; asserts idle, durable terminal
  record, provider connection close, and no content growth after abort.
- `scripts/qa/ort-qa-tui-interrupt.sh` - attaches the real TUI in a tmux pty to
  the live server, sends `Esc Esc`, and asserts the same connection-close signal.
  `QA_ESC_PRESSES=1` is a negative control.
- `scripts/qa/ort-qa.sh` - entry point (`--list`, `interrupt`, `tui-interrupt`,
  `all`).
- `docs/qa-self-qa.md` and `.opencode/skills/ort-self-qa/SKILL.md`.

## Verification - 2026-12-04

Binary: `target/debug/opencode-modded-rust` (built 2026-12-04 07:38, development
`2649aab`). All runs use an isolated temp `HOME`/DB and a mock provider; the
operator DB was never touched.

- `scripts/qa/ort-qa.sh --list` - lists both checks.
- `scripts/qa/ort-qa.sh interrupt` - PASSED both scenarios: abort returned the
  session to idle, persisted an aborted terminal record, and the mock observed
  the provider connection close (generation actually stopped).
- `scripts/qa/ort-qa-tui-interrupt.sh` (2 Esc) - PASSED: the real TUI issued the
  abort and the mock connection closed.
- Negative control `QA_ESC_PRESSES=1` - FAILED as designed: a single `Esc` only
  arms the confirmation, so the turn keeps running and the mock connection stays
  open. This is direct evidence for the `BUG-057` localization.

Residual / follow-ups:
- The mock's reasoning deltas opened a provider request and were cancelled, but
  in-progress reasoning was not observable through `/message` during the run
  (content length stayed 0 until the aborted terminal record). The connection
  close is the authoritative "generation stopped" signal; mid-stream reasoning
  visibility on `/message` is a separate observation to investigate.
- Wire `ort-qa.sh all` into CI as a follow-up.

## Update - 2026-12-04 (interrupt confirmation hardening)

- Mock gained a `text_stream` scenario (continuous visible content deltas) to
  drive the TUI under a real update load.
- `ort-qa-tui-interrupt.sh` accepts `QA_TUI_SCENARIO` (default `reasoning_quiet`),
  `QA_ESC_DELAY_MS` (inter-press delay) and `QA_CAPTURE_CONFIRM` (print the pane
  after the first press). This let the `BUG-057` fix be validated at an 8s
  inter-press gap and under ~50 deltas/s load: both PASS.
- Verified again: `scripts/qa/ort-qa.sh all` PASSED; `cargo test -p opencode-tui`
  262 passed.
## Extension - 2026-12-04 (question/permission pause checks)

Added model-agnostic pause checks that close the `BUG-056`/`BUG-084` gap and give
the "does a prompt stop the chat?" question a deterministic answer:

- `scripts/qa/mock-openai-server.py`:
  - `question_call` - first conversation step emits a valid `question` tool call;
    later steps finish with text.
  - `permission_call` - first conversation step emits a `read` of an
    out-of-workspace path (always asks permission); later steps finish with text.
  - The mock now parses the request body and logs whether a request is a real
    conversation step (tool catalogue + user message) versus a title/side
    request, and counts conversation steps separately.
- `scripts/qa/ort-qa-lib.sh`: `qa_mock_conversation_open_count`,
  `qa_assistant_signature`, `qa_wait_question_pending`,
  `qa_wait_permission_pending`, `qa_reply_question`, `qa_reply_permission`.
  Also stopped double-logging mock events (stderr no longer appends to the same
  JSONL as the mock's own log file).
- `scripts/qa/ort-qa-pause.sh question|permission`: server-path check. A pending
  prompt must produce no second conversation provider step and no assistant
  growth for 4 s, then the run must resume after the answer. Positive control
  built in so a dead session cannot false-pass.
- `scripts/qa/ort-qa-tui-pause.sh question|permission`: real TUI check. The
  prompt must be rendered in the pane, the run must stay parked, and it must
  resume after the answer.
- `scripts/qa/ort-qa.sh`: registers `question-pause`, `permission-pause`,
  `tui-question-pause`, `tui-permission-pause`, and runs them in `all`.

Verification on `development` (`188c181`):

- `scripts/qa/ort-qa.sh all` -> ALL CHECKS PASSED
  (`interrupt`, `tui-interrupt`, `question-pause`, `permission-pause`,
  `tui-question-pause`, `tui-permission-pause`).
- The same pause checks also PASS on the installed `v0.1.6` (`88e0502`) binary,
  proving the runtime suspend contract was already released; only the TUI display
  (`BUG-084`) differed.

## Release - 2026-12-04 (suite shipped and validated on the deployed binary)

- The suite and its pause checks shipped in `v0.1.7` (release PR #223, merge
  `6dc24cb`).
- Post-deploy validation with
  `QA_BIN=~/.local/share/ort/bin/current/opencode-modded-rust`:
  `scripts/qa/ort-qa.sh all` -> ALL CHECKS PASSED on the installed `v0.1.7`
  artifact, including `question-pause`, `permission-pause`,
  `tui-question-pause`, `tui-permission-pause`, and the 8s inter-press
  `tui-interrupt`.

## QA Lane Audit Closeout — 2026-12-15

- Disposition: Fixed / Done (promoted `qa` -> `done`).
- Evidence: Self-QA suite shipped in v0.1.7 and `scripts/qa/ort-qa.sh all` passed on the deployed binary.
