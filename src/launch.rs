use crate::config::Config;
use crate::context::{context, BUDGET_TOKENS, DEPTH};
use crate::task::Task;
use crate::tree;
use crate::util::fnv;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Ask,
    Act,
    /// Shape a node and its deliverable types: the agent may only add proposed child tasks.
    Discuss,
}

impl Mode {
    pub fn word(&self) -> &'static str {
        match self {
            Mode::Ask => "ask",
            Mode::Act => "act",
            Mode::Discuss => "discuss",
        }
    }

    pub fn next(&self) -> Mode {
        match self {
            Mode::Ask => Mode::Act,
            Mode::Act => Mode::Discuss,
            Mode::Discuss => Mode::Ask,
        }
    }
}

/// The opening question of a discussion on any node, container or leaf.
pub const DISCUSS_QUESTION: &str = "Discuss this node with me: what should it deliver, in which deliverable types, and how should it be split? Propose each change as a child task through the task command.";

pub enum Msg {
    Line(String),
    /// exit code, and a violation text when an ask-mode session changed files
    Done(i32, Option<String>),
}

/// The whole prompt of a stateless session: a fresh context text, the mode rule and the question.
/// Nothing from an earlier chat is carried, so renew is just calling this again.
pub fn prompt(all: &[Task], id: u32, mode: Mode, question: &str, now: &str) -> Result<String, String> {
    let ctx = context(all, id, DEPTH, now, BUDGET_TOKENS)?;
    let rule = match mode {
        Mode::Ask => "Mode ask: reply only. Do not change any file and do not run the task command to write. The task folder and the working directory are checked afterwards.",
        Mode::Act => "Mode act: work only this leaf. You may write its deliverable, run its proof and use the task command under the agent write rule; re-read the deliverable paths above instead of trusting a summary.",
        Mode::Discuss => "Mode discuss: talk it through, then propose only through the task command: add child tasks of this node, each is marked proposed and nothing applies until the owner accepts it. Do not change any file in the working directory.",
    };
    Ok(format!("{ctx}\n{rule}\nFor more than this text you may run the read-only task command `graph {id}` (parents, children, blockers and what a task blocks); it writes nothing.\n\nQuestion or instruction:\n{question}\n"))
}

/// Hash of every file under the given folders (not .git, .devenv or target), to compare before and after an ask.
pub fn fingerprint(dirs: &[PathBuf]) -> String {
    fn walk(p: &Path, out: &mut Vec<(String, String)>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if [".git", ".devenv", "target"].contains(&name.as_str()) {
                continue;
            }
            if path.is_dir() {
                walk(&path, out);
            } else if let Ok(b) = std::fs::read(&path) {
                out.push((path.to_string_lossy().into(), fnv(&b)));
            }
        }
    }
    let mut files = Vec::new();
    for d in dirs {
        walk(d, &mut files);
    }
    files.sort();
    fnv(files.iter().map(|(p, h)| format!("{p}={h}\n")).collect::<String>().as_bytes())
}

/// Folders an ask must leave unchanged: the task folder and the leaf's working directory when it has one.
pub fn watched(root: &Path, t: &Task) -> Vec<PathBuf> {
    let mut v = vec![root.join("tasks")];
    if let Some(d) = t.get("dir").filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d));
    }
    v
}

/// What `spawn` needs to start a session on one task. `agent` None means the configured default.
pub struct Launch<'a> {
    pub agent: Option<&'a str>,
    pub root: &'a Path,
    pub all: &'a [Task],
    pub id: u32,
    pub mode: Mode,
    pub question: &'a str,
    pub now: &'a str,
}

