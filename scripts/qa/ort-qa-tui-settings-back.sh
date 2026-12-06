#!/usr/bin/env bash
# ort-qa-tui-settings-back.sh - TUI Settings/Provider back-navigation QA check.
#
# Reproduces BUG-085: opening Settings > Provider from a session and pressing
# Esc must return to that session (its transcript visible), not a blank Home
# ("New session"). This drives the real TUI in a tmux pty against the
# deterministic mock provider: it seeds the session with a known assistant
# reply ("QA mock reply."), opens `/provider`, presses Esc, and asserts the
# seeded reply is still on screen and the Settings header is gone.
#
# A regression (Esc -> Home) leaves the blank new-session view, where the
# seeded reply is absent, so this exits non-zero.
#
# Requires: tmux. Usage: scripts/qa/ort-qa-tui-settings-back.sh

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

QA_TMUX="ort-qa-tui-settings-back-$$"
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

if ! qa_start_mock text 0; then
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
qa_log "session=$QA_SID model=$QA_MODEL scenario=text mock=http://127.0.0.1:${QA_MOCK_PORT}/v1"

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

# Seed the session with a deterministic assistant reply and wait for the TUI to
# render it. This is the marker that must survive the Settings round-trip.
qa_prompt "hello"
if ! qa_wait_idle 15; then
  qa_log "FAIL: session did not become idle after the seeded prompt"
  exit 1
fi

seed_seen=""
for _ in $(seq 1 80); do
  pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
  if printf '%s' "$pane" | grep -qi "QA mock reply"; then
    seed_seen=1
    break
  fi
  sleep 0.25
done
if [ -z "$seed_seen" ]; then
  qa_log "FAIL: seeded assistant reply never rendered in the session before opening Settings; pane:"
  tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -25 >&2 || true
  exit 1
fi

echo "--- TUI pane (session, before Settings) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -20 || true
echo ""

# Open Settings > Provider through the normal slash-command path.
tmux send-keys -t "$QA_TMUX" -l "/provider"
sleep 0.5
tmux send-keys -t "$QA_TMUX" Enter

settings_seen=""
for _ in $(seq 1 80); do
  pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
  if printf '%s' "$pane" | grep -qiE "Settings > Provider|Authoritative path|Effective provider"; then
    settings_seen=1
    break
  fi
  sleep 0.25
done
if [ -z "$settings_seen" ]; then
  qa_log "FAIL: /provider did not open Settings > Provider; pane:"
  tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -25 >&2 || true
  exit 1
fi

echo "--- TUI pane (Settings > Provider) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -20 || true
echo ""

# Go back with Esc. BUG-085: this must land on the previous session, not Home.
tmux send-keys -t "$QA_TMUX" Escape

returned=""
for _ in $(seq 1 60); do
  pane="$(tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true)"
  if printf '%s' "$pane" | grep -qi "QA mock reply" \
     && ! printf '%s' "$pane" | grep -qiE "Settings > Provider|Authoritative path|Effective provider"; then
    returned=1
    break
  fi
  sleep 0.25
done

echo "--- TUI pane (after Esc) ---"
tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null | sed '/^$/d' | tail -20 || true
echo ""

if [ -z "$returned" ]; then
  qa_log "FAIL[tui-settings-back]: Esc did not return to the previous session (seeded reply not visible / still on Settings)"
  qa_log "--- server log tail ---"
  tail -20 "$QA_SERVER_LOG" >&2 || true
  echo "ort-qa-tui-settings-back: FAILED" >&2
  exit 1
fi

echo "ort-qa-tui-settings-back: PASSED (Esc returned to the previous session, not a blank Home)"
