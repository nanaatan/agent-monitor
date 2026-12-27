#!/usr/bin/env bash
# the real Neovim, Vim and Emacs read the rows of a real store, survive a chunk split at every byte and write with the seq.
# Run inside the devenv shell: `bash tests/editor/run.sh`.
set -euo pipefail
cd "$(dirname "$0")/../.."
cargo build -q --release
export BIN=${CARGO_TARGET_DIR:-$PWD/target}/release/agent-monitor
for ed in nvim vim emacs; do
  export STORE=$PWD/data/editor-test-$ed ROWS_FILE=$PWD/data/editor-test-$ed.rows
  rm -rf "$STORE"; mkdir -p "$STORE"; git -C "$STORE" init -q -b main
  export AGENT_MONITOR_STORE=$STORE
  "$BIN" add "root task" --who ai --root --brief "editor test" >/dev/null
  "$BIN" add "child task" --who human --parent 1 --brief "editor test" >/dev/null
  "$BIN" rows >"$ROWS_FILE"
  case $ed in
    nvim) nvim --headless -u NONE -l tests/editor/test.lua "$ROWS_FILE" "$STORE" "$BIN" ;;
    # --not-a-term: in -es mode job_start is refused; the screen escapes it prints are filtered out
    vim) out=$(vim -u NONE -N -n --not-a-term -S tests/editor/test.vim 2>&1 || true); echo "$out" | grep -ao "vim \(ok\|FAIL\).*"; echo "$out" | grep -aq "vim ok" ;;
    emacs) emacs --batch -Q -l editor/emacs/agentmon.el -l tests/editor/test.el ;;
  esac
done
