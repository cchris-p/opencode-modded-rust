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
#   scripts/qa/ort-qa.sh tui-interrupt     # TUI keypress -> abort path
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
  tui-interrupt    Real TUI `Esc Esc` issues the abort and generation stops.
                   Covers the TUI client path the server check cannot.
EOF
}

run() {
  case "$1" in
    interrupt)      exec "$HERE/ort-qa-interrupt.sh" "${@:2}" ;;
    tui-interrupt)  exec "$HERE/ort-qa-tui-interrupt.sh" "${@:2}" ;;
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
    "$HERE/ort-qa-tui-interrupt.sh"
    echo "ort-qa: ALL CHECKS PASSED"
    ;;
  *) run "$@" ;;
esac
