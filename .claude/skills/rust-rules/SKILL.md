---
name: rust-rules
description: Rules for writing Rust in the agent monitor (naming, enums for fixed word sets, argument structs). Use before editing any .rs file in this repo, with the general rust-skills for performance and idiom.
---

# Rust rules for the agent monitor

`tests/source_rules.rs` checks these in `cargo test`, on the syntax tree read with `syn` (a Nix-vendored dev-dependency; after changing `Cargo.toml` run `devenv shell lock-crates`); the general idiom and performance rules are in the `rust-skills` skill.

- **A fixed set of words is an enum** made with `word_enum!` (`src/words.rs`): `Status`, `Who`, `Kind`, `Command`, `EventKind`, `State`, `ToolResult`, `Arm`, `Field` (task front-matter keys), `ChainVerb`, `DeliverableVerb`, `DoVerb`. Never a string constant, a `== "word"` compare or a `"word" =>` match arm; the test allows none.
- **Name a function for what it does**, not for its input or its test habit. `Event::new(payload)` builds from typed data. `Payload::parse(kind, args)` reads text and returns a `Result`. Banned: `from_columns`, `fixture`. A test calls the real function with `.unwrap()`.
- **At most seven arguments.** Group more in a struct (`NewTask`, `Launch`); never `allow(clippy::too_many_arguments)`.
- **Typed over text.** Keep text only at the edge (the log file, the command line); inside, pass enums and structs. A match on an enum has no `_` arm unless the rest really is one case.
- **No helper named by one letter** (`t`, `ev`, `n`): say what it makes. Functions are checked hard; local closures `let x = |..|` are a ratchet (22 now, only down). Closure parameters and loop variables may stay short.
- **Tools and files:** use the Read, Edit and Write tools, not `perl` or `sed -i`; run the whole `cargo test` before `review`.

## Lessons from a post mortem: the opener window that vanished

What happened: pressing `o` on a document opened `st -e emacs`, the window closed half a second later, and the screen said "opened successfully". `open()` spawned the opener with `stderr(Stdio::piped())`, waited 700 ms, saw it still running and returned. Returning dropped the `Child`, which closed the read end of the pipe; `st` then wrote its normal `erresc` line to stderr, got SIGPIPE and died. Nothing was logged because the monitor has no panic or crash log, so it took a hidden X display and a pipe experiment to find it. The fix sends the opener's stderr to `store/open.log` (`launch::spawn_opener_logging_stderr`).

- **A child's output is never `Stdio::piped()` unless a reader lives as long as the child** (a thread draining to EOF). Otherwise send it to a file or `Stdio::null()`. A dropped `Child` does not kill the process, but it does close its pipes.
- **A child that is still running is not a success.** Say only what was seen ("started", not "opened"); a check window of 700 ms proves nothing about what happens at 1 s. Keep the exit code and stderr where they can be read afterwards.
- **Test the late failure.** Spawn helpers get a test where the child misbehaves after the check window (writes to stderr after 1 s and must still finish). Prove the test: put the old behaviour back, see it fail with its message, then restore the fix.
- **One place starts processes:** `src/launch.rs`. Do not spawn in `ui.rs`; `tests/store.rs` forbids file creation there on purpose (the screen writes no task files), and moving the code to its owner is the fix, not renaming the call.
- **A crash with no log is a bug of its own.** Reproduce headless first (a virtual X display, a pseudo-terminal), never from the owner's screen; never close or kill anything on the owner's session to test.
