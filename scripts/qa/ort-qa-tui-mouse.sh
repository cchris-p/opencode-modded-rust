#!/usr/bin/env bash
# ort-qa-tui-mouse.sh - TUI mouse-interaction QA check (QA-005).
#
# Drives the real TUI over a tmux pty with raw SGR mouse events and asserts the
# full Message Actions -> Fork flow on a long, scrolled session. This exists
# because FEAT-095 merged with a broken mouse path (BUG-106: clicks resolved the
# wrong line on scrolled chats; BUG-107: dialogs closed on any click and were not
# mouse-operable) that unit tests did not catch.
#
# Flow:
#   1. seed a long session (many completed turns) so the transcript scrolls;
#   2. attach the TUI, `/bottom` to the newest content;
#   3. click a visible assistant response -> assert Message Actions offers Copy
#      only (no Fork on agent responses/thinking/tool calls); close it;
#   5. click a visible earlier user message -> assert Message Actions is visible
#      with Copy/Fork;
#   6. click Fork -> assert Fork Session dialog;
#   7. click that message's entry -> assert a new (fork #N) session is created,
#      the source is retained, and the active view switched (the forked prompt is
#      prefilled with the selected message while the fork itself excludes it).
#
# Requires: tmux, python3, curl, and a built binary (QA_BIN / ort-build).
# Usage: scripts/qa/ort-qa-tui-mouse.sh

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/ort-qa-lib.sh"

QA_TMUX="ort-qa-tui-mouse-$$"
SEED_TURNS="${QA_MOUSE_SEED_TURNS:-24}"
QA_MOUSE_TIMEOUT="${QA_MOUSE_TIMEOUT:-20}"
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

# capture_pane - current visible pane text.
capture_pane() { tmux capture-pane -p -t "$QA_TMUX" 2>/dev/null || true; }

# pane_row_col <needle> [same-line-filter] - print "<row> <col>" (1-based) of the
# first line containing `needle` (and `filter`, when given), or nothing.
pane_row_col() {
  capture_pane | python3 -c '
import sys
needle, filt = sys.argv[1], sys.argv[2]
for i, line in enumerate(sys.stdin.read().splitlines(), start=1):
    if needle in line and (not filt or filt in line):
        print(i, line.index(needle) + 1)
        break
' "$1" "${2:-}"
}

