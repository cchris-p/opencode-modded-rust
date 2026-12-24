#!/usr/bin/env bash
# ort-qa-lib.sh - shared helpers for the ORT self-QA suite.
#
# Sourced by scripts/qa/ort-qa-*.sh. Provides an isolated runtime (never the
# operator's DB or config), a deterministic model-agnostic mock provider, a
# freshly built server, and HTTP helpers to drive and inspect a session.
#
# Requires: bash, curl, python3, and a built target/debug/opencode-modded-rust.
#
# Design rule: every check must assert a deterministic signal (status field,
# persisted terminal record, or a mock connection-close event), never "eyeball
# the TUI".

set -euo pipefail

QA_REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
QA_BIN="${QA_BIN:-$QA_REPO/target/debug/opencode-modded-rust}"
QA_DIR=""
QA_SERVER_PID=""
QA_MOCK_PID=""
QA_SID=""
QA_MODEL="${QA_MODEL:-mock/mock-model}"

qa_log() { printf '%s\n' "$*" >&2; }
qa_fail() { printf 'FAIL: %s\n' "$*" >&2; return 1; }

qa_require_bin() {
  if [ ! -x "$QA_BIN" ]; then
    qa_log "missing binary $QA_BIN - run: cargo build -p opencode-cli (or ort-build)"
    exit 2
  fi
}

# qa_init - create an isolated HOME/XDG tree and install cleanup traps.
qa_init() {
  QA_DIR="$(mktemp -d "${TMPDIR:-/tmp}/ort-qa.XXXXXX")"
  export HOME="$QA_DIR/home"
  export XDG_CONFIG_HOME="$HOME/.config"
  export XDG_DATA_HOME="$HOME/.local/share"
  export XDG_CACHE_HOME="$HOME/.cache"
  export XDG_STATE_HOME="$HOME/.local/state"
  mkdir -p "$XDG_CONFIG_HOME/opencode" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
  # BUG-131: the product opens only the pre-provisioned canonical ORT database
  # and fails loudly when it is missing. Provision an empty store inside the
  # isolated HOME so the QA server starts without touching the operator's DB.
  case "$(uname -s)" in
    Darwin) QA_DB_DIR="$HOME/Library/Application Support/opencode-ort" ;;
    *)      QA_DB_DIR="$HOME/.local/share/opencode-ort" ;;
  esac
  mkdir -p "$QA_DB_DIR"
  : > "$QA_DB_DIR/opencode.db"
  QA_WORKSPACE="$QA_DIR/workspace"
  mkdir -p "$QA_WORKSPACE"
  QA_SERVER_LOG="$QA_DIR/server.log"
  QA_MOCK_LOG="$QA_DIR/mock.jsonl"
  QA_PORT="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"
  QA_BASE="http://127.0.0.1:${QA_PORT}"
  trap qa_cleanup EXIT
}

qa_cleanup() {
  local pid
  for pid in "$QA_SERVER_PID" "$QA_MOCK_PID"; do
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  QA_SERVER_PID=""
  QA_MOCK_PID=""
  if [ -n "${QA_KEEP:-}" ]; then
    qa_log "kept QA dir: $QA_DIR"
  elif [ -n "$QA_DIR" ]; then
    rm -rf "$QA_DIR"
  fi
}

# qa_write_config <base_url> - point a custom OpenAI-compatible provider at the
# mock. Declares model limits (ORT refuses models without them, BUG-076) and
# sets it as the default model so prompt_async resolves it.
qa_write_config() {
  local base_url="$1"
  mkdir -p "$XDG_CONFIG_HOME/opencode"
  cat > "$XDG_CONFIG_HOME/opencode/opencode.json" <<JSON
{
  "model": "$QA_MODEL",
  "provider": {
    "mock": {
      "name": "QA Mock",
      "npm": "@ai-sdk/openai-compatible",
      "api_key": "qa-mock-key",
      "base_url": "$base_url",
      "models": {
        "mock-model": {
          "name": "QA Mock Model",
          "limit": { "context": 131072, "output": 8192 }
        }
      }
    }
  }
}
JSON
  # macOS `dirs::config_dir()` ignores XDG_CONFIG_HOME, so mirror the isolated
  # global config where the server actually looks on that platform.
  if [ "$(uname -s)" = "Darwin" ]; then
    local mac_dir="$HOME/Library/Application Support/opencode"
    mkdir -p "$mac_dir"
    cp "$XDG_CONFIG_HOME/opencode/opencode.json" "$mac_dir/opencode.json"
  fi
}

