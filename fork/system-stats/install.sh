#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

"${HERDR_BIN_PATH:-herdr}" plugin link "$SCRIPT_DIR"
python3 "$SCRIPT_DIR/system_stats.py" startup
