#!/usr/bin/env bash
# ort-qa-permission-config.sh - top-level `permission` config from opencode.json
# is applied to fresh ORT sessions (BUG-124 / formerly BUG-121).
#
# The mock's `permission_call` scenario asks the runtime to read /etc/hostname,
# an out-of-workspace path that normally triggers an `external_directory` ask.
# A session whose config grants that path must run the tool without parking on
# a permission prompt and continue to the follow-up model step.
#
#   scripts/qa/ort-qa-permission-config.sh workspace
#   scripts/qa/ort-qa-permission-config.sh global
#   scripts/qa/ort-qa-permission-config.sh deny
#
# workspace: workspace opencode.json grants external_directory /etc/* allow
# global:    global opencode.json grants external_directory /etc/* allow
# deny:      workspace opencode.json denies external_directory /etc/* (no ask)

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=ort-qa-lib.sh
source "$HERE/ort-qa-lib.sh"

MODE="${1:-workspace}"
case "$MODE" in
  workspace|global|deny) ;;
  *)
    echo "usage: $0 workspace|global|deny" >&2
    exit 2
    ;;
esac

qa_require_bin
qa_init
qa_start_mock permission_call 0

REAL_ETC="$(cd /etc && pwd -P)"

add_global_permission() {
  local action="$1"
  python3 - "$XDG_CONFIG_HOME/opencode/opencode.json" "$HOME/Library/Application Support/opencode/opencode.json" "$action" "$REAL_ETC" <<'PY'
import json, os, sys
action, real_etc = sys.argv[3], sys.argv[4]
patterns = {p + "/*": action for p in sorted({"/etc", real_etc})}
for path in sys.argv[1:3]:
    if not os.path.exists(path):
        continue
    with open(path) as fh:
        cfg = json.load(fh)
    cfg.setdefault("permission", {}).setdefault("external_directory", {}).update(patterns)
    with open(path, "w") as fh:
        json.dump(cfg, fh, indent=2)
PY
}

write_workspace_permission() {
  local action="$1"
  python3 - "$QA_WORKSPACE/opencode.json" "$action" "$REAL_ETC" <<'PY'
import json, sys
action, real_etc = sys.argv[2], sys.argv[3]
patterns = {p + "/*": action for p in sorted({"/etc", real_etc})}
with open(sys.argv[1], "w") as fh:
    json.dump({"permission": {"external_directory": patterns}}, fh, indent=2)
PY
}

case "$MODE" in
  workspace)
    write_workspace_permission allow
    ;;
  global)
    add_global_permission allow
    ;;
  deny)
    write_workspace_permission deny
    ;;
esac

qa_start_server
qa_new_session

echo "mode=$MODE session=$QA_SID model=$QA_MODEL base=$QA_BASE"
qa_prompt "Run the permission config QA check."

FOLLOWUP=0
for _i in $(seq 1 200); do
  if [ "$(qa_mock_conversation_open_count)" -ge 2 ]; then
    FOLLOWUP=1
    break
  fi
  sleep 0.1
done
if [ "$FOLLOWUP" != "1" ]; then
  if PENDING_ID="$(qa_wait_permission_pending "$QA_SID" 1)"; then
    echo "FAIL[permission-config:$MODE]: configured permission was ignored; pending ask $PENDING_ID appeared"
  else
    echo "FAIL[permission-config:$MODE]: session did not continue to the follow-up model step"
  fi
  tail -20 "$QA_MOCK_LOG" >&2 || true
  exit 1
fi

# The run must reach the follow-up text and idle without ever surfacing an ask.
qa_wait_idle 20 || true
if PENDING_ID="$(qa_wait_permission_pending "$QA_SID" 1)"; then
  echo "FAIL[permission-config:$MODE]: permission ask $PENDING_ID appeared despite configured rule"
  exit 1
fi

if [ "$MODE" = "deny" ]; then
  if ! curl -sf "${QA_BASE}/session/${QA_SID}/message" | python3 -c '
import json, sys
ms = json.load(sys.stdin)
text = json.dumps(ms)
sys.exit(0 if "denied" in text.lower() else 1)
'; then
    echo "FAIL[permission-config:deny]: configured deny did not reach the tool result"
    exit 1
  fi
fi

echo "PASS[permission-config:$MODE]: configured top-level permission applied in a fresh session with no ask"
