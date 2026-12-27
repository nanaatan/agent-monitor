# Demonstration flow

About ten minutes. Start with a fresh demo store:

```
cd agent-monitor
rm -rf data/demo               # only if you want to start over
bash scripts/demo.sh
```

Each step says what to press and what you should see. Every step was run in a
real terminal session (a pty) before this was written, except step 9 (it opens
a window) and Part 5 (it needs your own Claude session).

## Part 1: the queue (Now view)

The demo has two fake agents: `demo-one` is waiting for permission to run a
command, `demo-two` asked a question. Nothing is really blocked.

1. **Look at the screen.** The header says `[demo]`: this store holds
   made-up data. Top right says `■ ACT 4 need you`. Four rows:
   `ASKS`, `BLOCKED`, `VERIFY`, `CONTEXT`. Red `■` means act, yellow `▲` means
   warn. Below, a `sessions` list with the two agents.
2. **`Enter` on the ASKS row.** A drawer answers why the row is there: the
   rule, the evidence (the question), how long it has waited. `Esc` closes it.
3. **`c`.** The cause: which session, which host, its last events. Symptoms
   come first, causes are one key away.
4. **`j`, then `Enter` on BLOCKED.** The evidence is `Bash rm -rf build`: the
   exact command the agent is waiting on. This is what a permission wait looks
   like when the hook is installed (Part 5).
5. **`J`.** No jump command is configured, so it copies the agent's directory
   to the clipboard and says so. Put a `jump = ...` line in
   `agent-monitor.conf` to open the agent's terminal instead.
6. **`y`.** Copies the full text of the selected row, nothing cut off. For
   mouse selection, press `Z`: it turns mouse reporting off so the terminal
   selects text itself, and `Z` again turns it back on. (Shift+drag also
   works while it is on.)

## Part 2: tasks, deliverables and the done gate (Tasks view)

7. **`Esc`, then `2` (or `t`).** The task tree over the whole width: `Ship the
   report` with four children, status glyph and word on every row (`◉ doing`,
   `◈ review`, `○ todo`), `A` or `H` for agent or human. **Open and close
   children:** `Space` toggles the selected task, `h` closes it (on a closed
   task or a leaf it goes up to the parent), `l` opens it; `Left` and `Right`
   do the same. You can also click the `▾` or `▸` marker. **`Enter` opens the
   full page of the task** (fields, brief, log, deliverables, sessions, the
   agent reply, and links to its other pages); `Esc` comes back to the tree.
8. **`j` to `Write chapter one`, then `Enter`.** The page shows its
   deliverable: `document chapter1.md`, `valid, not approved` and a hash.
   `Esc` returns to the tree.
9. **`o`.** Opens the deliverable with the opener for `.md` (the demo config
   says `xdg-open`; change `open.md` in
   `.devenv/state/demo/agent-monitor.conf`). Opening is recorded and never
   approves.
10. **`d`.** Refused: `not approved by the owner`. A task cannot be done until
    every deliverable is valid and you approved it. There is no force key.
11. **`a`.** The bottom line names the deliverable and its hash and asks.
    **`y`** approves. The log line in the pane records it.
12. **`d` again.** Works: `status set`. The task leaves the list (done tasks
    are hidden; `H` shows them). The cursor is now on `Write chapter two`.
13. **`a`, `y`, `d` on `Write chapter two`** (it is in review). The container
    `Ship the report` still cannot be done while its other children are open;
    select it and try `d`.

## Part 3: ask, act and sessions

14. **`:`, type a question, `Enter`.** Starts a fresh session on this task
    with the minimum context. The demo agent only prints what it was given, so
    you see exactly the context an agent would get: ancestors, the leaf, its
    deliverables, the last log lines, blockers, siblings. The reply streams
    onto the task page, which opens by itself; long lines wrap. `Tab` before
    `Enter` switches to `act` mode.
15. **`R`.** Renew: a new session from a fresh context, not a summary of the
    old chat.
