#!/usr/bin/env bash
# list latency: fresh process per run (the OS file cache stays warm), sizes 1000, 10000 and 100000 tasks.
# Run inside the devenv shell: `bash scripts/bench-editor.sh`. Output: data/bench-editor.txt (git-ignored).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --examples -q && cargo build --release -q
T=${CARGO_TARGET_DIR:-target}/release
out=data/bench-editor.txt
: >"$out"
for spec in "1000 1000" "10000 1000" "100000 ${BIG_RUNS:-30}"; do
  set -- $spec
  dir=$PWD/data/stress-$1
  [ -d "$dir/tasks" ] || { mkdir -p "$dir"; "$T/examples/bench_editor" gen "$dir" "$1"; }
  echo "tasks $1: $("$T/examples/bench_editor" run "$dir" "$T/agent-monitor" "$2")" | tee -a "$out"
done
