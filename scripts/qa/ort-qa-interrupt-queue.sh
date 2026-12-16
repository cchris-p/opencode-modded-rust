#!/usr/bin/env bash
# ort-qa-interrupt-queue.sh - prove abort stops the session completely when a
# follow-up prompt is waiting in the queue (BUG-057).
#
# Regression: interrupt used to cancel only the active turn, so the drain loop
# immediately started the queued prompt. The old turn showed "interrupted" while
# a new turn kept thinking/streaming. A complete stop clears the queue and idle
# is reached with no further provider step.

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

qa_require_bin
qa_init
qa_start_mock reasoning_stream 30
qa_start_server
qa_new_session

qa_log "session=$QA_SID model=$QA_MODEL mock=http://127.0.0.1:${QA_MOCK_PORT}/v1"
mark="$(qa_mock_mark)"
qa_prompt "First prompt that should keep streaming."
if ! qa_wait_busy 12; then
  echo "FAIL[interrupt-queue]: first run never became busy"
  exit 1
fi
if ! qa_wait_conversation_open 12; then
  echo "FAIL[interrupt-queue]: first provider conversation never opened"
  exit 1
fi
qa_prompt "Queued follow-up that must NOT run after stop."
sleep 0.5

status="$(qa_status_field status)"
if [ "$status" != "queued" ]; then
  echo "FAIL[interrupt-queue]: expected queued status after second prompt, got '$status'"
  exit 1
fi

opens_before="$(qa_mock_conversation_open_count)"
abort_json="$(curl -sf -X POST "${QA_BASE}/session/${QA_SID}/prompt/abort")"
qa_log "abort_response=$abort_json opens_before=$opens_before"
python3 - "$abort_json" <<'PY'
import json, sys
value = json.loads(sys.argv[1])
if value.get("aborted") is not True:
    raise SystemExit(f"aborted must be true, got {value!r}")
if int(value.get("cleared_queued", 0)) < 1:
    raise SystemExit(f"queued prompt must be cleared, got {value!r}")
PY

if ! qa_wait_idle 10; then
  echo "FAIL[interrupt-queue]: session did not return to idle after abort"
  exit 1
fi

sleep 2
opens_after="$(qa_mock_conversation_open_count)"
if [ "$opens_before" != "$opens_after" ]; then
  echo "FAIL[interrupt-queue]: queued follow-up started another provider step after abort ($opens_before -> $opens_after)"
  exit 1
fi

python3 - "$(curl -sf "${QA_BASE}/session/${QA_SID}/message")" <<'PY'
import json, sys
messages = json.loads(sys.argv[1])
users = [m for m in messages if m.get("role") == "user"]
assistants = [m for m in messages if m.get("role") == "assistant"]
if len(users) != 1:
    raise SystemExit(f"expected only the active user prompt to remain, got {len(users)}")
if len(assistants) != 1:
    raise SystemExit(f"expected exactly one (aborted) assistant turn, got {len(assistants)}")
assistant = assistants[-1]
if assistant.get("finish") != "aborted":
    raise SystemExit(f"expected aborted terminal turn, got finish={assistant.get('finish')!r}")
PY

echo "PASS[interrupt-queue]: abort cleared the queued prompt, returned to idle, and no second model step ran"
