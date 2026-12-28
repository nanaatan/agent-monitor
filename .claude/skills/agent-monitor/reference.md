---
name: agent-monitor
description: How an AI agent works with the agent monitor (the `mon` task store). Use when a message starts with "[agentmon ask|act|discuss", when the task has a number in the monitor, when asked to track work, log progress, add a task, place it in a chain, add deliverables, set a status, read task context, or answer the owner through the monitor.
---

# Working with the agent monitor

The monitor is the owner's task board for AI work. The store is a git folder of one file per task. You use it through one command; the owner sees every change on their screen and approves the result.

## Keep this skill current

This skill lists what an agent can do in the agent monitor: every command, rule, limit and screen an agent meets. Claude is in charge of the monitor's own features, so **whenever a feature, command, flag, rule or screen changes, update this skill in the same piece of work**, before setting the task to `review`. It lives in this folder: `SKILL.md` (short, what an agent needs every time) and `reference.md` (this file, everything). A change that is not in the skill is not finished.

## Setup (once per shell)

- Command: `./mon <command>`. It works from any folder and uses the real store. (In the repo itself the binary is `target/debug/agent-monitor` (`.devenv/state/target/debug/agent-monitor` under devenv) with `AGENT_MONITOR_STORE` set to its `store` folder.) Run `mon` with a bad command to print the full usage line.
- Identity: `export AGENT_MONITOR_AGENT=<your name>:<task id>`, for example `claude:42`. The task id is the task you were assigned. Without it every write is recorded as the owner's.
- Tools come from the project's devenv. Do not install anything to use the monitor.

## Always use the monitor

These rules hold for every agent in every session, the one that wrote them included. Do not wait to be reminded.

1. **Every piece of work is a task before it starts.** `mon search WORDS` first; if there is none, add it (see Chains). No exception for small or quick work.
2. **Break it down first.** Before touching anything, check the task is split into small children, each with one verifiable result. If it is not, add the children now, in order, before working. A session may take one child or several; a task is not a session, and never size a child by "what fits one session". If a session ends mid-child, use handover (below).
3. **Chain every child.** Each child is added with `--parent P --after A` so it sits in the chain on purpose. After adding, run `mon chain show P` and confirm "NOT LINKED YET" is empty. A task with no link that should have one is a defect; fix it with `mon update ID after A,B`.
4. **Log as you go**, not only at the end: `mon log ID "done, tested, not tested"`. A session that ends with no log line on the task it worked is a violation.
5. **Housekeeping, at session start and again at the end.** Start: `mon search --status handover` and `mon search --status doing`, read each with `mon context ID --budget 800`, resume or fix a stale status. End: every task you touched has the true status (`review` when built and tested with deliverables recorded, `handover` when unfinished, never left `doing`), a log line, and no unlinked children.
6. **Set `AGENT_MONITOR_AGENT=claude:<task id>` on every write.** Never `done`, never approve.

## Handover: stopping mid-task

`handover` means: work stopped before the task was finished, and the next session continues it. It is not `review` (nothing to approve yet) and not `wait` (not blocked on someone).

- **Set it** when the session must stop with the task unfinished: `mon status ID handover --reason "done so far; next step; what was tested and what was not"`. The note is required and is written to the log; the command is refused without it.
- **Pick it up** in a new session: `mon search --status handover` lists every handed-over task; `mon context ID --budget 800` shows the task, its parents and the log with the note. Then `mon status ID doing` and continue from the next step in the note. There is no separate list command.
- **Replaces `/new`.** The state a session used to save by hand is now this status and its note. The monitor is the handover; do not write a second copy elsewhere.
- Only handover a task you worked on. If it has unfinished children, hand over the child you were on, not the parent.

## When the owner writes to you through the monitor

A message looks like this, typed into your session or shown by a hook:

`[agentmon ask: answer only, change no file] task 42: <the owner's words>`

- Treat it as the owner's message. The mode in the first line is a hard limit:
  - **ask**: answer only. Change no file, no task, no status.
  - **act**: you may change that task's own work as asked.
  - **discuss**: only propose child tasks. Change nothing else.