16. **`/`, type `status:todo`.** Search filters as you type; chips are
    `status:` `who:` `tag:` `blocked`. Each result shows its path to the root.
    `Enter` focuses it, `Esc` closes.
17. **More keys.** `+` adds a child task, `p` runs a proof command (try
    `echo ok`; its output, exit status, time and commit become a deliverable),
    `X` removes a task with a reason (nothing is deleted), `?` lists all
    keys, `q` quits.
18. **Pages and jumps.** `1` is the Health tab: a box for each indicator with
    its budget; `j` and `k` pick one, `Enter` opens its page (symptoms, causes,
    runbook, actions). On any page `j` `k` move between links, `Enter` or a
    second click follows one, `Esc` goes back, and `g` then a letter jumps
    (`s` sessions, `h` hosts, `e` events, `d` schedule, `c` config, `p`
    provenance, `a` proposed tasks). The Chain page arms and disarms a chain:
    arming is your key press, it launches one ai leaf at a time through the same
    launch, stops at the first human leaf, review, an ACT alert or after eight
    leaves, and every launch is logged as `armed chain N`. On a terminal under
    80 columns, renew and arm show their plan and wait for `y`, and approve is
    refused. Text that looks like a secret is masked in the queue.

## Part 4: change anything from the screen

You never have to leave the screen to change a task. Press `?` at any time:
it lists the keys that work on what is selected.

19. **`;` the command line.** Type `update @ deadline 2027-01-05` and press
    `Enter`. `@` is the selected task, `marked` is every marked task. Any task
    command works: `show @`, `history @`, `check`, `sync`. Output longer than
    a line opens an overlay (`j` `k` scroll, `Esc` closes). `Up` recalls an
    earlier line, `Tab` completes. A command that fails keeps its line so you
    can fix it.
20. **`e` edits a field.** A menu lists title, deadline, effort, priority,
    tags, who, after, parent and scheduled. Pick a letter and the current
    value is already in the input. Arrows, `Home`, `End`, `Delete` and
    `Ctrl-U` edit it. **`E`** edits the brief in your `$EDITOR`.
21. **`s` sets any status**, also on a done task. `X` removes with a reason.
22. **`+` child, `=` sibling, `#` root.** A short form asks title, who (`a`
    or `h`), effort and deadline; `Enter` skips an optional field.
23. **`M` moves a task.** Type to find the new parent and press `Enter`, or
    `Tab` to make it a root task. A move under itself or under one of its own
    children is refused.
24. **`D` deliverables.** Add one (pick its type, then its value), record it
    again, edit its value, or remove it. Removing or editing clears the
    approval.
25. **`v` marks a task.** Then `x`, `r`, `w`, `d`, `s`, `M` and `marked` in
    the command line act on every marked task. `Esc` clears the marks.
26. **`u` undoes the last change** with a new revert commit, only if the last
    commit is agent-monitor's own. `L` lists the history of the task.
27. **Bind your own key.** In `agent-monitor.conf` write
    `key.W = status @ wait`. A key the screen already uses is refused with a
    message that names it.
28. **Refusals say what to do.** Press `d` on a task that has no deliverable:
    the red line ends with `Next: add one with D, then a`. It stays until you
    press `Esc`.

## Part 5: a real blocked agent (needs your Claude)

The queue sees a real permission wait only through a Claude Code hook; the
transcript does not record it.

1. Run `hook-config` to print a settings block:
   ```
   AGENT_MONITOR_STORE=<your store> \
     target/release/agent-monitor \
     hook-config
   ```
2. Merge it into your Claude Code settings.
3. Start Claude, trigger a permission prompt, and watch the `BLOCKED` row
   appear with the command. If it does not, tell me what you saw; this is the
   one thing still unproven.

To start a real agent from the prompt line, add
`agent.claude = claude -p "$AGENT_MONITOR_PROMPT"` to `agent-monitor.conf` and
set `default_agent = claude`.
