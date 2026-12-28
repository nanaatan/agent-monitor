#!/bin/sh
# Two clones of one remote commit at the same moment: both commits must reach the remote on their own.
# Then both edit the same file: the second sync must stop writes (marker) and keep its own work.
set -eu
here=$(dirname "$(readlink -f "$0")")/../scripts
w=$(mktemp -d)
trap 'rm -rf "$w"' EXIT
g="git -c user.name=t -c user.email=t@t"
git init -q --bare -b main "$w/remote.git"
git clone -q "$w/remote.git" "$w/a" 2>/dev/null
git clone -q "$w/remote.git" "$w/b" 2>/dev/null
mkdir "$w/a/tasks" && echo one >"$w/a/tasks/1.md"
(cd "$w/a" && git add . && $g commit -qm first && git push -q origin main)
(cd "$w/b" && git pull -q origin main)
"$here/install-store-sync" "$w/a" >/dev/null
"$here/install-store-sync" "$w/b" >/dev/null

(cd "$w/a" && echo two >tasks/2.md && git add . && $g commit -qm "a adds 2") &
(cd "$w/b" && echo three >tasks/3.md && git add . && $g commit -qm "b adds 3") &
wait
sleep 6
echo "remote after two commits at once: $(git --git-dir="$w/remote.git" log --format=%s main | tr '\n' ',')"
test "$(git --git-dir="$w/remote.git" log --format=%s main | wc -l)" -eq 3

(cd "$w/a" && echo A-side >tasks/1.md && git add . && $g commit -qm "a edits 1")
sleep 3
(cd "$w/b" && echo B-side >tasks/1.md && git add . && $g commit -qm "b edits 1")
sleep 4
test -e "$w/b/.git/agentmon-sync-failed"
echo "conflict: writes stopped in b, marker present"
test "$(cat "$w/b/tasks/1.md")" = B-side
echo "conflict: b keeps its own work, repository not left mid-rebase"
test -z "$(git -C "$w/b" status --porcelain)"
echo "store sync test passed"
