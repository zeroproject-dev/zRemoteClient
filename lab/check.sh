#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
read -r tag revision < lab/freerdp.lock
[[ "$tag" =~ ^3\.[0-9]+\.[0-9]+$ && "$revision" =~ ^[0-9a-f]{40}$ ]]
prefix="${LAB_ROOT:-$PWD/.lab}/$tag"
export LD_LIBRARY_PATH="$prefix/lib:${LD_LIBRARY_PATH:-}"
run=( "${CARGO_TARGET_DIR:-target}/lab/zrc-lab" --adapter "$prefix/zrc-adapter.so" )
"${run[@]}" --engine both --sessions 4
"${run[@]}" --engine mixed --sessions 4
"${run[@]}" --engine both --wrong-pin
"${run[@]}" --engine mixed --sessions 4 --keys
"${run[@]}" --engine mixed --sessions 2 --no-disp