# qa_start_mock <scenario> [quiet_secs] - start the mock provider, set QA_MOCK_PORT.
qa_start_mock() {
  local scenario="$1"
  local quiet="${2:-30}"
  MOCK_LOG="$QA_MOCK_LOG" MOCK_SCENARIO="$scenario" MOCK_QUIET_SECS="$quiet" \
    python3 "$QA_REPO/scripts/qa/mock-openai-server.py" > "$QA_DIR/mock.out" 2> "$QA_DIR/mock.stderr" &
  QA_MOCK_PID=$!
  local i
  for i in $(seq 1 100); do
    if grep -q '^MOCK_PORT=' "$QA_DIR/mock.out" 2>/dev/null; then
      QA_MOCK_PORT="$(sed -n 's/^MOCK_PORT=//p' "$QA_DIR/mock.out" | head -1)"
      break
    fi
    sleep 0.05
  done
  if [ -z "${QA_MOCK_PORT:-}" ]; then
    qa_log "mock provider failed to start"
    return 1
  fi
  qa_write_config "http://127.0.0.1:${QA_MOCK_PORT}/v1"
}

# qa_start_server - start the product server against the isolated HOME.
#
# Runs with a scrubbed environment (`env -i` plus an explicit whitelist) so the
# operator's fleet settings (OPENCODE_*, OLLAMA_REMOTE_*, model pins) cannot leak
# in and override the QA mock provider. Only HOME/XDG/PATH and the server log
# pass through.
qa_start_server() {
  env -i \
    HOME="$HOME" \
    PATH="$PATH" \
    XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
    XDG_DATA_HOME="$XDG_DATA_HOME" \
    XDG_CACHE_HOME="$XDG_CACHE_HOME" \
    XDG_STATE_HOME="$XDG_STATE_HOME" \
    OPENCODE_SERVER_LOG="$QA_SERVER_LOG" \
    "$QA_BIN" serve --port "$QA_PORT" --hostname 127.0.0.1 --cwd "$QA_WORKSPACE" > "$QA_SERVER_LOG" 2>&1 &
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

qa_new_session() {
  QA_SID="$(curl -sf -X POST "${QA_BASE}/session" -H 'Content-Type: application/json' \
    -d "{\"directory\":\"$QA_WORKSPACE\"}" | python3 -c 'import json,sys;print(json.load(sys.stdin)["id"])')"
  [ -n "$QA_SID" ]
}

# qa_prompt <text> - enqueue a prompt pinned to the mock model.
#
# Uses the sync `/prompt` route (not `prompt_async`) because `/prompt` honors an
# explicit request `model`, while `prompt_async` resolves only the configured
# default. Pinning the model keeps the check independent of the product default.
qa_prompt() {
  local text="$1"
  curl -sf -X POST "${QA_BASE}/session/${QA_SID}/prompt" \
    -H 'Content-Type: application/json' \
    -d "$(python3 -c 'import json,sys;print(json.dumps({"message":sys.argv[1],"model":sys.argv[2]}))' "$text" "$QA_MODEL")" \
    -o /dev/null
}

# qa_status_field <field> - print a field from this session's status entry.
qa_status_field() {
  local field="$1"
  curl -sf "${QA_BASE}/session/status" | python3 -c '
import json,sys
m=json.load(sys.stdin)
s=m.get(sys.argv[1], {})
v=s.get(sys.argv[2], "")
print("true" if v is True else "false" if v is False else v)
' "$QA_SID" "$field" 2>/dev/null || true
}

# qa_wait_busy [timeout] - wait until the session reports busy.
qa_wait_busy() {
  local timeout="${1:-10}" i
  for i in $(seq 1 $((timeout * 10))); do
    [ "$(qa_status_field busy)" = "true" ] && return 0
    sleep 0.1
  done
  return 1
}

# qa_wait_idle [timeout] - wait until the session reports not busy.
qa_wait_idle() {
  local timeout="${1:-10}" i
  for i in $(seq 1 $((timeout * 10))); do
    [ "$(qa_status_field busy)" = "false" ] && return 0
    sleep 0.1
  done
  return 1
}

qa_abort() {
  curl -sf -X POST "${QA_BASE}/session/${QA_SID}/abort" -o /dev/null
}

# qa_content_len - total chars across all assistant text/reasoning parts.
qa_content_len() {
  curl -sf "${QA_BASE}/session/${QA_SID}/message" | python3 -c '
import json,sys
ms=json.load(sys.stdin)
n=0
for m in ms:
    if m.get("role")!="assistant": continue
    for p in m.get("parts",[]):
        n += len(p.get("text","") or "")
print(n)
' 2>/dev/null || echo 0
}

# qa_has_terminal_record - nonzero if the last assistant message carries an
# abort/terminal record.
qa_has_terminal_record() {
  curl -sf "${QA_BASE}/session/${QA_SID}/message" | python3 -c '
import json,sys
ms=json.load(sys.stdin)
asst=[m for m in ms if m.get("role")=="assistant"]
if not asst: sys.exit(1)
m=asst[-1]
meta=m.get("metadata") or {}
error=meta.get("error")
finish=meta.get("finish_reason")
completed=m.get("completed_at") or m.get("completed")
ok = bool(error) or bool(finish) or bool(completed)
sys.exit(0 if ok else 1)
' 2>/dev/null
}

# qa_mock_wait_close <since_epoch> [timeout] - success if the mock logged a
# client_disconnect (or finish) for a request at/after since_epoch.
qa_mock_wait_close() {
  local since="$1" timeout="${2:-5}" i
  for i in $(seq 1 $((timeout * 10))); do
    if python3 - "$QA_MOCK_LOG" "$since" <<'PY' 2>/dev/null
import json,sys
path, since = sys.argv[1], float(sys.argv[2])
try:
    lines = open(path).read().splitlines()
except FileNotFoundError:
    sys.exit(1)
for line in lines:
    try:
        r = json.loads(line)
    except Exception:
        continue
    if r.get("event") == "closed" and float(r.get("ts", 0)) >= since:
        sys.exit(0)
sys.exit(1)
PY
    then
      return 0
    fi
    sleep 0.1
  done
  return 1
}

qa_mock_mark() { python3 -c 'import time;print(time.time())'; }

# qa_mock_closed_count - number of closed events (all requests)
qa_mock_closed_count() {
  python3 - "$QA_MOCK_LOG" <<'PY' 2>/dev/null || echo 0
import json,sys
try:
    lines=open(sys.argv[1]).read().splitlines()
except FileNotFoundError:
    print(0); sys.exit(0)
print(sum(1 for l in lines if '"event": "closed"' in l or '"event":"closed"' in l))
PY
}

# qa_mock_wait_open <since_epoch> [timeout] - success if the mock logged an
# open request at/after since_epoch.
qa_mock_wait_open() {
  local since="$1" timeout="${2:-5}" i
  for i in $(seq 1 $((timeout * 10))); do
    if python3 - "$QA_MOCK_LOG" "$since" <<'PY' 2>/dev/null
import json,sys
path, since = sys.argv[1], float(sys.argv[2])
try:
    lines = open(path).read().splitlines()
except FileNotFoundError:
    sys.exit(1)
for line in lines:
    try:
        r = json.loads(line)
    except Exception:
        continue
    if r.get("event") == "open" and float(r.get("ts", 0)) >= since:
        sys.exit(0)
sys.exit(1)
PY
    then
      return 0
    fi
    sleep 0.1
  done
  return 1
}

# qa_mock_conversation_open_count - number of provider steps the runtime issued
# with the tool catalogue (real agent model steps, not title/summary calls).
qa_mock_conversation_open_count() {
  python3 - "$QA_MOCK_LOG" <<'PY' 2>/dev/null || echo 0
import json,sys
try:
    lines=open(sys.argv[1]).read().splitlines()
except FileNotFoundError:
    print(0); sys.exit(0)
n=0
for l in lines:
    try: r=json.loads(l)
    except Exception: continue
    if r.get("event")=="open" and r.get("conversation"):
        n+=1
print(n)
PY
}

# qa_wait_conversation_open [timeout] - wait until the mock logged at least one
# conversation step (a request carrying the tool catalogue).
qa_wait_conversation_open() {
  local timeout="${1:-12}" i
  for i in $(seq 1 $((timeout * 10))); do
    if [ "$(qa_mock_conversation_open_count)" -ge 1 ]; then
      return 0
    fi
    sleep 0.1
  done
  return 1
}

# qa_assistant_signature - stable fingerprint of persisted assistant content and
# parts. Growth while a prompt is pending means the run continued. (In-progress
# steps may not persist until the run ends, so the mock open count is the
# authoritative continuation signal; this is a secondary check.)
qa_assistant_signature() {
  curl -sf "${QA_BASE}/session/${QA_SID}/message" | python3 -c '
import json,sys
ms=json.load(sys.stdin)
n=0; parts=0; kinds=[]
for m in ms:
    if m.get("role")!="assistant": continue
    n+=1
    for p in m.get("parts",[]):
        parts+=1
        kinds.append(str(p.get("type") or ("text" if p.get("text") else "?")))
print("%d|%d|%s" % (n,parts,",".join(kinds)))
' 2>/dev/null || echo "err"
}

# qa_wait_question_pending [timeout] - print the first pending question id.
qa_wait_question_pending() {
  local timeout="${1:-15}" i qid
  for i in $(seq 1 $((timeout * 10))); do
    qid=$(curl -sf "${QA_BASE}/session/${QA_SID}/question" | python3 -c 'import json,sys
q=json.load(sys.stdin)
print(q[0]["id"] if q else "")' 2>/dev/null || true)
    if [ -n "$qid" ]; then printf '%s' "$qid"; return 0; fi
    sleep 0.1
  done
  return 1
}

# qa_wait_permission_pending <session_id> [timeout] - print first pending id.
qa_wait_permission_pending() {
  local sid="$1" timeout="${2:-15}" i pid
  for i in $(seq 1 $((timeout * 10))); do
    pid=$(curl -sf "${QA_BASE}/permission" | python3 -c 'import json,sys
sid=sys.argv[1]
p=[r for r in json.load(sys.stdin) if r.get("session_id")==sid]
print(p[0]["id"] if p else "")' "$sid" 2>/dev/null || true)
    if [ -n "$pid" ]; then printf '%s' "$pid"; return 0; fi
    sleep 0.1
  done
  return 1
}

# qa_wait_session_permission_pending <session_id> [timeout] - print first
# pending permission id visible on the session-scoped (descendant-inclusive)
# permission route.
qa_wait_session_permission_pending() {
  local sid="$1" timeout="${2:-15}" i pid
  for i in $(seq 1 $((timeout * 10))); do
    pid=$(curl -sf "${QA_BASE}/session/${sid}/permission" | python3 -c 'import json,sys
p=json.load(sys.stdin)
print(p[0]["id"] if p else "")' 2>/dev/null || true)
    if [ -n "$pid" ]; then printf '%s' "$pid"; return 0; fi
    sleep 0.1
  done
  return 1
}

# qa_pending_permission_session <session_id> - print the session id that owns
# the first permission visible on the session-scoped route.
qa_pending_permission_session() {
  local sid="$1"
  curl -sf "${QA_BASE}/session/${sid}/permission" | python3 -c 'import json,sys
p=json.load(sys.stdin)
print(p[0]["session_id"] if p else "")' 2>/dev/null || true
}

qa_reply_question() {
  local id="$1"
  curl -sf -X POST "${QA_BASE}/session/${QA_SID}/question/${id}/reply" \
    -H 'Content-Type: application/json' -d '{"answers":[["Proceed"]]}' -o /dev/null
}

qa_reply_permission() {
  local id="$1" reply="${2:-reject}"
  curl -sf -X POST "${QA_BASE}/permission/${id}/reply" \
    -H 'Content-Type: application/json' -d "{\"reply\":\"$reply\"}" -o /dev/null
}
