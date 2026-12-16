#!/usr/bin/env bash
# ort-qa-tui-pause.sh - TUI client-layer pause QA check.
#
# The server-side suspend contract is covered by ort-qa-pause.sh. This check
# covers the client layer the server test cannot: it attaches the real TUI to a
# live server running the deterministic mock provider, triggers a `question` or
# permission ask, confirms the request is actually presented in the pane, and
# asserts NO further provider step happens while the prompt is unanswered. It
# then answers through the API and asserts the run resumes.
#
# Usage: scripts/qa/ort-qa-tui-pause.sh question|permission|child
#
# Requires: tmux.

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

MODE="${1:-question}"
case "$MODE" in
  question)   SCENARIO="question_call";   PANE_RE='Proceed with the QA|QA confirm|question' ;;
  permission) SCENARIO="permission_call"; PANE_RE='Permission Request|\\[y\\] Allow|hostname' ;;
  child)      SCENARIO="child_permission_call"; PANE_RE='Permission Request|\\[y\\] Allow|hostname' ;;
  *)
    echo "usage: $0 question|permission|child" >&2
    exit 2
    ;;
esac

QA_TMUX="ort-qa-tui-pause-$$"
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

if ! qa_start_mock "$SCENARIO" 0; then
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
qa_log "session=$QA_SID model=$QA_MODEL scenario=$SCENARIO base=$QA_BASE"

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

qa_prompt "Run the $SCENARIO TUI pause check."
if ! qa_wait_busy 12; then
  qa_log "FAIL: session never became busy after prompt"
  exit 1
fi

if [ "$MODE" = "question" ]; then
  PENDING_ID="$(qa_wait_question_pending 20)" || {
    qa_log "no pending question appeared"
    exit 1
  }
elif [ "$MODE" = "child" ]; then
  PENDING_ID="$(qa_wait_session_permission_pending "$QA_SID" 20)" || {
    qa_log "no pending child permission appeared on the parent route"
    exit 1
  }
else
  PENDING_ID="$(qa_wait_permission_pending "$QA_SID" 20)" || {
    qa_log "no pending permission appeared"
    exit 1
  }
fi

# Wait for the TUI to actually render the prompt (it polls on a timer).
seen=""
for _ in $(seq 1 80); do
  pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
  if printf '%s' "$pane" | grep -qiE "$PANE_RE"; then
    seen=1
    break
  fi
  sleep 0.25
done

echo "--- TUI pane (prompt pending) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -20 || true
echo ""
if [ -z "$seen" ]; then
  qa_log "FAIL[tui-$MODE-pause]: $MODE request was created but never rendered in the TUI"
  echo "ort-qa-tui-pause: FAILED" >&2
  exit 1
fi

opens_before="$(qa_mock_conversation_open_count)"
qa_log "pending $MODE id=$PENDING_ID conversation_opens=$opens_before; watching 4s"
sleep 4
opens_after="$(qa_mock_conversation_open_count)"

if [ "$opens_before" != "$opens_after" ]; then
  echo "FAIL[tui-$MODE-pause]: runtime issued another model step while $MODE was on screen ($opens_before -> $opens_after)"
  echo "--- TUI pane (after continuation) ---"
  tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -20 || true
  exit 1
fi

if [ "$MODE" = "question" ]; then
  qa_reply_question "$PENDING_ID"
else
  qa_reply_permission "$PENDING_ID" reject
fi

resumed=0
for _ in $(seq 1 150); do
  if [ "$(qa_mock_conversation_open_count)" -gt "$opens_before" ]; then
    resumed=1
    break
  fi
  sleep 0.1
done
if [ "$resumed" != "1" ]; then
  echo "FAIL[tui-$MODE-pause]: run did not resume after the $MODE was answered"
  exit 1
fi

echo "--- TUI pane (after answer) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -12 || true
echo "PASS[tui-$MODE-pause]: TUI showed the $MODE prompt, the run stayed parked, and it resumed after the answer"
