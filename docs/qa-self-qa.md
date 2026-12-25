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
  provider (Sail Research `Qwen/Qwen3.6-35B-A3B`, flex tier via background
  Responses), not general ORT behavior.

## Design

- **Deterministic mock provider** (`scripts/qa/mock-openai-server.py`): an
  OpenAI-compatible SSE server on the shared chat-completions path used by
  `opencode-go`, `deepseek`, `openrouter`, `groq`, and any custom
  `@ai-sdk/openai-compatible` provider. It can stream reasoning, stay quiet (a
  silent thinking phase), stream text, and - critically - record when the client
  drops the connection.
- **Isolated runtime**: each run uses a fresh `HOME`/`XDG_*` tree and a scrubbed
  environment (`env -i` + whitelist) so the operator's DB, config, and model pins
  cannot leak in. Never touches the real `opencode.db`. On macOS the harness
  also mirrors its config into `~/Library/Application Support/opencode`, because
  `dirs::config_dir()` ignores `XDG_CONFIG_HOME` there.
- **Signal, not eyeballing**: checks assert a status field, a persisted terminal
  record, or a mock connection-close event. A green check is evidence.
- **Two layers per behavior** (server path first, then the real TUI):
  - `interrupt` - server-side abort path (the runtime/`SessionPrompt` layer).
  - `tui-interrupt` - the real TUI `Esc Esc` -> `POST /session/{id}/abort` path,
    driven in a tmux pty against the same mock.
  - `interrupt-queue` / `tui-interrupt-queue` - abort with a queued follow-up
    prompt clears the queue and reaches idle without starting the queued turn
    (BUG-057 complete-stop regression).
  - `question-pause` / `permission-pause` - a pending `question` tool call or
    permission ask must issue **no further provider step** and no assistant
    growth until it is answered, then resume (BUG-056 / BUG-084).
  - `permission-config` - a fresh session must honor top-level
    `permission.external_directory` allow/deny rules from workspace or global
    `opencode.json`: with an allow rule the out-of-workspace read runs with no
    pending ask and reaches the follow-up model step; with a deny rule it
    completes without asking and the tool result reports denial (BUG-124).
    Args: `workspace` (default), `global`, `deny`.
  - `tui-question-pause` / `tui-permission-pause` - the real TUI shows the
    prompt, the run stays parked, and it resumes after the answer.
  - `child-permission-pause` - a permission ask inside a `task` subagent parks
    the child run and surfaces on the parent session's scoped permission route
    (BUG-111).
  - `tui-child-permission-pause` - the real TUI shows the child subagent's
    permission prompt on the parent session and stays parked until answered.
  - `tui-settings-back` - `Settings > Provider` opened from a session and exited
    with `Esc` returns to that session (its transcript is still on screen), not
    a blank Home. Regression net for BUG-085.
  - `tui-thinking-hidden` - reasoning is hidden on a fresh isolated launch and
    `/thinking` persists the visibility override. Regression net for FEAT-089.
  - `tui-mouse` - the real TUI mouse path on a long, scrolled session: clicking
    an assistant response opens Message Actions with Copy only (no Fork on
    agent responses/thinking/tool calls); clicking a visible earlier user
    message opens Message Actions with Copy + Fork; clicking Fork opens the
    fork dialog, and clicking an entry creates and switches to a new
    `(fork #N)` session while the source is retained. The check then restarts
    the server on the same isolated store and verifies both source and fork
    reload with independent message IDs and their expected histories.
    Regression net for BUG-106 (wrong-line click mapping), BUG-107 (dialogs not
    mouse-operable), BUG-123 (fork durable identity/history), and FEAT-095.

## Usage

```sh
# Build first (or use an existing binary via QA_BIN)
cargo build -p opencode-cli

scripts/qa/ort-qa.sh --list
scripts/qa/ort-qa.sh interrupt
scripts/qa/ort-qa.sh interrupt-queue
scripts/qa/ort-qa.sh tui-interrupt
scripts/qa/ort-qa.sh tui-interrupt-queue
scripts/qa/ort-qa.sh question-pause
scripts/qa/ort-qa.sh permission-pause
scripts/qa/ort-qa.sh permission-config workspace
scripts/qa/ort-qa.sh permission-config global
scripts/qa/ort-qa.sh permission-config deny
scripts/qa/ort-qa.sh tui-question-pause
scripts/qa/ort-qa.sh tui-permission-pause
scripts/qa/ort-qa.sh child-permission-pause
scripts/qa/ort-qa.sh tui-child-permission-pause
scripts/qa/ort-qa.sh tui-settings-back
scripts/qa/ort-qa.sh tui-thinking-hidden
scripts/qa/ort-qa.sh tui-mouse
scripts/qa/ort-qa.sh all
```

`tui-mouse` seeds a multi-turn session, scrolls the attached TUI to the bottom
with `/bottom`, and injects raw SGR left-click events (`ESC [ < 0 ; COL ; ROW M`
/ `m`) into the tmux pane. It asserts an assistant response offers Copy only
(no Fork), a user prompt offers Copy + Fork, the click resolves the exact
message, the Message Actions and Fork Session dialogs are operable by mouse, and
the fork creates and switches to a new `(fork #N)` session while the source
remains. It also restarts the server on the same isolated store and asserts the
source and fork hydrate with independent message IDs and boundaries (BUG-123).
Set `QA_MOUSE_SEED_TURNS` to change the seeded turn count (default 24).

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

For a **pause** check to count as a pass:

1. the mock's first conversation step emits the `question` / permission-asking
   tool call;
2. the pending request is observable (`GET /session/{id}/question` or
   `GET /permission`), and the real TUI renders it (`tui-*` checks);
3. no additional conversation provider step occurs and assistant parts do not
   grow while the prompt is unanswered; and
4. answering/rejecting resumes the run with a second conversation provider step
   (a positive control so a dead session cannot false-pass).

`MOCK_SCENARIO=question_call` / `permission_call` back the pause checks; the mock
classifies requests as conversation steps (tool catalogue + user message) versus
side requests (e.g. title generation) so only real agent steps are counted.

## Extending

Add a check with the same shape: start an isolated runtime (`ort-qa-lib.sh`),
create a session rooted at a fixture workspace, drive a real endpoint or the TUI,
extract a deterministic signal, tear down, and exit non-zero on failure. Name it
`ort-qa-<subject>.sh` and register it in `ort-qa.sh`.
