#!/bin/sh
# Start Sidekick in development mode.
#
# Usage:
#   scripts/dev.sh          engine in mock mode (no model download needed)
#   scripts/dev.sh real     engine with real backends (llama.cpp / Ollama / MLX / cloud)
#
# Needs: node 20+, rust/cargo, python 3.10+ (3.13 recommended), app deps installed.

set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODE="${1:-mock}"

if [ ! -d "$ROOT/app/node_modules" ]; then
  echo "Installing app dependencies..."
  (cd "$ROOT/app" && npm install)
fi

# Prefer the newest python available.
PY=""
for c in python3.13 python3.12 python3.11 python3.10 python3; do
  if command -v "$c" >/dev/null 2>&1; then PY="$c"; break; fi
done
if [ -z "$PY" ]; then
  echo "Python 3 not found. Install Python 3.10+ first." >&2
  exit 1
fi

if [ "$MODE" = "mock" ]; then
  export SIDEKICK_MOCK=1
  export SIDEKICK_ALLOW_MOCK=1
fi

echo "Starting Sidekick in $MODE mode (DEV engine: $PY)."
echo "The app starts the bundled engine itself. Press Ctrl+C to stop."

(cd "$ROOT/app" && npx tauri dev)
