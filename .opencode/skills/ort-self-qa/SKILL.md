---
name: ort-self-qa
description: Agent-driven QA for the whole ORT product (not just scopemux). Use when a board item reaches QA/verification, or the user asks to QA, verify, self-QA, or confirm a change works, and the behavior is in the server/session runtime, interrupt/abort, TUI client path, or other integrated product surface. The agent runs QA; never hand it back to the human.
license: MIT
compatibility: opencode
metadata:
  audience: maintainers
  workflow: self-qa
---

# ORT Self-QA

## Policy: the agent does QA, not the human

The human does not perform integrated QA for ORT. Do not ask the user to "test
this", click through the TUI, or confirm behavior. Run the suite, capture the
evidence, and record pass/fail on the board card.

`scopemux-self-qa` is scoped to the ScopeMux retrieval provider only; this skill
covers the rest of the product. Use both when a change touches scopemux.

## The suite

Entry point: `scripts/qa/ort-qa.sh`. Full notes: `docs/qa-self-qa.md`.

```sh
cargo build -p opencode-cli     # or ort-build
scripts/qa/ort-qa.sh --list
scripts/qa/ort-qa.sh interrupt        # server-side abort stops generation
scripts/qa/ort-qa.sh tui-interrupt    # real TUI Esc Esc -> abort stops generation
scripts/qa/ort-qa.sh all
```

Both run against a deterministic mock OpenAI-compatible provider on an isolated
`HOME`/DB, and assert a deterministic signal (status field, persisted terminal
record, or mock connection-close event). Set `QA_BIN` to test a specific binary
(for a worktree, use the shared-target binary). `QA_ESC_PRESSES=1` is a negative
control that must FAIL (one Esc does not confirm).

## Procedure

1. Identify the artifact: branch/commit and the built binary under test.
2. Run the relevant check(s). For a behavior not yet covered, add an
   `ort-qa-<subject>.sh` with the same shape and register it in `ort-qa.sh`.
3. Capture the signal as evidence (mock log close event, status transition, or
   persisted terminal record). Strip ANSI before parsing logs.
4. Record on the board card: commit, binary, command, observed signal, pass/fail.
5. Tear down: the scripts kill their own server/mock/tmux on exit; verify no
   orphaned `opencode-modded-rust serve` or mock process remains.
6. Move the card only on real evidence. A merge is not QA; a green unit test is
   not integrated QA.

## Non-TUI first, TUI for the client layer

`wiki/agent-debugging-without-tui.md` is the rule: prove the runtime through the
server HTTP path first. If the server path passes and the TUI still misbehaves,
the defect is in the TUI/client layer - then use `tui-interrupt` (tmux/pty) to
drive the real key path.

## Pitfalls

- The operator environment leaks fleet model pins and Ollama hosts. The scripts
  scrub the environment; do the same in a new check or you will test the wrong
  provider.
- `prompt_async` resolves only the configured default model; the sync `/prompt`
  route honors an explicit `model`. Pin the mock model via `/prompt`.
- A session that flips to `idle` is not proof generation stopped - require the
  mock connection-close signal.
- Do not use the interactive `ort` TUI for automated QA; use `attach` in a tmux
  pty so keys can be driven and the result is reproducible.