/// Start a fresh session through the agent's call template and stream its lines. Never writes into a running session and
/// never stops one; the only thing started here is a new process that reads its prompt from the environment.
pub fn spawn(cfg: &Config, request: Launch, tx: Sender<Msg>) -> Result<String, String> {
    let Launch { agent, root, all, id, mode, question, now } = request;
    let (name, template) = cfg.agent(agent);
    let t = tree::find(all, id).ok_or(format!("no task {id}"))?;
    let text = prompt(all, id, mode, question, now)?;
    let mut dirs = watched(root, t);
    if mode == Mode::Discuss {
        dirs.remove(0); // proposals land in the task folder
    }
    let before = fingerprint(&dirs);
    let cwd = t.get("dir").filter(|d| !d.is_empty() && Path::new(d).is_dir()).map(PathBuf::from).unwrap_or_else(|| root.to_path_buf());
    // ask mode runs as an agent assigned to no task, so the agent write rule refuses every task change
    let who = format!("{name}:{}", if mode == Mode::Ask { 0 } else { id });
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(&template)
        .current_dir(cwd)
        .env("AGENT_MONITOR_PROMPT", &text)
        .env("AGENT_MONITOR_STORE", root)
        .env("AGENT_MONITOR_TASK", id.to_string())
        .env("AGENT_MONITOR_MODE", mode.word())
        .env("AGENT_MONITOR_AGENT", who)
        .env("AGENT_MONITOR_HARNESS", &name)
        .env("AGENT_MONITOR_SESSION", format!("m{}", crate::util::minutes(now).unwrap_or(0)))
        .env("AGENT_MONITOR_MODEL", cfg.models.iter().find(|m| m.0 == name).map(|m| m.1.as_str()).unwrap_or(""))
        .env("AGENT_MONITOR_CONTEXT", fnv(text.as_bytes()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {name}: {e}"))?;
    let (out, err) = (child.stdout.take(), child.stderr.take());
    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        let tx2 = tx.clone();
        let h = err.map(|e| std::thread::spawn(move || BufReader::new(e).lines().map_while(Result::ok).for_each(|l| drop(tx2.send(Msg::Line(l))))));
        if let Some(o) = out {
            for l in BufReader::new(o).lines().map_while(Result::ok) {
                let _ = tx.send(Msg::Line(l));
            }
        }
        if let Some(h) = h {
            let _ = h.join();
        }
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let violation = (mode != Mode::Act && fingerprint(&dirs) != before).then(|| "ASK MODE VIOLATION: the session changed files in the task folder or the working directory".to_string());
        let _ = tx.send(Msg::Done(code, violation));
    });
    Ok(name)
}

