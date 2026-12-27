# agent-monitor

Task and agent monitoring screen, plus the task command. Tasks are plain files in a git folder; agents write to them through one command and a person reviews on the screen.

## Install (Linux)

Needed: a Rust toolchain (`rustc` and `cargo`, with a C linker such as gcc, which most distribution Rust packages bring in), `git`, and `ssh-keygen` from OpenSSH. The program has no crate dependencies, so building downloads nothing. Tested on Arch Linux and NixOS.

Optional:
- `typst`, or `latexmk` with the `xcolor` and `ulem` LaTeX packages, for the changes view of document deliverables.
- `jq`, for `scripts/hooks.sh`.
- `xdg-open`, or your own opener (see `agent-monitor.conf` below), to open deliverables.
- `vim`, `nvim` or `emacs`, for the editor clients in `editor/`.

```
git clone <url of this repository> agent-monitor
cd agent-monitor
cargo build --release
```

The program is `target/release/agent-monitor`. `./mon` builds the debug program when the source changed and runs it on the store in `./store` (or `$AGENT_MONITOR_STORE`).

A store is a git folder. Make one and add a first task:

```
git init -q -b main ~/agent-store
export AGENT_MONITOR_STORE=~/agent-store
target/release/agent-monitor add "First task" --who human --root --brief "what it is and why"
target/release/agent-monitor
```

## Try it by hand

`bash scripts/demo.sh` builds the program and opens it on a small demo store in `data/demo` (delete that folder to start over). The step by step flow, with what you should see, is in `DEMO.md`. With Nix, `devenv shell try` does the same.

`scripts/dummy-store.sh` makes a bigger made-up store (chains, a handover, a review, deliverables, sessions waiting) in a new folder:

```
scripts/dummy-store.sh target/release/agent-monitor ~/agent-demo
AGENT_MONITOR_STORE=~/agent-demo target/release/agent-monitor
```

Keys (press `?` in the program for the full list):

| Key | Does |
|---|---|
| `n` `t` | Now view (the needs-you queue and sessions), Tasks view |
| `j` `k`, arrows, mouse wheel | move |
| `Enter` | Now: why this row is here. Tasks: focus pane (medium and narrow terminals) |
| `c` | Now: the cause behind a row |
| `x` `r` `w` `d` | doing, review, wait, done (done is refused until every deliverable is valid and approved) |
| `[` `]` `a` | pick a deliverable, approve it (the prompt names it and its hash) |
| `:` | prompt line: `Tab` switches ask and act, `Enter` starts a fresh session with the leaf's context |
| `R` | renew: a new session from a fresh context |
| `+` `X` `p` `o` | add a child task, remove with a reason, run a proof command, open a deliverable |
| `/` | search; chips `status:` `who:` `pic:NAME` (the person in charge) `tag:` `id:N` or `#N` (exactly that task) `under:N` (that task and all below it) `blocked` |
| `m` `H` | focus pane size, show or hide done tasks |
| `q` | quit |

`NO_COLOR=1` turns colour off; every state still has a glyph and a word. Times are UTC.

## Use it on a real store

Any git repository with `tasks/NNNN.md` files works, for example the store that `scripts/dummy-store.sh` makes:

```
AGENT_MONITOR_STORE=/path/to/store target/release/agent-monitor
```

`agent-monitor` with no arguments opens the screen; with arguments it is the task command (`list`, `tree`, `show`, `add`, `status`, `deliverable`, `proof-run`, `context`, `sync`, `check`, `queue`, `sessions`, `--json` on the reading ones). Changes are commits in the store.

`agent-monitor.conf` in the store folder sets the agents the prompt line can start, the openers and the jump command; the demo store shows the format. Start a real agent by adding one line, for example `agent.claude = claude -p "$AGENT_MONITOR_PROMPT"`.

## Settings: user, store and local files

Settings are read from three files, each after the one before it, so the later file wins for a single value (`label`, `workdir`) and for any name it repeats (`open.pdf`, `agent.claude`, `store.team`); everything it does not repeat is kept.

| Layer | File | Holds | In git |
|---|---|---|---|
| user, every store on this machine | `~/.config/agent-monitor/agent-monitor.conf` (`$XDG_CONFIG_HOME` is honoured; `$AGENT_MONITOR_CONFIG` names another file, empty means none) | openers, agents, key bindings, the list of stores | no, it is outside every store |
| store, shared | `agent-monitor.conf` in the store folder | what the people sharing the store agree on (build commands, `store_name`) | yes |
| local, this machine and this store | `agent-monitor.local.conf` in the store folder | `workdir`, your own overrides | no: add it to the store's `.gitignore` |

