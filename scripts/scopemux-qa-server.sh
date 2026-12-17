#!/usr/bin/env bash
#
# Boot a local OpenCode server for QA of the ScopeMux retrieval provider.
#
# ScopeMux QA uses Sail Research's Qwen3.6 35B A3B
# (sail/Qwen/Qwen3.6-35B-A3B). Sail serves this flex-only model through the
# background Responses API; ORT injects service_tier=flex, submits the
# background response, and polls it to completion. This helper loads the shared
# standards env for SAIL_RESEARCH_API_KEY, pins the QA workspace model and the
# ScopeMux capability profile, then runs `opencode-modded-rust serve` so the
# check script or a TUI can attach.
#
# Usage:
#   scripts/scopemux-qa-server.sh [--binary PATH] [--workspace DIR] [--port PORT]
#
# Environment overrides:
#   SCOPEMUX_QA_BINARY      opencode binary to run
#   SCOPEMUX_QA_WORKSPACE   workspace served (default: $HOME/worktrees/scopemux-qa)
#   SCOPEMUX_QA_PORT        port (default: 4096)
#   OPENCODE_RUST_REPO      product checkout (default: $HOME/apps/opencode-modded-rust)
#
# The shared standards config is sourced when present:
#   ~/standards/opencode-config -> shared env, model presets

# Note: no `-u`; the shared standards aliases are not nounset-safe.
set -eo pipefail

PORT="${SCOPEMUX_QA_PORT:-4096}"
WORKSPACE="${SCOPEMUX_QA_WORKSPACE:-$HOME/worktrees/scopemux-qa}"
REPO="${OPENCODE_RUST_REPO:-$HOME/apps/opencode-modded-rust}"
BINARY="${SCOPEMUX_QA_BINARY:-}"
MODEL="sail/Qwen/Qwen3.6-35B-A3B"

usage() {
  sed -n '2,24p' "$0"
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --binary) BINARY="${2:?--binary needs a path}"; shift 2 ;;
    --workspace) WORKSPACE="${2:?--workspace needs a path}"; shift 2 ;;
    --port) PORT="${2:?--port needs a port}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "scopemux-qa-server: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

# Resolve the binary: explicit override, then the main checkout, then the shared
# worktree build target used by this repository's worktrees.
if [ -z "$BINARY" ]; then
  for candidate in \
    "$REPO/target/debug/opencode-modded-rust" \
    "${OPENCODE_WORKTREE_ROOT:-$HOME/worktrees}/opencode-modded-rust/.shared-target/debug/opencode-modded-rust"
  do
    if [ -x "$candidate" ]; then
      BINARY="$candidate"
      break
    fi
  done
fi

if [ -z "$BINARY" ] || [ ! -x "$BINARY" ]; then
  echo "scopemux-qa-server: no opencode binary found; build one with ort-build or pass --binary" >&2
  exit 1
fi

# Load the shared standards env (SAIL_RESEARCH_API_KEY) and keep the direct
# binary path from inheriting a vanilla model override.
if [ -f "$HOME/standards/opencode-config" ]; then
  set +e
  # shellcheck disable=SC1090
  source "$HOME/standards/opencode-config"
  set -e
fi
unset OPENCODE_CONFIG_CONTENT OPENCODE_CONFIG_DIR OPENCODE_CONFIG_FILE OPENCODE_CONFIG 2>/dev/null || true

# Pin both the Sail Qwen model and the ScopeMux capability profile for this
# dedicated QA workspace. The Rust product reads the workspace config as the
# durable source for the model and intelligence policy.
mkdir -p "$WORKSPACE"
cat > "$WORKSPACE/opencode.json" <<'JSON'
{
  "model": "sail/Qwen/Qwen3.6-35B-A3B",
  "workspaceIntelligence": {
    "profiles": [
      {
        "name": "qwen-sail-experiment",
        "provider": "scopemux",
        "models": ["sail/Qwen/Qwen3.6-35B-A3B"],
        "tokenBudget": 400,
        "fallback": "generic",
        "experiment": true
      }
    ]
  }
}
JSON

# Stop a previous instance launched by this script on the same binary and port.
if existing="$(pgrep -f "^${BINARY} serve --port ${PORT}( |$)" 2>/dev/null)"; then
  echo "scopemux-qa-server: stopping previous server (pid ${existing})"
  # shellcheck disable=SC2086
  kill ${existing}
  sleep 1
fi

echo "scopemux-qa-server:"
echo "  binary:    $BINARY"
echo "  workspace: $WORKSPACE"
echo "  model:     $MODEL"
echo "  url:       http://127.0.0.1:${PORT}"

cd "$WORKSPACE"
# Emit the retrieval-provider selection line consumed by scopemux-qa-check.sh.
export RUST_LOG="${RUST_LOG:-info}"
exec "$BINARY" serve --port "$PORT" --hostname 127.0.0.1 --cwd "$WORKSPACE"
