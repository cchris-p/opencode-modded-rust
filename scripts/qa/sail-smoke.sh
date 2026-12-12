#!/usr/bin/env bash
# sail-smoke.sh - env-gated live smoke test for the Sail Research provider.
#
# Proves the real Sail path (not just unit tests) works: it starts an isolated
# ORT server with the fleet key, then runs one text turn and one tool-bearing
# turn on a registered Sail model, asserting a completed reply and an executed
# tool. It never touches the operator's HOME/DB, never prints the key, and exits
# 0 with a skip message when no key is present.
#
# Usage:
#   SAIL_RESEARCH_API_KEY=<key> scripts/qa/sail-smoke.sh
#   SAIL_MODEL=sail/zai-org/GLM-5.3 scripts/qa/sail-smoke.sh
#
# Requires a built target/debug/opencode-modded-rust (or QA_BIN).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=ort-qa-lib.sh
source "$HERE/ort-qa-lib.sh"

KEY="${SAIL_RESEARCH_API_KEY:-${SAIL_API_KEY:-}}"
if [ -z "$KEY" ]; then
  echo "sail-smoke: SAIL_RESEARCH_API_KEY/SAIL_API_KEY unset; skipping live smoke." >&2
  exit 0
fi

qa_require_bin
qa_init
export QA_MODEL="${SAIL_MODEL:-sail/zai-org/GLM-5.3}"

start_sail_server() {
  env -i \
    HOME="$HOME" \
    PATH="$PATH" \
    XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
    XDG_DATA_HOME="$XDG_DATA_HOME" \
    XDG_CACHE_HOME="$XDG_CACHE_HOME" \
    XDG_STATE_HOME="$XDG_STATE_HOME" \
    OPENCODE_SERVER_LOG="$QA_SERVER_LOG" \
    SAIL_RESEARCH_API_KEY="$KEY" \
    "$QA_BIN" serve --port "$QA_PORT" --hostname 127.0.0.1 --cwd "$QA_WORKSPACE" \
    > "$QA_SERVER_LOG" 2>&1 &
  QA_SERVER_PID=$!
  local i
  for i in $(seq 1 120); do
    if curl -sf -o /dev/null "${QA_BASE}/session" 2>/dev/null; then
      return 0
    fi
    if ! kill -0 "$QA_SERVER_PID" 2>/dev/null; then
      qa_log "server exited early; log:"
      tail -40 "$QA_SERVER_LOG" >&2 || true
      return 1
    fi
    sleep 0.25
  done
  qa_log "server did not become healthy; log:"
  tail -40 "$QA_SERVER_LOG" >&2 || true
  return 1
}

messages_json() {
  curl -sf "${QA_BASE}/session/${QA_SID}/message" 2>/dev/null || echo '[]'
}

# wait_text_turn <timeout> - a completed, error-free assistant turn has text.
wait_text_turn() {
  local timeout="${1:-300}" i
  for i in $(seq 1 $((timeout * 2))); do
    if messages_json | python3 -c '
import json, sys
ms = json.load(sys.stdin)
for m in ms:
    if m.get("role") != "assistant":
        continue
    if not m.get("completed_at") or m.get("error"):
        continue
    text = "".join(p.get("text", "") or "" for p in m.get("parts", []) if p.get("type") == "text")
    if text.strip():
        sys.exit(0)
sys.exit(1)'; then
      return 0
    fi
    sleep 0.5
  done
  return 1
}

# wait_tool_turn <timeout> - a non-error tool result with content was persisted
# and the run is no longer busy.
wait_tool_turn() {
  local timeout="${1:-300}" i
  for i in $(seq 1 $((timeout * 2))); do
    if messages_json | python3 -c '
import json, sys
ms = json.load(sys.stdin)
for m in ms:
    for p in m.get("parts", []):
        if p.get("type") != "tool_result":
            continue
        tr = p.get("tool_result") or {}
        if tr.get("is_error") is False and (tr.get("content") or "").strip():
            sys.exit(0)
sys.exit(1)'; then
      if qa_wait_idle 15; then
        return 0
      fi
    fi
    sleep 0.5
  done
  return 1
}

echo "sail-smoke: starting isolated server on ${QA_BASE}"
if ! start_sail_server; then
  echo "sail-smoke: FAILED to start server" >&2
  exit 3
fi

qa_new_session
echo "sail-smoke: session=${QA_SID} model=${QA_MODEL}"

# Turn 1: plain text.
echo "sail-smoke: text turn"
qa_prompt "Reply with exactly: OK"
if ! wait_text_turn 300; then
  echo "sail-smoke: FAIL text turn produced no completed reply" >&2
  messages_json | python3 -m json.tool 2>/dev/null | head -80 >&2 || true
  exit 4
fi

# Turn 2: tool-bearing turn.
echo "sail-smoke: tool turn"
qa_prompt "List the files in this workspace using a tool."
if ! wait_tool_turn 300; then
  echo "sail-smoke: FAIL tool turn did not execute a tool" >&2
  messages_json | python3 -m json.tool 2>/dev/null | head -120 >&2 || true
  exit 5
fi

echo "sail-smoke: PASSED (text + tool turn on ${QA_MODEL})"
