#!/usr/bin/env bash
# ort-qa-tui-interrupt.sh - TUI client-layer interrupt QA check.
#
# The server-side abort path is covered by ort-qa-interrupt.sh. This check covers
# the path that the server test cannot: the real TUI keypress -> HTTP abort
# client path. It attaches the actual TUI binary to a live server running the
# deterministic mock provider, sends the interrupt gesture (`Esc` `Esc`), and
# asserts the mock observed the provider connection close.
#
# This is the check that reproduces/localizes BUG-057 ("Esc does not stop a
# thinking turn"): if the TUI fails to issue the abort, the mock connection stays
# open and this script exits non-zero.
#
# Optional mode `queue` queues a second prompt while the first is streaming and
# asserts Esc Esc stops the session completely without starting the queued turn
# (BUG-057).
#
# Requires: tmux. Usage: scripts/qa/ort-qa-tui-interrupt.sh [queue]

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

MODE="${1:-single}"
QA_TMUX="ort-qa-tui-$$"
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

# Quiet phase long enough to cover TUI startup + gesture; the tail then streams
# forever, so a missed abort leaves the connection open and is detectable.
scenario="${QA_TUI_SCENARIO:-reasoning_quiet}"
if ! qa_start_mock "$scenario" 20; then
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
qa_log "session=$QA_SID model=$QA_MODEL scenario=$scenario mock=http://127.0.0.1:${QA_MOCK_PORT}/v1"

tmux new-session -d -s "$QA_TMUX" -x 140 -y 45 \
  "env -i HOME='$HOME' PATH='$PATH' TERM=xterm-256color \
     XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' \
     XDG_CACHE_HOME='$XDG_CACHE_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' \
     '$QA_BIN' attach '$QA_BASE' -s '$QA_SID' --dir '$QA_WORKSPACE'"

# Wait for the TUI to render the prompt/status area.
ready=""
for _ in $(seq 1 80); do
  pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
  if printf '%s' "$pane" | grep -qiE "interrupt|ask|/ |esc|session|model"; then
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

echo "--- TUI pane (before prompt) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | head -25 || true
echo ""

mark="$(qa_mock_mark)"
qa_prompt "Think very carefully for a long time before answering."
if ! qa_wait_busy 12; then
  qa_log "FAIL: session never became busy after prompt"
  exit 1
fi

if ! qa_wait_conversation_open 12; then
  qa_log "FAIL: first provider conversation never opened"
  exit 1
fi

queued_opens=""
if [ "$MODE" = "queue" ]; then
  qa_prompt "Queued follow-up that must NOT run after stop."
  sleep 0.5
  if [ "$(qa_status_field status)" != "queued" ]; then
    qa_log "FAIL: expected queued status after second prompt, got '$(qa_status_field status)'"
    exit 1
  fi
  queued_opens="$(qa_mock_conversation_open_count)"
  qa_log "queued follow-up present; conversation_opens=$queued_opens"
fi

# The interrupt gesture: Esc arms the confirmation, a second Esc within the
# confirmation window issues the abort. Mirror a real user's two presses.
presses="${QA_ESC_PRESSES:-2}"
delay_ms="${QA_ESC_DELAY_MS:-300}"
qa_log "sending Esc x${presses} (inter-press ${delay_ms}ms) to the TUI"
for i in $(seq 1 "$presses"); do
  tmux send-keys -t "$QA_TMUX" Escape
  if [ "$i" -lt "$presses" ]; then
    python3 -c "import time; time.sleep(${delay_ms}/1000.0)"
    if [ "$i" -eq 1 ] && [ -n "${QA_CAPTURE_CONFIRM:-}" ]; then
      echo "--- TUI pane (after first Esc) ---"
      tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -8 || true
      echo ""
    fi
  fi
done

fail=""
if ! qa_wait_idle 10; then
  fail="session did not return to idle after Esc Esc"
elif ! qa_has_terminal_record; then
  fail="no durable terminal record after Esc Esc"
elif ! qa_mock_wait_close "$mark" 8; then
  fail="provider connection stayed open after Esc Esc (TUI never stopped generation)"
fi

echo ""
echo "--- TUI pane (tail) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | tail -20 || true
echo ""

if [ -z "$fail" ] && [ "$MODE" = "queue" ]; then
  sleep 2
  after_opens="$(qa_mock_conversation_open_count)"
  if [ "$after_opens" != "$queued_opens" ]; then
    fail="queued follow-up started another provider step after Esc Esc ($queued_opens -> $after_opens)"
  fi
fi
if [ -z "$fail" ] && [ "$MODE" = "queue" ]; then
  if ! python3 - "$(curl -sf "${QA_BASE}/session/${QA_SID}/message")" <<'INNERPY'
import json, sys
messages = json.loads(sys.argv[1])
users = [m for m in messages if m.get("role") == "user"]
assistants = [m for m in messages if m.get("role") == "assistant"]
if len(users) != 1 or len(assistants) != 1:
    raise SystemExit(f"expected 1 user + 1 aborted assistant after stop, got {len(users)} users, {len(assistants)} assistants")
if assistants[-1].get("finish") != "aborted":
    raise SystemExit(f"expected aborted turn, got {assistants[-1].get('finish')!r}")
INNERPY
  then
    fail="queued prompt or extra assistant turn survived Esc Esc"
  fi
fi

if [ -n "$fail" ]; then
  qa_log "FAIL[tui-interrupt]: $fail"
  qa_log "--- server log tail ---"
  tail -30 "$QA_SERVER_LOG" >&2 || true
  qa_log "--- mock log ---"
  tail -20 "$QA_MOCK_LOG" >&2 || true
  echo "ort-qa-tui-interrupt: FAILED" >&2
  exit 1
fi

if [ "$MODE" = "queue" ]; then
  echo "ort-qa-tui-interrupt: PASSED (Esc Esc stopped the active turn and cleared the queued follow-up via the TUI)"
else
  echo "ort-qa-tui-interrupt: PASSED (Esc Esc stopped generation via the TUI)"
fi