/// Starts an opener on `path` with its error output written to the file `log` (the last opener's stderr, truncated each time).
/// Never a pipe: a pipe nobody reads is closed when the Child is dropped, and a viewer such as st then dies of SIGPIPE on its next write to stderr.
pub(crate) fn spawn_opener_logging_stderr(cmd: &str, path: &str, log: &Path) -> std::io::Result<std::process::Child> {
    let stderr = std::fs::File::create(log).map_or_else(|_| Stdio::null(), Stdio::from);
    Command::new("sh").arg("-c").arg(format!("{cmd} \"$AGENT_MONITOR_OPEN\"")).env("AGENT_MONITOR_OPEN", path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(stderr).spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn an_opener_that_writes_to_stderr_after_the_monitor_stopped_watching_stays_alive() {
        let dir = fresh("opener-stderr");
        let (file, log, marker) = (dir.join("doc.md"), dir.join("open.log"), dir.join("doc.md.alive"));
        // like st: runs a while, then complains on stderr, then does its real work (here: touch a marker)
        let opener = "sh -c 'sleep 1; echo late-complaint >&2; touch \"$1.alive\"' opener";
        let child = spawn_opener_logging_stderr(opener, file.to_str().unwrap(), &log).unwrap();
        drop(child); // the screen returns from open() and drops the Child
        for _ in 0..50 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(marker.exists(), "the opener died on its stderr write (SIGPIPE) instead of finishing");
        assert!(std::fs::read_to_string(&log).unwrap().contains("late-complaint"), "stderr goes to open.log");
    }

    fn fresh(name: &str) -> PathBuf {
        let d = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("tasks")).unwrap();
        d
    }

    fn task_text(id: u32, log: &str) -> String {
        format!("---\nid: {id}\ntitle: T{id}\nstatus: doing\nparent: \nafter: \nwho: ai\ncreated: 2026-12-24 08:00\n---\nbrief\n\n## Log\n{log}")
    }

    fn run(cfg: &Config, root: &Path, mode: Mode) -> (Vec<String>, i32, Option<String>) {
        let all = vec![Task::parse(&task_text(1, "")).unwrap()];
        let (tx, rx) = channel();
        spawn(cfg, Launch { agent: None, root, all: &all, id: 1, mode, question: "why?", now: "2026-12-24 09:00" }, tx).unwrap();
        let mut lines = vec![];
        loop {
            match rx.recv().unwrap() {
                Msg::Line(l) => lines.push(l),
                Msg::Done(c, v) => return (lines, c, v),
            }
        }
    }

    #[test]
    fn ask_mode_leaves_files_unchanged() {
        let root = fresh("ask_unchanged");
        std::fs::write(root.join("tasks/0001.md"), task_text(1, "")).unwrap();
        // the demo agent only prints the prompt: nothing changes
        let (lines, code, v) = run(&Config::default(), &root, Mode::Ask);
        assert_eq!(code, 0);
        assert!(lines.iter().any(|l| l.starts_with("leaf 1: T1")) && lines.iter().any(|l| l.contains("Mode ask")));
        assert_eq!(v, None);
        // an agent that writes a file in the task folder is caught by comparison
        let cfg = Config::parse("agent.bad = echo x > tasks/new.txt");
        let (_, _, v) = run(&cfg, &root, Mode::Ask);
        assert!(v.unwrap().contains("ASK MODE VIOLATION"));
        // act mode may write: no violation is reported
        let (_, _, v) = run(&Config::parse("agent.w = echo y > tasks/new2.txt"), &root, Mode::Act);
        assert_eq!(v, None);
    }

    #[test]
    fn discuss_any_node_builds_context_and_applies_nothing_until_accepted() {
        use crate::store::{Actor, Store};
        let root = fresh("discuss");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        // node 1 is a container with a child; the prompt is built for it as for any leaf
        let parent = task_text(1, "").replace("who: ai\n", &format!("who: ai\ndir: {}\n", work.display()));
        std::fs::write(root.join("tasks/0001.md"), &parent).unwrap();
        std::fs::write(root.join("tasks/0002.md"), task_text(2, "").replace("parent: \n", "parent: 1\n")).unwrap();
        let all = vec![Task::parse(&parent).unwrap(), Task::parse(&task_text(2, "").replace("parent: \n", "parent: 1\n")).unwrap()];
        let p = prompt(&all, 1, Mode::Discuss, DISCUSS_QUESTION, "2026-12-24 09:00").unwrap();
        assert!(p.starts_with("context for 1") && p.contains("Mode discuss") && p.contains(DISCUSS_QUESTION));
        // the agent proposes through the task command: a child under the node, marked proposed, status todo
        let me = Actor::Agent { name: "claude".into(), assigned: 1 };
        assert!(Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&root).status().unwrap().success());
        let s = Store::open(root.clone());
        let id = s.add(&me, crate::store::NewTask { title: "Draft the report", parent: Some(1), who: crate::task::Who::Ai, ..Default::default() }, "2026-12-24 09:00").unwrap();
        let t = s.get(id).unwrap();
        assert!(t.tags().contains(&"proposed") && t.get("status") == Some("todo"));
        // and nothing else: it cannot mark the node done
        assert!(s.set_status(&me, 1, crate::status::Status::Done, "", "2026-12-24 09:05").is_err());
        // discuss may write the task folder but a changed working directory is a violation
        let (_, _, v) = run(&Config::parse("agent.w = echo y > tasks/n.txt"), &root, Mode::Discuss);
        assert_eq!(v, None);
        let (tx, rx) = channel();
        let cfg = Config::parse(&format!("agent.x = echo y > {}/f.txt", work.display()));
        spawn(&cfg, Launch { agent: None, root: &root, all: &all, id: 1, mode: Mode::Discuss, question: "q", now: "2026-12-24 09:00" }, tx).unwrap();
        let v = loop {
            if let Msg::Done(_, v) = rx.recv().unwrap() {
                break v;
            }
        };
        assert!(v.unwrap().contains("ASK MODE VIOLATION"));
    }

    #[test]
    fn renew_starts_fresh_pack() {
        let before = vec![Task::parse(&task_text(1, "- [2026-12-24 08:30] old step\n")).unwrap()];
        let after = vec![Task::parse(&task_text(1, "- [2026-12-24 08:30] old step\n- [2026-12-24 09:30] new step\n")).unwrap()];
        let a = prompt(&before, 1, Mode::Act, "go", "2026-12-24 09:00").unwrap();
        let b = prompt(&after, 1, Mode::Act, "go", "2026-12-24 10:00").unwrap();
        assert!(!a.contains("new step") && b.contains("new step") && b.contains("generated 2026-12-24 10:00"));
        // a prompt is the context plus the mode rule plus the question and carries no chat history
        assert!(b.starts_with("context for 1") && b.ends_with("go\n"));
    }

    #[test]
    fn no_running_session_write_path() {
        // the launcher is the only place that starts a process for an agent; nothing writes to a session's input or kills one
        let src = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap();
        for f in src.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "rs")) {
            let text = std::fs::read_to_string(f.path()).unwrap();
            let body = text.split("#[cfg(test)]").next().unwrap();
            for bad in [".kill()", "stdin.take()", "ChildStdin", "TIOCSTI", "send-keys"] {
                assert!(!body.contains(bad), "{:?} contains {bad}", f.path());
            }
        }
    }
}
