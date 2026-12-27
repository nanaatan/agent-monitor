#!/usr/bin/env bash
# Build the program and open it on a small demo store kept in data/demo (git-ignored).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q
B="${CARGO_TARGET_DIR:-$PWD/target}/debug/agent-monitor"
D="${AGENT_MONITOR_DEMO:-$PWD/data/demo}"
if [ ! -d "$D/.git" ]; then
  mkdir -p "$D"
  git -C "$D" init -q -b main
  export AGENT_MONITOR_STORE="$D"
  "$B" add "Ship the report" --who human --root --brief "Demo task." --deadline "$(date -d '+5 days' '+%Y-%m-%d')" > /dev/null
  "$B" add "Write chapter one" --who ai --brief "Demo task." --parent 1 --effort 2:00 > /dev/null
  "$B" add "Write chapter two" --who ai --brief "Demo task." --parent 1 --effort 2:00 > /dev/null
  "$B" add "Review with the supervisor" --who human --brief "Demo task." --parent 1 --effort 1:00 > /dev/null
  "$B" add "Submit the report" --who human --brief "Demo task." --parent 1 --effort 0:30 > /dev/null
  "$B" update 4 after 2,3 > /dev/null
  "$B" update 5 after 4 > /dev/null
  printf 'Chapter one, first draft.\n' > "$D/chapter1.md"
  printf 'Chapter two, outline only.\n' > "$D/chapter2.md"
  "$B" deliverable add 2 document chapter1.md --title "Document: chapter one draft" --explain "First draft of chapter one|The supervisor reads it first|the structure|the citations|current" > /dev/null
  "$B" deliverable add 3 document chapter2.md --title "Document: chapter two outline" --explain "Outline of chapter two|Shows the plan before writing|the headings|the text|current" > /dev/null
  "$B" deliverable record 3 0 > /dev/null
  "$B" status 2 doing > /dev/null
  "$B" status 3 review > /dev/null
  "$B" emit --agent claude --session demo-one --task 2 start /work/report > /dev/null
  "$B" emit --agent claude --session demo-one --task 2 tool pending Bash --detail "rm -rf build" > /dev/null
  "$B" emit --agent claude --session demo-one --task 2 state waiting --detail "Claude needs your permission to use Bash" > /dev/null
  "$B" emit --agent claude --session demo-two --task 3 start /work/report > /dev/null
  "$B" emit --agent claude --session demo-two --task 3 usage 91 > /dev/null
  "$B" emit --agent claude --session demo-two --task 3 state asking --detail "Which citation style should chapter two use?" > /dev/null
  cat > "$D/agent-monitor.conf" <<'CONF'
# One line per agent: a command that reads the prompt from "$AGENT_MONITOR_PROMPT". The first line is the default.
label = demo
agent.demo = printf '%s\n' "$AGENT_MONITOR_PROMPT"
# agent.claude = claude -p "$AGENT_MONITOR_PROMPT"
default_agent = demo
open.md = xdg-open
open.pdf = xdg-open
open.https = xdg-open
# jump = st -e tmux attach
# key.W = status @ wait
CONF
fi
AGENT_MONITOR_STORE="$D" exec "$B"
