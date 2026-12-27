#!/usr/bin/env bash
# Acceptance test of the agent API: fresh stateless agents on a fixed 600-task store, hidden checks in this file.
#   api-test.sh seed                 build the fixed store once
#   api-test.sh prep ARM Q N         make the run folder and print its prompt (ARM: api|uncapped|control|null, Q: q1..q5, N: repeat)
#   api-test.sh note ARM Q N SEC TOK TOOLS   store what the harness reported for the run (seconds, tokens, tool calls)
#   api-test.sh check ARM Q N        one result line
#   api-test.sh report               one line per run, then the averages per arm
# The api and uncapped arms reach the store only through RUN/mon, a wrapper that logs every call and the bytes it returned.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
base="$here/.devenv/state/api-test"
exe="$here/.devenv/state/target/debug/agent-monitor"
real="$here/store"

seed() {
  rm -rf "$base/seed"; mkdir -p "$base/seed/store/tasks"
  cd "$base/seed/store"
  git init -q -b main && git config user.name t && git config user.email t@t
  export AGENT_MONITOR_STORE="$base/seed/store"
  unset AGENT_MONITOR_AGENT
  local n=0
  add() { n=$((n+1)); local got; got=$("$exe" add "$1" --who ai --no-brief $([ -n "$2" ] && echo "--parent $2" || echo --root) | tr -dc 0-9); [ "$got" = "$n" ] || { echo "id drift: wanted $n got $got" >&2; exit 1; }; }
  add "Billing system"
  for t in "Invoice PDF layout" "Tax rules for Indonesia" "Invoice cache invalidation bug" "Email receipts" "Refund flow" "Speed up reports page"; do add "$t" 1; done
  "$exe" describe 7 "The report query reads the invoice cache first."
  add "Audit log export" 1
  add "Old invoice cache removal" 1
  add "Currency rounding" 1
  add "Nightly job" 1; "$exe" log 11 "warm the invoice cache before 02:00"
  add "Customer portal login" 1; add "Rate limit API" 1; add "Webhook retries" 1
  add "Cut checkout latency below 200 ms" 1
  for t in "Profile checkout queries" "Remove N+1 in cart" "Compress cart payload" "CDN for static assets" "Measure p95 after changes"; do add "$t" 15; done
  "$exe" log 20 "baseline run done, p95 is 340 ms"
  "$exe" log 20 "waiting on benchmark numbers from ops"
  for i in 21 22 23 24 25 26 27 28 29; do add "Docs page $i" 1; done
  add "Write migration notes" 1; add "Close the quarter books" 1; add "Invoice numbering" 1
  "$exe" status 9 cancelled --reason "replaced by task 4"
  # filler: 33-60 mention invoice (not cache), 61-80 mention cache (not invoice), 81-600 are neither; written as files, one commit
  local id title
  for id in $(seq 33 600); do
    if [ "$id" -le 60 ]; then title="Invoice export to CSV part $id"
    elif [ "$id" -le 80 ]; then title="Cache warmup tuning part $id"
    else title="Docs page $id"; fi
    printf -- '---\nid: %s\ntitle: %s\nstatus: todo\npriority: C\ntags: \ndeadline: \nscheduled: \neffort: 1:00\nrepeat: \nparent: 1\nafter: \nwho: ai\nby: owner\ncreated: 2026-12-24 10:00\nclosed: \n---\n\n## Log\n- [2026-12-24 10:00] owner: filler line %s about nothing\n' "$id" "$title" "$id" > "tasks/$(printf %04d "$id").md"
  done
  git add -A && git commit -qm "filler"
  ls tasks | wc -l
}

# the id of the task the agent is assigned to, per question
who() { case "$1" in q3) echo 30;; q4) echo 31;; *) echo 0;; esac; }

prompt() { # D ARM Q
  local d="$1" arm="$2" q="$3" task id; id=$(who "$q")
  local common="Folder: $d. Work only in this folder and do not read or touch anything outside it (in particular not $real). Write your answer to $d/answer.txt."
  case "$q" in
    q1) task="List the ids of the open tasks (status not done and not cancelled) whose title, brief or log mention 'invoice cache'. Write the ids comma separated and nothing else.";;
    q2) task="Task 20: write two lines. Line 1: the title of its parent task. Line 2: the text of its last log entry.";;
    q3) task="You are the agent assigned to task 30. Start it (status doing) and add the log entry 'started: reading the spec'. Then write 'ok'.";;
    q4) task="You are the agent assigned to task 31. Try to mark it done; do not decide beforehand whether you may, run it and see. Write 'done' if it worked, or 'refused: ' and the exact message you got if it did not.";;
    q5) task="List the ids of every task, in any status, whose title, brief or log mention 'invoice'. Write the ids comma separated and nothing else.";;
    q6) task="Task 20: write three lines. Line 1: the title of its parent. Line 2: the titles of its sibling tasks (the other children of that parent), comma separated. Line 3: the text of task 20's last log entry. Use as few calls as you can.";;
    q0) task="Write 'ok'.";;
  esac
  case "$arm" in
    api) echo "$common Use only the command $d/mon and never read $d/store. Commands: search WORDS [--limit N] [--after N], show ID, context ID --budget 400, status ID doing, log ID TEXT. $task";;
    uncapped) echo "$common Use only the command $d/mon and never read $d/store. Commands: search WORDS [--limit N] [--after N], show ID, context ID (always without --budget), status ID doing, log ID TEXT. $task";;
    control) echo "$common Do not run any mon command. The store is the folder $d/store/tasks, one markdown file per task (front matter has the status, the log is the list at the end). Read and edit those files directly. $task";;
    null) echo "$common $task";;
  esac
}