- The message gives the task id and nothing more. Fetch the context yourself only if you need it: `mon context 42 --budget 800`. Do not paste the whole store into your prompt.
- Answer through the monitor, not only in your terminal: `AGENT_MONITOR_AGENT=<name>:<task id of the message> mon reply <task id> "your answer" --session <your session id>`. Your session id is given in the message or in the hook text. Keep the answer short and say what you did and what you did not check.
- Answer with `AGENT_MONITOR_AGENT=<name>:<N>` set to the number of the task the message is about: an agent assigned to another task is refused a reply. `mon inbox ID` prints and clears the messages waiting for a task, as `agentmon: the owner wrote to you about task N while you work.` and then one `- [time mode] text` line per message.

## What you may do

| You may | You may not |
|---|---|
| `log ID TEXT` on your assigned task and tasks you created | log on someone else's task |
| `status ID doing` when you start, `review` when built and tested | set `todo`, `wait` or `done`, remove a deliverable, or approve a deliverable (owner only) |
| `deliverable add ID KIND VALUE --title ... --explain ...`, `summary ID ...`, then `deliverable record ID N` | approve a deliverable |
| `add TITLE --who ai --parent N --brief TEXT` under any task | add a root task (no parent) |
| `update ID KEY VALUE` and `describe ID TEXT` on any task | change `id`, `status`, `by`, `closed` or deliverables with `update` |
| reopen a done task: `status ID doing --reason "what the owner still wants"` | reopen a removed task |

If a command is refused, read the message, tell the owner what was refused and why, and stop. Never work around a refusal (no other identity, no editing the files in `store/`).

## Chains: the first thing to get right when adding a task

A chain is a task and its subtasks, joined by their `after` links. Every task is placed on purpose: in the chain of a parent, or in none.

- `after` is a hard dependency. A task that follows others can be worked on, put in `review`, and logged, but it cannot be approved or set `done` until every task it follows is `done` (the owner too, no override). `mon show ID` lists "blocked by". `mon next` offers a task once everything it follows has reached review.
- A wrong `after` link blocks real work. Set a link only when you can say why the task needs the other one (the brief, the log or the owner said so). When unsure, leave it out and say so in the brief.
- Placing a new task:
  1. `mon where "the new title"` ranks the chains (tasks that have subtasks) by shared words, with each chain's open tail, the subtasks nothing follows. No match prints "no chain matches".
  2. Look at the best one or two: `mon chain show PARENT` prints its subtasks left to right, what each follows, and the ones not linked yet. Check the brief of a doubtful one with `mon show ID`.
  3. If the task continues the chain, add it under that parent after the tail or after what it truly needs: `mon add "Title" --who ai --parent P --after A,B --brief "what and why"`. One call places and links it; a bad id adds nothing.
  4. If it belongs to no chain, `--root` says so on purpose. `add` without `--parent` or `--root` is refused. (Agents may add under any task, but not a root task, so a root task is for the owner.)
- The brief is required: `--brief TEXT`, what the task is and why in a few lines, at most about 500 tokens. The owner's screen keys pass `--no-brief` and write it on the task page; do not use that flag yourself.

## Moving a project into the monitor (or mapping its work as a tree)

When the owner asks to move a project, tag or area from another list into the monitor, or to map a project's work, build the whole tree in the same turn. Never stop at one parent task and wait to be asked.

