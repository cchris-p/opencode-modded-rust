# ORT Self-QA Suite

Agent-driven, model-agnostic, headless verification for the ORT product. The
agent runs QA; the human does not.

## Why this exists

Interrupt, abort, and "does it actually stop" behavior has historically been
verified only by the operator noticing a failure in the live TUI. That is why
defects like `BUG-057` (Esc does not stop a thinking turn) keep coming back:
there was no repeatable harness that drives the real product path and catches
the regression. This suite closes that gap.

It is distinct from:

- `QA-001` / `QA-002` - deterministic SSE/stream and session-loop tests, and the
  live DeepSeek smoke script. Those are provider/model-specific and do not drive
  the integrated abort/TUI paths.
- `.opencode/skills/scopemux-self-qa/` - scoped to the ScopeMux retrieval
  provider (local Qwen via Ollama), not general ORT behavior.

## Design

- **Deterministic mock provider** (`scripts/qa/mock-openai-server.py`): an
  OpenAI-compatible SSE server on the shared chat-completions path used by
  `opencode-go`, `deepseek`, `openrouter`, `groq`, and any custom
  `@ai-sdk/openai-compatible` provider. It can stream reasoning, stay quiet (a
  silent thinking phase), stream text, and - critically - record when the client
  drops the connection.
- **Isolated runtime**: each run uses a fresh `HOME`/`XDG_*` tree and a scrubbed
  environment (`env -i` + whitelist) so the operator's DB, config, and model pins
  cannot leak in. Never touches the real `opencode.db`.
- **Signal, not eyeballing**: checks assert a status field, a persisted terminal
  record, or a mock connection-close event. A green check is evidence.
- **Two layers**:
  - `interrupt` - server-side abort path (the runtime/`SessionPrompt` layer).
  - `tui-interrupt` - the real TUI `Esc Esc` -> `POST /session/{id}/abort` path,
    driven in a tmux pty against the same mock.

## Usage

```sh
# Build first (or use an existing binary via QA_BIN)
cargo build -p opencode-cli

scripts/qa/ort-qa.sh --list
scripts/qa/ort-qa.sh interrupt
scripts/qa/ort-qa.sh tui-interrupt
scripts/qa/ort-qa.sh all
```

`interrupt` runs two scenarios: continuous reasoning streaming (abort mid-stream)
and a quiet thinking phase (abort while no output is arriving). `tui-interrupt`
attaches the real TUI binary to a live server and sends the interrupt gesture.

`QA_ESC_PRESSES` (default 2) controls how many `Esc` presses `tui-interrupt`
sends; a single press intentionally does not confirm the interrupt, so
`QA_ESC_PRESSES=1` is a useful negative control.

## What a check asserts

For an abort to count as a pass:

1. the session returns to `idle` within a bounded time;
2. a durable terminal record (`error` / `finish_reason` = aborted) is persisted;
3. the mock observed the provider **connection close** (generation actually
   stopped, not just the session view); and
4. assistant content stops growing.

Requirement 3 is the one the old QA never checked, and the reason a session can
look stopped while tokens keep burning.

## Extending

Add a check with the same shape: start an isolated runtime (`ort-qa-lib.sh`),
create a session rooted at a fixture workspace, drive a real endpoint or the TUI,
extract a deterministic signal, tear down, and exit non-zero on failure. Name it
`ort-qa-<subject>.sh` and register it in `ort-qa.sh`.
