#!/usr/bin/env bash
# Fill a throwaway store with dummy tasks that touch the main features, for a clean-room install test (Arch VM, NixOS).
# Usage: scripts/dummy-store.sh BINARY STORE_DIR   (STORE_DIR must not exist yet; it is deleted by removing the folder)
set -euo pipefail
B=${1:?usage: dummy-store.sh BINARY STORE_DIR}
D=${2:?usage: dummy-store.sh BINARY STORE_DIR}
[ ! -e "$D" ] || { echo "refusing: $D exists" >&2; exit 1; }
mkdir -p "$D"
git -C "$D" init -q -b main
export AGENT_MONITOR_STORE="$D"
m() { # every add needs a brief
  if [ "$1" = add ]; then set -- "$@" --brief "Dummy task for the clean-room test."; fi
  "$B" "$@" >/dev/null
}
in_days() { date -d "+$1 days" '+%Y-%m-%d'; }

m add "Thesis chapter 3" --who human --root --deadline "$(in_days 7)" --tags thesis
m add "Collect the survey data" --who ai --parent 1 --effort 1:30 --tags thesis,data
m add "Clean and analyse the data" --who ai --parent 1 --effort 2:00 --tags thesis,data
m add "Write the results section" --who ai --parent 1 --effort 3:00 --tags thesis
m add "Supervisor review" --who human --parent 1 --effort 1:00 --tags thesis
m update 3 after 2
m update 4 after 3
m update 5 after 4
m update 1 dir /home/demo/thesis

m add "Move the blog to a static site" --who human --root --deadline "$(in_days 21)" --tags blog
m add "Pick a generator" --who ai --parent 6 --effort 0:30 --tags blog
m add "Port the last ten posts" --who ai --parent 6 --after 7 --effort 2:00 --tags blog
m add "Fix the RSS feed" --who ai --parent 6 --after 8 --tags blog,bug

m add "Renew the passport" --who human --root --deadline "$(in_days 2)" --tags admin

printf 'Survey export, 120 rows.\n' > "$D/survey-notes.md"
printf 'Results, first draft.\n' > "$D/results.md"
m deliverable add 2 document survey-notes.md --title 'Document: survey notes' \
  --explain 'Notes on the survey export|Shows what was collected|the row count|the raw data|current'
m deliverable record 2 0
m deliverable add 4 document results.md --title 'Document: results draft' \
  --explain 'First draft of the results section|The owner reviews it first|the tables|the discussion|current'
m deliverable record 4 0
m log 2 "Exported 120 rows; two duplicates removed."
m log 3 "Outlier rule agreed: drop answers under 30 seconds."
m summary 4 "Write the results" "Drafted tables 1 to 3" "Draft ready" "No discussion yet" "None" "Is the outlier rule right?"

m status 2 doing
m status 3 handover --reason "analysis half done; next: table 4; tests not run"
m status 4 review
m status 7 wait --reason "waiting for the owner to choose a generator"
m status 10 doing

m emit --agent claude --session dummy-one --task 2 start /home/demo/thesis
m emit --agent claude --session dummy-one --task 2 state waiting --detail "Claude needs your permission to use Bash"
m emit --agent claude --session dummy-two --task 4 start /home/demo/thesis
m emit --agent claude --session dummy-two --task 4 usage 62
m emit --agent claude --session dummy-two --task 4 state asking --detail "Which table format should the results use?"

AGENT_MONITOR_AGENT=claude:3 m add "Proposed: add a robustness check" --who ai --parent 1 --effort 1:00

cat > "$D/agent-monitor.conf" <<'CONF'
label = dummy
agent.demo = printf '%s\n' "$AGENT_MONITOR_PROMPT"
default_agent = demo
open.md = xdg-open
CONF
echo "dummy store ready: $D ($("$B" list | wc -l) lines in list)"
