#!/usr/bin/env bash
# ort-qa-interrupt.sh - model-agnostic interrupt/abort QA check.
#
# Proves the ORT server-side abort path actually STOPS generation, not just the
# session status. For each mock scenario it:
#   1. starts an isolated server + deterministic mock provider,
#   2. sends a prompt that enters a long reasoning phase,
#   3. aborts mid-generation,
#   4. asserts the session returns to idle, a durable terminal record is
#      persisted, the mock observed the provider connection CLOSE, and assistant
#      content stops growing.
#
# This is the regression net for BUG-057 and is provider-agnostic: the mock sits
# on the shared OpenAI-compatible path used by opencode-go, deepseek, openrouter,
# groq and any custom provider.
#
# Scenarios:
#   reasoning_stream  continuous reasoning deltas (active streaming abort)
#   reasoning_quiet   silent thinking phase, then deltas (quiet-phase abort)
#
# Usage: scripts/qa/ort-qa-interrupt.sh [scenario ...]
# Exit: 0 pass, 1 any failure, 2 missing binary.

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

SCENARIOS=("$@")
if [ "${#SCENARIOS[@]}" -eq 0 ]; then
  SCENARIOS=(reasoning_stream reasoning_quiet)
fi

qa_require_bin
qa_init

qa_stop_services() {
  local pid
  for pid in "$QA_SERVER_PID" "$QA_MOCK_PID"; do
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  QA_SERVER_PID=""
  QA_MOCK_PID=""
  QA_MOCK_PORT=""
  QA_SID=""
}

overall=0
for scenario in "${SCENARIOS[@]}"; do
  qa_log ""
  qa_log "=== interrupt check: scenario=$scenario ==="
  rm -f "$QA_MOCK_LOG" "$QA_SERVER_LOG"
  quiet=8
  [ "$scenario" = "reasoning_quiet" ] && quiet=12

  if ! qa_start_mock "$scenario" "$quiet"; then
    qa_log "FAIL[$scenario]: mock did not start"
    overall=1
    qa_stop_services
    continue
  fi
  if ! qa_start_server; then
    qa_log "FAIL[$scenario]: server did not start"
    overall=1
    qa_stop_services
    continue
  fi
  if ! qa_new_session; then
    qa_log "FAIL[$scenario]: could not create session"
    overall=1
    qa_stop_services
    continue
  fi
  qa_log "session=$QA_SID model=$QA_MODEL mock=http://127.0.0.1:${QA_MOCK_PORT}/v1"

  mark="$(qa_mock_mark)"
  qa_prompt "Think carefully and reason about a hard problem before answering."

  fail=""
  if ! qa_wait_busy 12; then
    fail="session never reported busy (run did not start)"
  elif ! qa_mock_wait_open "$mark" 12; then
    fail="provider request never opened on the mock"
  elif ! qa_wait_conversation_open 12; then
    fail="provider conversation step (tool catalogue) never opened on the mock"
  fi

  if [ -z "$fail" ]; then
    # reasoning_stream: confirm we are actually streaming before aborting.
    # reasoning_quiet: sit inside the silent phase (no content) before aborting.
    if [ "$scenario" = "reasoning_stream" ]; then
      i=0
      while [ "$(qa_content_len)" -eq 0 ] && [ "$i" -lt 80 ]; do
        sleep 0.1
        i=$((i + 1))
      done
    else
      sleep 1
    fi
    before="$(qa_content_len)"
    qa_log "content_before_abort=$before; issuing abort"

    if ! qa_abort; then
      fail="abort request failed"
    elif ! qa_wait_idle 10; then
      fail="session did not return to idle within 10s of abort"
    elif ! qa_has_terminal_record; then
      fail="no durable terminal record persisted after abort"
    elif ! qa_mock_wait_close "$mark" 6; then
      fail="provider connection did NOT close after abort (generation kept running)"
    fi

    if [ -z "$fail" ]; then
      sleep 1
      after="$(qa_content_len)"
      qa_log "content_after_abort=$after"
      if [ "$after" -gt $((before + 300)) ]; then
        fail="assistant content kept growing after abort ($before -> $after)"
      fi
    fi
  fi

  if [ -n "$fail" ]; then
    qa_log "FAIL[$scenario]: $fail"
    qa_log "--- server log tail ---"
    tail -30 "$QA_SERVER_LOG" >&2 || true
    qa_log "--- mock log ---"
    tail -20 "$QA_MOCK_LOG" >&2 || true
    overall=1
  else
    qa_log "PASS[$scenario]: abort stopped generation; session idle with terminal record"
  fi

  qa_stop_services
done

echo ""
if [ "$overall" -eq 0 ]; then
  echo "ort-qa-interrupt: PASSED (${SCENARIOS[*]})"
else
  echo "ort-qa-interrupt: FAILED" >&2
fi
exit "$overall"
