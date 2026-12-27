#!/usr/bin/env bash
# Fail when a line of the given files is longer than 80 columns (one column per character).
# usage: scripts/check-width.sh [file...]   default: DEMO.md
set -u
cd "$(dirname "$0")/.."
files=("$@"); [ ${#files[@]} -eq 0 ] && files=(DEMO.md)
bad=0
for f in "${files[@]}"; do
  # LC_ALL=C.UTF-8 so grep counts characters, not bytes
  if out=$(LC_ALL=C.UTF-8 grep -nE '^.{81,}$' "$f"); then
    echo "$f: lines over 80 columns:"; echo "$out" | cut -c1-100; bad=1
  else
    echo "$f: ok, longest line $(LC_ALL=C.UTF-8 awk '{ if (length($0) > m) m = length($0) } END { print m }' "$f") columns"
  fi
done
exit $bad