To set it up, create the user file once and put your openers there, so every store opens documents the same way:

```
mkdir -p ~/.config/agent-monitor
cat > ~/.config/agent-monitor/agent-monitor.conf <<'EOF'
open.pdf = okular
open.md = xdg-open
agent.claude = claude -p "$AGENT_MONITOR_PROMPT"
EOF
```

A store you share needs no openers of its own: the people who clone it use their own user file. `agent-monitor` says "no opener for ..." when none of the three files has one for that file type.

## Share a store with someone else

A store is a git folder, so two people share it through any git remote. Use a private repository: the tasks, logs and notes live in it.

1. One person adds the remote and pushes: `git -C /path/to/store remote add origin <url>`, then `agent-monitor sync`.
2. The other clones it: `git clone <url> /path/to/store`, then sets `AGENT_MONITOR_STORE` to that folder.
3. Take turns. Run `agent-monitor sync` before you start writing and again when you finish. `sync` pulls fast-forward only and then pushes; it never merges.

If both of you write before syncing, the second `sync` is refused ("not possible to fast-forward") and writes stop. Task numbers can collide in that case, so keep the remote's version and add your change again:

```
git -C /path/to/store fetch origin
git -C /path/to/store reset --hard origin/main
agent-monitor sync
```

Tested with two clones of one store on Arch Linux, through a bare repository.

### Where the files are on each machine

File deliverables in a shared store are stored as paths relative to a working folder, and each person says where that folder is on their machine. Put one line in `agent-monitor.local.conf` inside the store folder (it is read after `agent-monitor.conf` and must stay out of git, so add it to the store's `.gitignore`):

```
workdir = ~/work/project
```

`AGENT_MONITOR_WORKDIR=~/work/project` does the same for one shell and wins over the file. Without either, relative paths are looked up inside the store folder. A deliverable whose file you do not have stays listed with its title, explanation and recorded hash; `record`, `check` and approving it report the missing file instead of guessing.

## Several stores

Give each store a name in `agent-monitor.conf` (`store_name = main`) and list the others (`store.team = ~/work/team-store`, or in `agent-monitor.local.conf` for this machine only). Then:

- `agent-monitor stores` lists them with their task counts, and `agent-monitor --store team list` (or any command) runs on one of them.
- On the screen, `g` then `o` opens the Stores page: every store with its counts and the tasks waiting for you; Enter on "Open this store" switches to it. Like tmux sessions, `)` and `(` open the next and previous store, and `g` then `w` opens a numbered menu.
- `agent-monitor export 12 --to team` copies task 12 and everything under it into the other store, ids kept; `--move` (the owner only) removes the originals and leaves a pointer task. Absolute paths under `--base` (default: the `workdir`) are written relative. A tree that is linked to tasks outside it is refused, and so is an id that already exists in the destination.

## Make blocked agents visible (the spike)

A permission wait is not written into the agent's transcript, so the queue needs the Claude Code hooks:

```
AGENT_MONITOR_STORE=/path/to/store target/release/agent-monitor hook-config
```

prints a settings block; merge it into the Claude Code settings. After that a permission prompt shows as BLOCKED with the command it asked. This has not yet been seen in a real session: the first real wait closes the spike.

## Colours

The screen names colours by role: `primary`, `dim`, `ok`, `warn`, `bad`, `accent`, `active`, `review`. With no file each role is the terminal's own ANSI colour. To set them, write `role = value` lines (`#` plus six hex digits, or a 256-colour number) to `$AGENT_MONITOR_COLORS`, else `$XDG_CONFIG_HOME/agent-monitor/colors`, else `~/.config/agent-monitor/colors`. A role left out keeps its default; a bad line is shown on start and ignored. The per-task tints of the schedule are data, not roles.

## Tests

`cargo test` runs the whole suite; it fetches two dev crates from crates.io, and the document tests need `typst` and `latexmk` (see Install). `cargo clippy --all-targets`. With Nix: `devenv shell -- cargo test`.

## Licence and credits

MIT, see `LICENSE`. `.claude/skills/rust-skills` is a copy of the open-source [rust-skills](https://github.com/leonardomso/rust-skills) (MIT, by leonardomso) with its own `LICENSE`. `.claude/skills/rust-rules` adds this project's Rust rules on top of it. `.agents/skills` is a symlink to `.claude/skills`, so Claude Code and other agents read the same skills.
