#!/usr/bin/env bash
# Linux and macOS. Build both engines with the revision pinned in the project.
set -euo pipefail
cd "$(dirname "$0")/.."
read -r tag rev < lab/freerdp.lock
[[ "$tag" =~ ^3\.[0-9]+\.[0-9]+$ && "$rev" =~ ^[0-9a-f]{40}$ ]]
export LAB_ROOT="${LAB_ROOT:-$PWD/.lab}"
bash scripts/native.sh
if [[ $(uname -s) == Darwin ]]; then
  export ZRC_ADAPTER="$LAB_ROOT/$tag/zrc-adapter.dylib"
else
  export ZRC_ADAPTER="$LAB_ROOT/$tag/zrc-adapter.so"
  export LD_LIBRARY_PATH="$LAB_ROOT/$tag/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
test -f "$ZRC_ADAPTER"
if [[ ${1:-} == --stage ]]; then
  # Use Cargo's actual output paths, including a custom CARGO_TARGET_DIR.
  cargo build --locked --profile lab --message-format=json-render-diagnostics |
    python3 scripts/stage-desktop.py "$ZRC_ADAPTER"
  exit
fi
exec cargo run --locked --profile lab -- "$@"