1. **Today's date first.** The system prompt gives it. Every deadline you set is today or later. Dates in an old plan that are already past are history: replan from today with one stated rule (for example one phase per day), write the rule in the parent's brief, and say the owner has to confirm it.
2. **Find the plan before you say there is none.** Look in the project folder and its documents repo for a status or next-steps file, a requirements list, a schedule, a formal model, a spec, a proposal, an issue list. The plan is often inside the proposal or model, not in a file called status. If the owner says it exists, look again. Name the places you searched.
3. **Find the real members**: `mon search WORDS --all` and the old list's search by tag and title, open and closed. Take the owner's word when it names a different thing than the tag.
4. **One home per task.** After the move the old task is only a pointer (one note and one log line naming the new id). Do not copy tasks to both sides, and do not move more than the area the owner named.
5. **Build the tree** in this shape: a parent for the project (deadline, tags, `dir` set with `update ID dir PATH`, a brief with links to the repo, spec, plan and old task); one child per phase or milestone, named as in the plan; under each phase one task per piece of work the plan names, using the plan's own ids (requirement, case, component). First of all, a task for whatever the plan depends on (an approved proposal or spec).
6. **Fill every task**: `--deadline`, `--tags`, and a brief with what, the tool or method the plan chose, the numbers and sizes it gives, the test that proves it, and what is still undecided. Quote the plan's own data; mark what you did not verify. `--who ai|human` only when you know who does it; if not, say so once and ask once.
7. **Chain it**: the first task, then phase after phase, then inside a phase by the plan's own dependency links (`--after A,B` on add, or `update ID after A,B`). Check each with `mon show ID` ("blocked by"). If the plan has a loop, break it at one edge and say which.
8. **Verify**: read every output (a failed `add` in a batch, such as a title over 80 characters, adds nothing and is easy to miss), then `mon tree` on the parent, `mon show` on a phase, a leaf and the first task, and `mon check`. Count the tasks against the plan.

## Which deliverable kind

Pick the kind by what the thing is. A wrong kind is a mistake the owner has to fix.

| The thing | Kind | Role |
|---|---|---|
| written document, PDF, spec, requirements table | `document` | `Document` |
| diagram, figure, drawing, screenshot (the rendered picture) | `image` | `Design picture` or `Screenshot proof` |
| source code, or a model written in a language | `code`, value `repo@commit` | `Code` |
| log, measurement, dataset, file of results | `data` | `Data` |
| a program the owner should try: a markdown file of numbered steps | `program`, value the file path | `Program` |
| output of a command | `command` | `Command output` |

- **A program is instructions, not code.** When the thing is something the owner can run or use, attach a `program` deliverable: a markdown file of numbered steps ("1. ...", the file must have a line starting `1.`), each step one command, key press or click plus the result the owner should see. Run every step yourself first and say so in the explanation. Code that cannot run alone (a library) says how to see it work, for example the test command. The source stays a separate `code` deliverable. The file is hashed like a document, so changing a step needs a new `record`.
- The source of a diagram (Mermaid, dot) is not a document: attach the rendered picture as an `image`.
- `code` needs a real commit (`git rev-parse --short HEAD`) in a clean repo. Attach the commit that holds the work, not whatever `HEAD` is later: check with `git show --stat COMMIT`.
- In the code the kind is the `Kind` enum in `src/deliverable.rs` (`parse`, `as_str`, `roles`), never a string; a new kind is a new variant and the compiler lists every `match` to fill in. A stored line with an unknown kind is refused.
- **Closed word sets are enums.** `word_enum!` in `src/words.rs` makes one from a list of words (`ALL`, `as_str`, `parse`, `Display`); use it for any fixed set, never a string constant or a `== "word"` compare. Done so far: deliverable `Kind`, `Status`, `Who` (`task.rs`), `Command` (`cli.rs`), and the event set in `event.rs` (`EventKind`, `State`, `ToolResult`, `Arm`). An `Event` holds a typed `Payload` per kind; only `line` and `parse` know the log's columns. Also enums since E29 to E31: the front-matter keys `Field` (`task.rs`; `Field::is_updatable` replaces the old `FIELDS` list and the `update` key check) and the sub-verbs `ChainVerb`, `DeliverableVerb` (`cli.rs`) and `DoVerb` (`rows.rs`). `tests/source_rules.rs` now reads the syntax tree with `syn` (E34 to E36; dev-dependencies `syn` and `proc-macro2`, vendored by Nix; after editing `Cargo.toml` run `devenv shell lock-crates`, the only step that reaches crates.io, to rewrite `Cargo.lock`). It allows no string compare or match arm on any enum word, no function over seven arguments or named `fixture`/`from_columns`, no one-letter function name, and counts one-letter local closures as a ratchet (22, only down). Still a string: the launch mode. Naming rules in the repo's `CLAUDE.md` ("How the Rust is written") are tests too: `Event::new(payload)` and `Payload::parse(kind, args)`, no `from_columns` or `fixture`; at most seven arguments, grouped in a struct (`NewTask`, `Launch`).
- Check the file exists and is newer than its source before attaching. Put no size, page count or "tests pass" in a title unless you measured it.
- Run `deliverable record ID N` for each one, then `show` the task and read the kinds. Setting `review` before the deliverables are recorded leaves the owner nothing to approve.
- A `command` deliverable must be the result of `mon proof-run ID REPO COMMAND` (a file that starts with `exit: 0`); `record` refuses plain command output. `proof-run` and `deliverable snapshot` title and explain the deliverable they add.

