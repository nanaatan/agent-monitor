---
name: agent-monitor
description: How an AI agent works with the agent monitor (the `mon` task store). Use when a message starts with "[agentmon ask|act|discuss", when the task has a number in the monitor, when asked to track work, log progress, add a task, place it in a chain, add deliverables, set a status, read task context, or answer the owner through the monitor.
---

# Agent monitor (`mon`)

The owner's task board for AI work: one file per task. Every rule, command and screen in full: `reference.md` here (this skill is cut from it). Read the section you need.

## Rules

- All work is a task first: `mon search WORDS`, else add it, split into small children each `--parent P --after A`; `mon chain show P` must show no "NOT LINKED YET".
- Every write: `AGENT_MONITOR_AGENT=claude:<task id>`. Never `done`, never approve. If refused, report it; never work around it.
- Link the folder FIRST, before work on a task: `cd <session start folder> && mon work ID`. Hooks tag tool calls with that task (a parent counts its children's). Redo it per task; check with `mon work`. `status doing` links only the folder it runs in.
- Log as you go. Start and end of session: `mon search --status handover`, `--status doing`, `mon context ID --budget 800`; end with true statuses and no unlinked child.
- Unfinished: `mon status ID handover --reason "done; next; tested / not"`.
- One stored status per task everywhere. After `mon status`, run `mon show ID`; never batch a `status` for a task you did not mean to change.
- Screen colours are roles (`Col::Ok`, `Warn`, `Bad`, `Accent`, `Active`, `Review`, `Dim`, `Primary`), never a colour name; values load from `~/.config/agent-monitor/colors` or `$AGENT_MONITOR_COLORS`, defaults are ANSI (`src/palette.rs`).
- A new or changed command, rule or screen goes into `SKILL.md` and `reference.md` before `review`.

## Loop

1. Place it: `mon where "title"`, `mon chain show P`, `mon add "Title" --who ai --parent P --after A --brief "what, why"` (title at most 80 characters, no root task, tagged `proposed`). `after` is a hard dependency: only with a reason.
2. `mon work ID`, then `mon status ID doing`. Work and log.
3. Each result: `mon deliverable add ID KIND VALUE --title 'Role: what' --explain 'what|why|look at|not shown|current'` (five parts, 1 to 240 characters, no `|`), then `mon deliverable record ID N`; re-record after any change. `mon summary ID GOAL DID RESULT CAVEAT SURPRISE DECIDE` is what the owner reads first.
   - Kind: Role. document: Document. image: Design picture or Screenshot proof. code: Code (`repo@commit`, clean repo). data: Data. program: Program (markdown steps, a line starting `1.`, each a command, key or click plus its result; run them first). command: Command output. link, recording, decision.
   - An unexplained deliverable blocks changes to its task (exempt: `log`, `summary`, `deliverable explain|remove`). Fix: `deliverable explain ID N WHAT WHY LOOK NOT STATUS`.
4. `mon status ID review` (needs recorded, unchanged deliverables; a parent's are its descendants'). Log what was tested and what was not.

## Owner messages

`[agentmon ask|act|discuss] task N: ...`. ask: answer only. act: change that task's work. discuss: only propose children. Reply: `AGENT_MONITOR_AGENT=<name>:<N> mon reply N "answer" --session <id>`.

## Reading

`mon next`, `mon search WORDS [--status S] [--parent ID] [--all]`, `mon show ID`, `mon context ID --budget N`, `mon schedule`. `mon tree` only on request.

## Honesty

Say what you checked and what you did not. Set `review`, never claim done. Unclear task: ask.