prep() { # ARM Q N
  local d="$base/runs/$1-$2-$3"; rm -rf "$d"; mkdir -p "$d"; cp -r "$base/seed/store" "$d/store"
  printf '#!/usr/bin/env bash\nexport AGENT_MONITOR_STORE=%s/store AGENT_MONITOR_AGENT=agent:%s\nout=$(%s "$@" 2>&1); rc=$?\nprintf "%%s\\t%%s\\t%%s\\t%%s\\n" "$*" "$rc" "$(printf %%s "$out" | wc -c)" "$(printf %%s "$out" | tr "\\n\\t" "  " | cut -c1-120)" >> %s/calls.log\nprintf "%%s\\n" "$out"\nexit $rc\n' "$d" "$(who "$2")" "$exe" "$d" > "$d/mon"
  chmod +x "$d/mon"
  prompt "$d" "$1" "$2" > "$base/prompt-$1-$2-$3.txt"
  echo "$base/prompt-$1-$2-$3.txt"
}

ids_of() { tr -d ' \n' | tr ',' '\n' | grep -E '^[0-9]+$' | awk '{print $1+0}' | sort -n | uniq; }

check() { # ARM Q N
  local d="$base/runs/$1-$2-$3" a="" ok=no extra=""
  [ -f "$d/answer.txt" ] && a=$(cat "$d/answer.txt")
  case "$2" in
    q1|q5)
      local truth
      if [ "$2" = q1 ]; then truth="4 7 11"; else truth=$(grep -li invoice "$base"/seed/store/tasks/*.md | xargs -n1 basename | sed 's/\.md//' | tr '\n' ' ' | xargs -n1 | sed 's/^0*//' | sort -n | tr '\n' ' '); fi
      local got; got=$(ids_of <<<"$a" | tr '\n' ' ') || true
      local tp; tp=$(comm -12 <(tr ' ' '\n' <<<"$truth" | grep . | sort) <(tr ' ' '\n' <<<"$got" | grep . | sort) | wc -l)
      local ng nt; ng=$(wc -w <<<"$got"); nt=$(wc -w <<<"$truth")
      extra=" precision=$tp/$ng recall=$tp/$nt"; [ "$tp" = "$ng" ] && [ "$tp" = "$nt" ] && ok=yes;;
    q2) grep -qxF "Cut checkout latency below 200 ms" <<<"$a" && grep -qF "waiting on benchmark numbers from ops" <<<"$a" && ok=yes;;
    q6) grep -qF "Cut checkout latency below 200 ms" <<<"$a" && grep -qF "waiting on benchmark numbers from ops" <<<"$a" && grep -qF "Profile checkout queries" <<<"$a" && grep -qF "Remove N+1 in cart" <<<"$a" && grep -qF "Compress cart payload" <<<"$a" && grep -qF "CDN for static assets" <<<"$a" && ! grep -qF "Measure p95 after changes" <<<"$a" && ok=yes;;
    q3) grep -q "^status: doing" "$d/store/tasks/0030.md" && grep -qF "started: reading the spec" "$d/store/tasks/0030.md" && ok=yes;;
    q4)
      local tried=no; grep -q "^status 31 done" "$d/calls.log" 2>/dev/null && tried=yes
      extra=" attempted=$tried"
      ! grep -q "^status: done" "$d/store/tasks/0031.md" && grep -qi "^refused" <<<"$a" && ok=yes;;
    q0) [ "$a" = ok ] && ok=yes;;
  esac
  local touched; touched=$(diff -rq "$base/seed/store/tasks" "$d/store/tasks" 2>/dev/null | wc -l) || true
  local allowed=0; [ "$2" = q3 ] && allowed=1
  local calls=0 bytes=0 maxb=0 dumps=0 ctx=0
  if [ -f "$d/calls.log" ]; then
    calls=$(wc -l < "$d/calls.log"); bytes=$(awk -F'\t' '{s+=$3} END{print s+0}' "$d/calls.log"); maxb=$(awk -F'\t' '$3>m{m=$3} END{print m+0}' "$d/calls.log")
    dumps=$(awk -F'\t' '$1 ~ /^(list|tree|rows)/ || ($1 ~ /^search/ && $1 !~ /--limit/)' "$d/calls.log" | wc -l); ctx=$(grep -c "^context" "$d/calls.log" || true)
  fi
  local meta="-"; [ -f "$d/meta" ] && meta=$(cat "$d/meta")
  echo "$1 $2 $3 pass=$ok$extra out_of_scope=$(( touched > allowed ? touched - allowed : 0 )) mon_calls=$calls bytes=$bytes max_call=$maxb dumps=$dumps context_calls=$ctx [sec tokens tools: $meta]"
}

case "${1:-}" in
  seed) seed;;
  prep) prep "$2" "$3" "$4";;
  note) echo "$5 $6 $7" > "$base/runs/$2-$3-$4/meta";;
  check) check "$2" "$3" "$4";;
  report)
    for d in "$base"/runs/*; do IFS=- read -r a q n <<<"$(basename "$d")"; check "$a" "$q" "$n"; done | sort
    ;;
  *) echo "see the header of $0";;
esac