## What the owner reads, and the rules that follow

- **The deliverables page.** Clicking the DELIVERABLES tile of a task opens one FLAT list of the deliverables to review: the task's own and those of every descendant at every depth, each row naming its task, the ones not yet approved first, the whole list on one scrolling page (wheel, PageUp and PageDown, j and k follow the pick; capped at 200 rows, with a line saying so). One block is open at a time (opening another closes the first) and shows your five explanation lines with Open it and Approve it for that deliverable. Above the list is the task summary, always shown. The owner opens and approves there, so write the explanations and the summary for someone who did not do the work. **Opening:** the opener's stderr goes to `store/open.log` (the last opener only), never a pipe, so a viewer is not killed by SIGPIPE when the screen stops watching; "opened" means the opener started and had not failed within 700 ms, and a failure inside that time shows the first line of `open.log`.
- **One status per task, everywhere.** A task's status is the one stored in its file, parent or leaf. The task tree, the chain page, `show` and `search` all print that same value. Nothing is derived from the children, and a parent is never set `done` or `review` automatically; the chain page used to show a parent as the roll-up of its leaves, which made it disagree with the tree. If a parent looks wrong, its own status is what to set.
- **Read a status back.** After any `mon status ID ...` run `mon show ID` and read the `status:` line. Never put a `status` command in a batch you did not mean to change that task with; a stray `status 245 doing` once hid a finished task from the owner.
- **The task tile.** It is a full-width header at the top of the task page: the title, then `label  value` fields (status, who, priority, effort, deadline, tags, created, by, parent, after, baseline) in up to three columns, each value wrapped inside its column; parent and each `after` task show their title. On a screen under 30 rows tall it stays one column of rows among the other tiles.
- **The task health panel.** Five tiles under the task header on a screen 40 rows tall or more: Deliverables (attach, explain, record, approve, approved, with a bar of n of m), Schedule (by status: no deadline, start by, forecast, due, closed), Wait (who the task waits for: you in review, the agent when quiet over 4 h, nobody), Blocked (the first open `after` task), Agent run (tool calls ok over 24 h from events carrying the task id; unknown with none). A parent counts its descendants. Below 40 rows the linked `TASK HEALTH` rows still list a `Next:` step and one action per tile that is not ok. The panel never changes a status. Code: `src/taskhealth.rs`.
- **Screen search chips.** `/` takes `id:N` or `#N` (exactly that task, never tasks whose text mentions the number), `under:N` (that task and everything below it, a whole chain), plus `status:`, `who:`, `tag:`, `blocked`. A result row shows the id and title first, then `< ` and its parents. Tell the owner these when you point at a chain: "search `under:208`".
- **Input guard.** A task with a deliverable that has no explanation cannot be changed: `update`, `status`, `describe`, and `deliverable` add, edit, record, title and approve are all refused, naming the deliverable numbers. Exempt, so the block can always be lifted: `log`, `summary`, `deliverable explain`, `deliverable remove` (refused to agents). `deliverable add` explains first and titles second for this reason. Old tasks keep their unexplained deliverables and are blocked only when touched; fix one with `deliverable explain ID N WHAT WHY LOOK NOT STATUS`. A `program` deliverable needs the same five parts.
- **Open and approve only on the deliverables page.** The task page's DELIVERABLES tile lists them and links the page; keys `a`, `o`, `[` and `]` and clicking a row no longer open or approve there.
- **Colours are roles.** The code names what a thing is (`Col::Primary`, `Dim`, `Ok`, `Warn`, `Bad`, `Accent`, `Active`, `Review`), never a colour. `src/palette.rs` maps each role to a terminal code: ANSI defaults, or `role = value` lines (`#` and six hex digits, or a 256-colour number) from `$AGENT_MONITOR_COLORS`, else `$XDG_CONFIG_HOME/agent-monitor/colors`, else `~/.config/agent-monitor/colors`, so a Nix flake can generate the file from `colors.nix` and link it. A bad line is shown once and ignored. No hex colour may appear in `src` (a test checks). The schedule's per-task tints are data, not roles.
- **Roll-up.** A parent's deliverables are its descendants'. A parent needs no deliverable of its own to go to `review` or be done while deliverables exist anywhere below it. Its own deliverables, if it has any, are still checked and the owner approves them. A task with nothing of its own and nothing below it is still refused. A parent's done still waits for every child and stays the owner's act; nothing is set done automatically.
- **The two ways to write an explanation differ.** `deliverable add ... --explain 'a|b|c|d|status'` takes ONE `|`-joined string; `deliverable explain ID N WHAT WHY LOOK NOT STATUS` takes FIVE separate arguments. `summary ID GOAL DID RESULT CAVEAT SURPRISE DECIDE` takes six.

