#!/usr/bin/env bash
# Run in an ephemeral container built with lab/Dockerfile.
set -euo pipefail
cd /work
read -r candidate revision < lab/freerdp.lock
baseline=3.34.0
previous=f79a19def003495423a7b2e6a59a2252b2e37795
test "$baseline" != "$candidate"
scratch=$(mktemp -d)
mkdir -p "$scratch"/{scripts,lab/rdp}
cp scripts/native.sh "$scratch/scripts/"
cp lab/rdp/adapter.c "$scratch/lab/rdp/"
printf '%s %s\n' "$baseline" "$previous" > "$scratch/lab/freerdp.lock"
if ! bash "$scratch/scripts/native.sh" > "$scratch/build.log" 2>&1; then
  tail -n 40 "$scratch/build.log" >&2
  exit 1
fi
sha256sum target/lab/zrc-lab lab/rdp/adapter.c >&2
for tag in "$baseline" "$candidate"; do
  prefix="$LAB_ROOT/$tag"
  export LD_LIBRARY_PATH="$prefix/lib"
  adapter="$prefix/zrc-adapter.so"
  libs=$(ldd "$adapter")
  for name in libfreerdp3 libwinpr3 libfreerdp-client3; do
    grep -F "$prefix/lib/$name.so" <<< "$libs" >&2
  done
  run=(target/lab/zrc-lab --adapter "$adapter" --engine freerdp)
  {
    "${run[@]}" --sessions 4 --keys
    "${run[@]}" --wrong-pin
  } | sed "s/^{/{\"version\":\"$tag\",/"
done
