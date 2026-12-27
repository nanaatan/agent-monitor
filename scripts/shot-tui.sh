#!/usr/bin/env bash
# A real screenshot of the real program: st (a real terminal) runs the screen on a virtual display, nothing opens on your screen.
# usage, from devenv shell: scripts/shot-tui.sh OUT.png [KEY ...]     e.g. scripts/shot-tui.sh data/schedule.png g d
# Each KEY is an xdotool key name pressed one second apart after the screen is up; click:X,Y clicks the pixel X,Y instead.
set -eu
out=$(realpath -m "$1"); shift
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$(dirname "$out")"
export AGENT_MONITOR_STORE=${AGENT_MONITOR_STORE:-$root/store}
export EXE=$root/.devenv/state/target/debug/agent-monitor
# fontconfig finds the fonts of the devenv packages through XDG_DATA_DIRS; a cache in the project keeps it out of ~/.cache
export XDG_CACHE_HOME=$root/.devenv/state/cache
mkdir -p "$XDG_CACHE_HOME"
xvfb-run -a -s "-screen 0 1600x860x24" bash -c '
  out=$1; shift
  st -g ${COLS:-160}x${ROWS:-38} -f "DejaVu Sans Mono:size=13" -e "$EXE" &
  sleep 3
  xdotool mousemove 800 430
  for k in "$@"; do
    case "$k" in
      click:*) xy=${k#click:}; xdotool mousemove "${xy%,*}" "${xy#*,}" click 1 ;;
      *) xdotool key "$k" ;;
    esac
    sleep 1
  done
  sleep 1
  import -window root "$out"
' shot "$out" "$@"
echo "$out"