# pane_wait_for <needle> [timeout] - success once the pane contains `needle`.
pane_wait_for() {
  local needle="$1" timeout="${2:-$QA_MOUSE_TIMEOUT}" i
  for i in $(seq 1 $((timeout * 5))); do
    if capture_pane | grep -qF -- "$needle"; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

# pane_wait_for_gone <needle> [timeout] - success once the pane no longer
# contains `needle`.
pane_wait_for_gone() {
  local needle="$1" timeout="${2:-$QA_MOUSE_TIMEOUT}" i
  for i in $(seq 1 $((timeout * 5))); do
    if ! capture_pane | grep -qF -- "$needle"; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

# mouse_click <col> <row> - inject an SGR left press+release at 1-based coords.
mouse_click() {
  local col="$1" row="$2" press release
  press=$(python3 -c 'import sys;c,r=sys.argv[1],sys.argv[2];print(" ".join("%02x"%b for b in ("\x1b[<0;%s;%sM"%(c,r)).encode()))' "$col" "$row")
  release=$(python3 -c 'import sys;c,r=sys.argv[1],sys.argv[2];print(" ".join("%02x"%b for b in ("\x1b[<0;%s;%sm"%(c,r)).encode()))' "$col" "$row")
  # shellcheck disable=SC2086
  tmux send-keys -t "$QA_TMUX" -H $press
  python3 -c 'import time;time.sleep(0.05)'
  # shellcheck disable=SC2086
  tmux send-keys -t "$QA_TMUX" -H $release
}

fail() {
  qa_log "FAIL[tui-mouse]: $*"
  echo "--- TUI pane (head) ---" >&2
  capture_pane | sed '/^$/d' | head -25 >&2 || true
  echo "--- TUI pane (tail) ---" >&2
  capture_pane | sed '/^$/d' | tail -40 >&2 || true
  echo "--- server log tail ---" >&2
  tail -30 "$QA_SERVER_LOG" >&2 || true
  echo "ort-qa-tui-mouse: FAILED" >&2
  exit 1
}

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

# Seed a long session. Each prompt is long enough to wrap a couple of lines so
# the transcript is comfortably taller than the viewport; marker text is unique
# per turn so the mouse target is unambiguous.
for i in $(seq 1 "$SEED_TURNS"); do
  marker=$(printf 'SEED-%04d' "$i")
  qa_prompt "$marker lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua." \
    || qa_log "warn: seed prompt $i failed"
done
qa_log "seeded $SEED_TURNS turns"

tmux new-session -d -s "$QA_TMUX" -x 140 -y 45 \
  "env -i HOME='$HOME' PATH='$PATH' TERM=xterm-256color \
     XDG_CONFIG_HOME='$XDG_CONFIG_HOME' XDG_DATA_HOME='$XDG_DATA_HOME' \
     XDG_CACHE_HOME='$XDG_CACHE_HOME' XDG_STATE_HOME='$XDG_STATE_HOME' \
     '$QA_BIN' attach '$QA_BASE' -s '$QA_SID' --dir '$QA_WORKSPACE'"

ready=""
for _ in $(seq 1 80); do
  pane="$(capture_pane)"
  if printf '%s' "$pane" | grep -qiE "ask anything|interrupt|/ |session|model"; then
    ready=1
    break
  fi
  sleep 0.25
done
[ -n "$ready" ] || fail "TUI did not render in time"
sleep 1

# Scroll to the newest content through the normal slash-command path.
tmux send-keys -t "$QA_TMUX" -l "/bottom"
sleep 0.3
tmux send-keys -t "$QA_TMUX" Enter
sleep 1

pane="$(capture_pane)"
last_marker=$(printf 'SEED-%04d' "$SEED_TURNS")
if ! printf '%s' "$pane" | grep -qF -- "$last_marker"; then
  fail "newest message $last_marker not visible after /bottom"
fi
if printf '%s' "$pane" | grep -qF -- "SEED-0001"; then
  fail "oldest message still visible; the session did not scroll (BUG-106 needs a scrolled window)"
fi

# Click a visible assistant response: Message Actions must offer Copy but must
# not offer Fork on agent responses, thinking, or tool calls.
read -r reply_row reply_col < <(
  capture_pane | python3 -c '
import sys
rows = [
    (i, line.index("QA mock reply.") + 1)
    for i, line in enumerate(sys.stdin.read().splitlines(), start=1)
    if "QA mock reply." in line
]
if rows:
    row, col = rows[-1]
    print(row, col)
'
) || true
if [ -z "${reply_row:-}" ]; then
  fail "could not find a visible assistant reply to click"
fi
qa_log "clicking assistant reply at row=$reply_row col=$reply_col"
mouse_click "$reply_col" "$reply_row"
pane_wait_for "Message Actions" || fail "Message Actions did not open on an assistant response click"
capture_pane | grep -qF -- "Copy" || fail "Copy is missing from assistant Message Actions"
if capture_pane | grep -qF -- "create a new session" || capture_pane | grep -qF -- "Fork"; then
  fail "Fork must not be shown for assistant responses, thinking, or tool calls"
fi
tmux send-keys -t "$QA_TMUX" Escape
pane_wait_for_gone "Message Actions" || fail "Esc did not close assistant Message Actions"

# Pick the second-newest visible user marker: an earlier, on-screen message that
# still exercises the non-zero window offset. Its fork entry is near the top of
# the dialog (newest-first), so it is on-screen without list scrolling.
read -r target_row target_col target_marker < <(
  capture_pane | python3 -c '
import re, sys
seen = []
for i, line in enumerate(sys.stdin.read().splitlines(), start=1):
    m = re.search(r"SEED-\d{4}", line)
    if m:
        idx = int(m.group(0).split("-")[1])
        seen.append((idx, i, m.start() + 1, m.group(0)))
if len(seen) < 2:
    sys.exit(1)
# Second-newest visible marker.
seen.sort(key=lambda t: t[0])
idx, row, col, marker = seen[-2]
print(row, col, marker)
'
) || true
if [ -z "${target_marker:-}" ]; then
  fail "could not find a visible earlier user message to click"
fi
qa_log "clicking message $target_marker at row=$target_row col=$target_col"

mouse_click "$target_col" "$target_row"
pane_wait_for "Message Actions" || fail "Message Actions did not open on a scrolled message click (BUG-106)"
for label in "Copy" "Fork" "create a new session"; do
  capture_pane | grep -qF -- "$label" || fail "Message Actions is missing '$label'"
done

# Click the Fork row inside the message-actions dialog.
read -r fork_row fork_col < <(pane_row_col "create a new session") || true
[ -n "${fork_row:-}" ] || fail "could not locate the Fork row"
qa_log "clicking Fork at row=$fork_row col=$fork_col"
mouse_click "$fork_col" "$fork_row"
pane_wait_for "Fork Session" || fail "Fork Session dialog did not open on a Fork click (BUG-107)"

# Click the selected message's entry (preview carries the unique marker).
read -r entry_row entry_col < <(pane_row_col "$target_marker" "[U]") || true
[ -n "${entry_row:-}" ] || fail "could not locate fork entry for $target_marker"
qa_log "clicking fork entry $target_marker at row=$entry_row col=$entry_col"
mouse_click "$entry_col" "$entry_row"

# The fork POST + route switch is asynchronous; poll the session list.
new_sid=""
for _ in $(seq 1 $((QA_MOUSE_TIMEOUT * 5))); do
  new_sid=$(python3 - "$QA_BASE" "$QA_SID" <<'PY' 2>/dev/null || true
import json, sys, urllib.request
base, sid = sys.argv[1], sys.argv[2]
data = json.load(urllib.request.urlopen(base + "/session"))
new = [s for s in data if s.get("id") != sid]
if len(new) == 1:
    print(new[0]["id"])
PY
)
  [ -n "$new_sid" ] && break
  sleep 0.2
done
[ -n "$new_sid" ] || fail "no new session was created by the fork click (fork did nothing)"

python3 - "$QA_BASE" "$QA_SID" "$new_sid" "$target_marker" <<'PY' || exit 1
import json, re, sys, urllib.request
base, source, new, marker = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
data = json.load(urllib.request.urlopen(base + "/session"))
ids = {s.get("id") for s in data}
if source not in ids:
    print("FAIL[tui-mouse]: source session is gone after fork", file=sys.stderr)
    sys.exit(1)
match = [s for s in data if s.get("id") == new]
if not match:
    print("FAIL[tui-mouse]: new fork session not present", file=sys.stderr)
    sys.exit(1)
title = match[0].get("title") or ""
if not re.search(r"\(fork #\d+\)$", title):
    print("FAIL[tui-mouse]: new session title does not end (fork #N): %r" % title, file=sys.stderr)
    sys.exit(1)
parent = match[0].get("parentID") or match[0].get("parent_id")
if parent and parent != source:
    print("FAIL[tui-mouse]: fork parent is %r, expected %r" % (parent, source), file=sys.stderr)
    sys.exit(1)
msgs = json.load(urllib.request.urlopen(base + "/session/%s/message" % new))
if not msgs:
    print("FAIL[tui-mouse]: forked session has no copied messages", file=sys.stderr)
    sys.exit(1)
def message_text(m):
    return "\n".join((p.get("text") or "") for p in (m.get("parts") or []))

if any(marker in message_text(m) for m in msgs):
    print("FAIL[tui-mouse]: fork boundary included the selected message", file=sys.stderr)
    sys.exit(1)
if not any("SEED-0001" in message_text(m) for m in msgs):
    print("FAIL[tui-mouse]: fork did not carry earlier source history", file=sys.stderr)
    sys.exit(1)
print("fork session=%s title=%r" % (new, title))
PY

# The active view switched: the forked transcript excludes the selected message,
# so the marker can only be on screen as the prefilled prompt.
pane_wait_for "$target_marker" || fail "active view did not switch to the fork (prompt was not prefilled with $target_marker)"

echo "--- TUI pane (after fork) ---"
capture_pane | sed '/^$/d' | tail -12 || true
echo ""

# BUG-123 durability QA: both source and fork must reload from SQLite with
# their own independent message histories and fresh fork message IDs.
tmux kill-session -t "$QA_TMUX" 2>/dev/null || true
python3 - "$QA_BASE" "$QA_SID" "$new_sid" "$target_marker" > "$QA_DIR/fork-before.json" <<'PY'
import json, sys, urllib.request
base, source, new, marker = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
def messages(sid):
    return json.load(urllib.request.urlopen(base + "/session/%s/message" % sid))
def message_text(m):
    return "\n".join((p.get("text") or "") for p in (m.get("parts") or []))
src = messages(source)
fork = messages(new)
print(json.dumps({
    "marker": marker,
    "source_ids": [m.get("id") for m in src],
    "fork_ids": [m.get("id") for m in fork],
    "source_marker_count": sum(marker in message_text(m) for m in src),
    "fork_marker_count": sum(marker in message_text(m) for m in fork),
}))
PY
if [ -n "$QA_SERVER_PID" ] && kill -0 "$QA_SERVER_PID" 2>/dev/null; then
  kill "$QA_SERVER_PID" 2>/dev/null || true
  wait "$QA_SERVER_PID" 2>/dev/null || true
fi
QA_SERVER_PID=""
qa_start_server || fail "server did not restart on the same isolated store (BUG-123 reload QA)"
python3 - "$QA_BASE" "$QA_SID" "$new_sid" "$QA_DIR/fork-before.json" <<'PY' || exit 1
import json, sys, urllib.request
base, source, new, before_path = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
before = json.load(open(before_path))
marker = before["marker"]
def messages(sid):
    return json.load(urllib.request.urlopen(base + "/session/%s/message" % sid))
def message_text(m):
    return "\n".join((p.get("text") or "") for p in (m.get("parts") or []))
src = messages(source)
fork = messages(new)
src_ids = [m.get("id") for m in src]
fork_ids = [m.get("id") for m in fork]
if not fork_ids:
    print("FAIL[tui-mouse]: fork lost its copied history after reload", file=sys.stderr)
    sys.exit(1)
if set(src_ids) != set(before["source_ids"]) or set(fork_ids) != set(before["fork_ids"]):
    print("FAIL[tui-mouse]: source/fork message IDs changed across reload", file=sys.stderr)
    sys.exit(1)
if set(src_ids) & set(fork_ids):
    print("FAIL[tui-mouse]: source and fork share message IDs (BUG-123)", file=sys.stderr)
    sys.exit(1)
src_marker = sum(marker in message_text(m) for m in src)
fork_marker = sum(marker in message_text(m) for m in fork)
if src_marker != before["source_marker_count"] or src_marker < 1:
    print("FAIL[tui-mouse]: source history lost the selected marker after reload", file=sys.stderr)
    sys.exit(1)
if fork_marker != before["fork_marker_count"] or fork_marker != 0:
    print("FAIL[tui-mouse]: fork boundary/reload copied the selected message after reload", file=sys.stderr)
    sys.exit(1)
print("reload session=%s source_msgs=%d fork_msgs=%d independent_ids=ok" % (new, len(src), len(fork)))
PY

echo "ort-qa-tui-mouse: PASSED (assistant response shows Copy only; user prompt -> Message Actions -> Fork -> entry -> new (fork #N) session active; source+fork survive reload with independent IDs)"
