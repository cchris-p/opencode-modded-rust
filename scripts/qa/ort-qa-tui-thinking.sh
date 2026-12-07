#!/usr/bin/env bash
# ort-qa-tui-thinking.sh - TUI reasoning-visibility default QA check.
#
# FEAT-089: reasoning/thinking content must be hidden on a fresh launch, and
# `/thinking` must reveal it and persist the change. This drives the real TUI in
# a tmux pty against the deterministic mock reasoning stream on an isolated
# HOME/DB, so no operator state can seed the visibility flag.
#
# Signals:
#   - before any toggle, the rendered pane contains no reasoning content and the
#     isolated kv.json has no true `thinking_visibility`;
#   - after `/thinking`, kv.json stores `thinking_visibility: true`.
#
# The rendered reasoning body itself is covered by the TUI unit tests; the mock
# reasoning stream does not currently drive a renderable reasoning part through
# the live TUI, so this check keys on the isolated state file for the toggle.
#
# Requires: tmux. Usage: scripts/qa/ort-qa-tui-thinking.sh

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

QA_TMUX="ort-qa-tui-thinking-$$"
qa_require_bin
command -v tmux >/dev/null || { qa_log "tmux is required"; exit 2; }
qa_init

qa_stop_services() {
  tmux kill-session -t "$QA_TMUX" 2>/dev/null || true
  local pid
  for pid in "$QA_SERVER_PID" "$QA_MOCK_PID"; do
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  QA_SERVER_PID=""
  QA_MOCK_PID=""
  QA_SID=""
}
trap 'qa_stop_services; qa_cleanup' EXIT

if ! qa_start_mock reasoning_stream 0; then
  qa_log "FAIL: mock did not start"
  exit 1
fi
if ! qa_start_server; then
  qa_log "FAIL: server did not start"
  exit 1
fi
if ! qa_new_session; then
  qa_log "FAIL: could not create session"
  exit 1
fi
qa_log "session=$QA_SID model=$QA_MODEL scenario=reasoning_stream mock=http://127.0.0.1:${QA_MOCK_PORT}/v1"

QA_KV="$XDG_STATE_HOME/opencode/kv.json"

tmux new-session -d -s "$QA_TMUX" -x 140 -y 45 \
  "env -i HOME='$HOME' PATH='$PATH' TERM=xterm-256color \
     XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' \
     XDG_CACHE_HOME='$XDG_CACHE_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' \
     '$QA_BIN' attach '$QA_BASE' -s '$QA_SID' --dir '$QA_WORKSPACE'"

ready=""
for _ in $(seq 1 80); do
  pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
  if printf '%s' "$pane" | grep -qiE "ask anything|interrupt|build"; then
    ready=1
    break
  fi
  sleep 0.25
done
if [ -z "$ready" ]; then
  qa_log "FAIL: TUI did not render in time; pane:"
  tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | tail -30 >&2 || true
  exit 1
fi
sleep 1

qa_prompt "Run the reasoning visibility default check."
if ! qa_wait_busy 15; then
  qa_log "FAIL: session never became busy after prompt"
  exit 1
fi

# Give the TUI time to render the streaming turn, then assert the reasoning text
# is absent while the default is hidden.
sleep 3
pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
echo "--- TUI pane (thinking hidden by default) ---"
printf '%s\n' "$pane" | sed '/^$/d' | tail -20 || true
echo ""

if printf '%s' "$pane" | grep -qiE 'thinking [0-9]+\.\.\.|Thinking \([0-9]+ lines\)'; then
  echo "FAIL[tui-thinking-hidden]: reasoning content rendered before any toggle"
  exit 1
fi
if [ -f "$QA_KV" ] && grep -qE '"thinking_visibility"[[:space:]]*:[[:space:]]*true' "$QA_KV"; then
  echo "FAIL[tui-thinking-hidden]: isolated kv.json already has thinking_visibility=true"
  exit 1
fi

# Toggle reasoning through the normal slash-command path. The deterministic
# client signal is the persisted visibility value.
tmux send-keys -t "$QA_TMUX" -l "/thinking"
sleep 0.5
tmux send-keys -t "$QA_TMUX" Enter

persisted=""
for _ in $(seq 1 40); do
  if [ -f "$QA_KV" ] && grep -qE '"thinking_visibility"[[:space:]]*:[[:space:]]*true' "$QA_KV"; then
    persisted=1
    break
  fi
  sleep 0.25
done
if [ -z "$persisted" ]; then
  echo "FAIL[tui-thinking-hidden]: /thinking did not persist thinking_visibility=true in kv.json"
  tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -25 || true
  exit 1
fi

echo "PASS[tui-thinking-hidden]: reasoning hidden by default; /thinking toggled and persisted the override"
