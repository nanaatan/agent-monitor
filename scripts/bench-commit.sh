#!/usr/bin/env bash
# Option B (one lock, one commit per edit, as store.rs write does) against option C (queue the edits, one commit for the batch).
# usage: bench-commit.sh TASKS EDITS   -- a store of TASKS task files, EDITS edits in one burst. Works in git-ignored data/.
set -eu
tasks=${1:-500}; edits=${2:-20}
root=$(cd "$(dirname "$0")/.." && pwd)
base=$root/data/bench-commit
mkdir -p "$base"

seed() {
  rm -rf "$1"; mkdir -p "$1/tasks"; git -C "$1" init -q -b main
  git -C "$1" config user.name t; git -C "$1" config user.email t@t
  for i in $(seq 1 "$tasks"); do printf -- '---\nid: %s\ntitle: task %s\nstatus: todo\n---\n\n## Log\n' "$i" "$i" > "$1/tasks/$(printf %04d "$i").md"; done
  git -C "$1" add -A; git -C "$1" commit -q -m seed
}
edit() { printf -- '- edit %s\n' "$2" >> "$1/tasks/$(printf %04d $(( ($2 % tasks) + 1 ))).md"; }
ms() { echo $(( ($(date +%s%N) - $1) / 1000000 )); }

b=$base/b; seed "$b"
t=$(date +%s%N)
for i in $(seq 1 "$edits"); do edit "$b" "$i"; git -C "$b" add tasks; git -C "$b" commit -q -m "edit $i"; done
tb=$(ms "$t")

c=$base/c; seed "$c"
t=$(date +%s%N)
for i in $(seq 1 "$edits"); do edit "$c" "$i"; done
git -C "$c" add tasks; git -C "$c" commit -q -m "batch of $edits"
tc=$(ms "$t")

echo "tasks $tasks edits $edits: B $tb ms ($(( tb / edits )) ms/edit, $(git -C "$b" rev-list --count HEAD) commits), C $tc ms ($(( tc / edits )) ms/edit, $(git -C "$c" rev-list --count HEAD) commits)"
rm -rf "$base"