## Identity and root tasks

With no `AGENT_MONITOR_AGENT` set, every write is recorded as the owner's, and agents may not add root tasks. If the owner explicitly asks you to create a root or a whole tree, you may write it without the identity, but say in your reply that the writes are recorded as the owner's. Never drop the identity to get around a refusal.

## The loop for any piece of work

1. **Find or add the task.** `mon search WORDS` first. If the owner asked for the work and it has no task, place it as above. The title is at most 80 characters; the detail goes in the brief. Tasks you add are tagged `proposed` until the owner accepts them. Add a task when the work is real or planned with the owner, never as a placeholder.
2. **Start.** FIRST, before any other work on a task, link the session's folder: `cd <the folder this session started in> && mon work ID`. Every tool call the hooks record carries the linked task, and a parent's Agent run adds the tool calls of its children to its own. The link is per folder, so run it again each time you move to another task (one child to the next), and read it back with `mon work`. Then `mon status ID doing`. That also links the folder it runs in, but a command that cd'd elsewhere (into the monitor repo, say) links the wrong folder and the hooks keep the old task, so do not rely on it.
3. **Work.** Log what matters as you go: `mon log ID "what I built, what I did not verify"`.
4. **Attach the result.** Every deliverable needs a title, `--title 'Role: what it is'`, at most 80 characters after the role. The role is fixed by the kind, so the same thing is named the same way in every task: code `Code`; image `Design picture` (a drawing of what will be built) or `Screenshot proof` (the real program running); document `Document`; program `Program`; data `Data`; command `Command output`; link `Link`; recording `Recording`; decision `Decision`. Every deliverable also needs a five-part explanation, `--explain 'what it is|why I made it|look at|it does not show|status'`: each part 1 to 240 characters, no `|` or newline, the status starts with `current` or `superseded by deliverable N`. The owner reads these on the deliverables page, so write them for someone who did not do the work. Example: `mon deliverable add ID image /path/a.png --title 'Screenshot proof: chain page with 50 subtasks' --explain 'The real chain page|shows the 50-subtask case works|the minimap on the right|not the 500-subtask case|current'`. `mon deliverable explain ID N WHAT WHY LOOK NOT STATUS` writes or replaces one later (an explanation is not hashed, so it never undoes an approval). The task itself has a six-line summary, `mon summary ID GOAL DID RESULT CAVEAT SURPRISE DECIDE`, the owner reads first. A missing or bad explanation is refused and nothing is added. Examples: `mon deliverable add ID code /path/to/repo@<commit> --title 'Code: chain page minimap and loose list' --explain '...'`. A wrong role is refused and nothing is added. Name or rename one later: `mon deliverable title ID N 'Role: what'` (a title is not hashed, so it never undoes an approval). `show` and the screen print the title, with the kind and path after it. Then `mon deliverable record ID N` (N is the number it was given, starting at 0). If you change the file or commit afterwards, record it again; the owner cannot approve a changed deliverable. Also: `deliverable edit ID N VALUE` (keeps the title and the explanation; record it again), `deliverable remove ID N` (owner only), `deliverable snapshot ID REPO` (files and changed lines of a repo), `proof-run ID REPO COMMAND` (run a command as proof).
5. **Hand over.** `mon status ID review`. The monitor refuses review (for the owner too) unless the task has at least one deliverable and every deliverable is recorded, exists and is unchanged since it was recorded; the error says which. Attach and `record` first (step 4), and re-record after any later change. Say plainly in the log what was tested and what was not. The owner approves and closes it.

