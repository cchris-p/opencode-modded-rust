#!/usr/bin/env bash
# ort-qa.sh - entry point for the ORT self-QA suite.
#
# An agent-driven, model-agnostic, headless verification suite for the ORT
# product. Every check drives a real product path (server HTTP API and/or the
# real TUI) against a deterministic mock provider on an isolated HOME/DB, and
# asserts a deterministic signal (status field, persisted terminal record, or a
# mock connection-close event). See docs/qa-self-qa.md.
#
# Usage:
#   scripts/qa/ort-qa.sh --list
#   scripts/qa/ort-qa.sh interrupt         # server-side abort path (all models)
#   scripts/qa/ort-qa.sh interrupt-queue   # abort clears queued prompts (BUG-057)
#   scripts/qa/ort-qa.sh tui-interrupt     # TUI keypress -> abort path
#   scripts/qa/ort-qa.sh tui-interrupt-queue # TUI abort clears queued prompt
#   scripts/qa/ort-qa.sh permission-config workspace  # top-level permission config (BUG-124)
#   scripts/qa/ort-qa.sh all               # everything
#
# Requires a built binary at target/debug/opencode-modded-rust (or QA_BIN).

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

list_checks() {
  cat <<'EOF'
ORT self-QA checks:
  interrupt        Server-side abort stops an in-flight generation (reasoning
                   stream and quiet thinking phase) on the shared
                   OpenAI-compatible provider path. Regression net for BUG-057.
  interrupt-queue  Abort with a queued follow-up clears the queue, returns idle,
                   and never starts the queued prompt (BUG-057).
  tui-interrupt    Real TUI `Esc Esc` issues the abort and generation stops.
                   Covers the TUI client path the server check cannot.
  tui-interrupt-queue  Real TUI `Esc Esc` stops the active turn and clears a
                   queued follow-up prompt (BUG-057).
  question-pause   A pending `question` tool parks the run: no further model
                   step until the question is answered (BUG-056).
  permission-pause A pending permission ask parks the run: no further model
                   step until the permission is answered.
  permission-config Fresh session applies top-level external_directory
                   allow/deny from workspace or global opencode.json without
                   prompting (BUG-124); args: workspace|global|deny.
  child-permission-pause A pending permission ask inside a `task` subagent
                   parks the run and surfaces on the parent session route
                   (BUG-111).
  tui-question-pause   Real TUI shows the question prompt and the run stays
                   parked until it is answered.
  tui-permission-pause Real TUI shows the permission prompt and the run stays
                   parked until it is answered.
  tui-child-permission-pause Real TUI shows a child subagent's permission
                   prompt on the parent session and stays parked.
  tui-settings-back    Esc from Settings > Provider returns to the previous
                   session (transcript visible), not a blank Home. Regression
                   net for BUG-085.
  tui-thinking-hidden  Reasoning is hidden on a fresh launch; `/thinking`
                   reveals it and persists the override. Regression net for
                   FEAT-089.
  tui-mouse        Real TUI mouse flow on a scrolled session: assistant
                   response offers Copy only; user prompt -> Message Actions ->
                   Fork -> entry -> a new (fork #N) session becomes active with
                   the source retained. Regression net for BUG-106 / BUG-107 /
                   FEAT-095.
EOF
}

run() {
  case "$1" in
    interrupt)      exec "$HERE/ort-qa-interrupt.sh" "${@:2}" ;;
    interrupt-queue) exec "$HERE/ort-qa-interrupt-queue.sh" "${@:2}" ;;
    tui-interrupt)  exec "$HERE/ort-qa-tui-interrupt.sh" "${@:2}" ;;
    tui-interrupt-queue) exec "$HERE/ort-qa-tui-interrupt.sh" queue "${@:2}" ;;
    question-pause)   exec "$HERE/ort-qa-pause.sh" question "${@:2}" ;;
    permission-pause) exec "$HERE/ort-qa-pause.sh" permission "${@:2}" ;;
    permission-config) exec "$HERE/ort-qa-permission-config.sh" "${@:2}" ;;
    child-permission-pause) exec "$HERE/ort-qa-pause.sh" child "${@:2}" ;;
    tui-question-pause)   exec "$HERE/ort-qa-tui-pause.sh" question "${@:2}" ;;
    tui-permission-pause) exec "$HERE/ort-qa-tui-pause.sh" permission "${@:2}" ;;
    tui-child-permission-pause) exec "$HERE/ort-qa-tui-pause.sh" child "${@:2}" ;;
    tui-settings-back)    exec "$HERE/ort-qa-tui-settings-back.sh" "${@:2}" ;;
    tui-thinking-hidden)  exec "$HERE/ort-qa-tui-thinking.sh" "${@:2}" ;;
    tui-mouse)            exec "$HERE/ort-qa-tui-mouse.sh" "${@:2}" ;;
    *)
      echo "unknown check: $1" >&2
      list_checks >&2
      exit 2
      ;;
  esac
}

case "${1:-}" in
  ""|-h|--help|help) list_checks ;;
  --list|-l|list)    list_checks ;;
  all)
    "$HERE/ort-qa-interrupt.sh"
    "$HERE/ort-qa-interrupt-queue.sh"
    "$HERE/ort-qa-tui-interrupt.sh"
    "$HERE/ort-qa-tui-interrupt.sh" queue
    "$HERE/ort-qa-pause.sh" question
    "$HERE/ort-qa-pause.sh" permission
    "$HERE/ort-qa-permission-config.sh" workspace
    "$HERE/ort-qa-permission-config.sh" global
    "$HERE/ort-qa-permission-config.sh" deny
    "$HERE/ort-qa-pause.sh" child
    "$HERE/ort-qa-tui-pause.sh" question
    "$HERE/ort-qa-tui-pause.sh" permission
    "$HERE/ort-qa-tui-pause.sh" child
    "$HERE/ort-qa-tui-settings-back.sh"
    "$HERE/ort-qa-tui-thinking.sh"
    "$HERE/ort-qa-tui-mouse.sh"
    echo "ort-qa: ALL CHECKS PASSED"
    ;;
  *) run "$@" ;;
esac
