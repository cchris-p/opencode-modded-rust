#!/usr/bin/env bash
# ort-qa-pause.sh - prove a pending user prompt (question / permission) parks the
# run until it is answered.
#
# The mock provider emits one tool call on the first conversation step, then a
# plain text follow-up on any later step. A correct runtime suspends on the tool
# (the `question` ask or a permission ask) and issues NO further provider step
# until the harness answers. A broken runtime keeps going: the mock logs another
# conversation request and/or assistant content grows while the prompt is open.
#
#   scripts/qa/ort-qa-pause.sh question    # BUG-056: question parks the run
#   scripts/qa/ort-qa-pause.sh permission  # permission ask parks the run
#   scripts/qa/ort-qa-pause.sh child       # BUG-111: child task permission parks
#
# Both are model-agnostic (shared OpenAI-compatible path) and run on an isolated
# HOME/DB with a scrubbed environment.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=ort-qa-lib.sh
source "$HERE/ort-qa-lib.sh"

MODE="${1:-question}"
case "$MODE" in
  question)   SCENARIO="question_call" ;;
  permission) SCENARIO="permission_call" ;;
  child)      SCENARIO="child_permission_call" ;;
  *)
    echo "usage: $0 question|permission|child" >&2
    exit 2
    ;;
esac

qa_require_bin
qa_init
qa_start_mock "$SCENARIO" 0
qa_start_server
qa_new_session

echo "scenario=$SCENARIO session=$QA_SID model=$QA_MODEL base=$QA_BASE"
qa_prompt "Run the $SCENARIO QA check."

PENDING_ID=""
if [ "$MODE" = "question" ]; then
  if ! PENDING_ID="$(qa_wait_question_pending 20)"; then
    qa_log "no pending question appeared; mock log tail:"
    tail -20 "$QA_MOCK_LOG" >&2 || true
    echo "FAIL[$SCENARIO]: question tool did not produce a pending ask"
    exit 1
  fi
elif [ "$MODE" = "child" ]; then
  if ! PENDING_ID="$(qa_wait_session_permission_pending "$QA_SID" 20)"; then
    qa_log "no pending child permission appeared; mock log tail:"
    tail -20 "$QA_MOCK_LOG" >&2 || true
    echo "FAIL[$SCENARIO]: child permission ask did not produce a pending request on the parent route"
    exit 1
  fi
  CHILD_PERM_SID="$(qa_pending_permission_session "$QA_SID")"
  if [ -z "$CHILD_PERM_SID" ] || [ "$CHILD_PERM_SID" = "$QA_SID" ]; then
    echo "FAIL[$SCENARIO]: expected a descendant session permission, got session '${CHILD_PERM_SID}' (parent $QA_SID)"
    exit 1
  fi
  qa_log "child permission owned by session=$CHILD_PERM_SID parent=$QA_SID"
else
  if ! PENDING_ID="$(qa_wait_permission_pending "$QA_SID" 20)"; then
    qa_log "no pending permission appeared; mock log tail:"
    tail -20 "$QA_MOCK_LOG" >&2 || true
    echo "FAIL[$SCENARIO]: permission ask did not produce a pending request"
    exit 1
  fi
fi

sig_before="$(qa_assistant_signature)"
opens_before="$(qa_mock_conversation_open_count)"
qa_log "pending $MODE id=$PENDING_ID sig=$sig_before conversation_opens=$opens_before"
qa_log "watching 4s for continuation while the $MODE is unanswered"
sleep 4

sig_after="$(qa_assistant_signature)"
opens_after="$(qa_mock_conversation_open_count)"

if [ "$opens_before" != "$opens_after" ]; then
  echo "FAIL[$SCENARIO]: runtime issued another model step while $MODE pending (opens $opens_before -> $opens_after)"
  exit 1
fi
if [ "$sig_before" != "$sig_after" ]; then
  echo "FAIL[$SCENARIO]: assistant content changed while $MODE pending ($sig_before -> $sig_after)"
  exit 1
fi

# Positive control: answering resolves the ask and the run must resume with a
# second provider conversation step. Without this the "no second step" result
# could be a dead session rather than a parked one.
if [ "$MODE" = "question" ]; then
  qa_reply_question "$PENDING_ID"
else
  qa_reply_permission "$PENDING_ID" reject
fi

resumed=0
for _i in $(seq 1 150); do
  if [ "$(qa_mock_conversation_open_count)" -gt "$opens_before" ]; then
    resumed=1
    break
  fi
  sleep 0.1
done
if [ "$resumed" != "1" ]; then
  echo "FAIL[$SCENARIO]: run did not resume after the $MODE was answered"
  exit 1
fi
qa_wait_idle 20 || true

echo "PASS[$SCENARIO]: run stayed parked on the pending $MODE and resumed only after it was answered"