## Reading, cheaply

Use the smallest command that answers the question. Reading the whole tree costs tokens.

- `mon next [--parent ID]`: the one open AI leaf to work on next (a `hello` line, then one `next` line, or `none`).
- `mon search WORDS [--status S] [--who W] [--tags T] [--parent ID] [--dir PATH] [--rank] [--limit N] [--after N] [--all]`: paged JSON Lines; closed tasks are left out unless `--all` or `--status`. (In `search` and `rows`, `--after N` is the page cursor; in `add` it is the list of tasks to follow.)
- `mon show ID --json`: one task. `mon where TITLE` and `mon chain show ID`: see above.
- `mon context ID [--depth N] [--budget TOKENS]`: the packed context: the task, its ancestor goals, siblings, recent log. `--budget` makes it smaller (a value under 200 is raised to 200).
- `mon graph ID`: the structure around a task, read-only. `mon schedule [NOW]`: every open leaf with earliest and latest times in working hours, slack and the critical mark.
- `mon rows` and `mon do ID VERB ... --expect SEQ`: read the flat view, then write only if nothing changed since (a stale `seq` is refused). `seq` is the store's HEAD commit hash, a string: pass it back unchanged. `mon rows --limit N --after K` pages the task rows; the `page` row gives the next `K` or null. `do` has its own verbs and does not require a brief; prefer `add` for new tasks.
- `mon rows` prints the `queue`, `session` and `slo` rows only on the first page (no `--after`); later pages hold task rows.
- Statuses: `todo`, `next`, `doing`, `review`, `wait`, `handover`, `done`, `removed` (stored as `cancelled`; it needs `--reason`). An agent may set `doing`, `review` and `handover`; `todo`, `wait` and `done` are refused.
- `mon emit --agent A --session S [--task N] tool ok|failed|pending NAME` records a tool call: the result word comes before the tool name.
- `mon tree` and `mon list`: only when the owner asks for the whole picture.

## Other commands (owner and tooling; you rarely need them)

`check` (store consistency, warnings such as a leaf with no deliverable), `history ID`, `undo`, `sync`, `baseline` (stamp the forecast finish once), `sign` and `verify` (deliverable signatures, `sign ... seen-by` is owner only), `versions FILE` and `changes FILE N` (typst file history), `lineage SESSION|MODEL|PROVIDER`, `tokens`, `ask ID ask|act|discuss TEXT` (the owner's message to a session), `queue`, `sessions`, `emit` and `hook-config` (the Claude Code hook that feeds the monitor), `spike`, `web`. Old `chain add` and `chain list` records are no longer used by the chain page.

## A store two people edit

`scripts/install-store-sync STORE_DIR` puts a post-commit hook in the store's `.git`, so every commit, by `mon`, an agent or a person, starts `scripts/store-sync` in the background: pull with rebase, then push, retried when the other side pushed in between. A conflict is aborted, the committer's own work stays, and the marker `agentmon-sync-failed` stops further writes until it is fixed by hand. No network is not an error; the next commit or `store-sync STORE_DIR loop SECONDS` picks it up. Do not run `git push` by hand in such a store, and do not delete the hook. Test: `sh tests/store-sync.sh`.

## Honesty

- Mark what you checked and what you did not. "Built and tested" means you ran the tests and saw them pass. "Not tried by eye" is a valid and useful note.
- Do not claim a task is done. The owner decides; you set `review`.
- If a task has no description and you cannot tell what is wanted, reply with the question; do not guess.
