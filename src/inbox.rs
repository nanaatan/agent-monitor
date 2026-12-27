//! The owner's messages to a running agent, one small file per inbox in the store's git folder (never in `tasks/`).
//! An inbox belongs to a task (`7`) or to one chosen session (`s-<session id>`); the message always names its task.
//! The screen cannot type into a running session. So ask and act write here, and a Claude Code hook in that
//! session reads the file the next time the agent works and shows the agent the text. No session is started.
use crate::git::{run_git, R};
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct Msg {
    pub time: String,
    pub mode: String,
    pub task: u32,
    pub text: String,
}

/// The inbox of one session, chosen by the owner in the screen.
pub fn session_key(session: &str) -> String {
    format!("s-{}", session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>())
}

fn dir(root: &Path) -> R<PathBuf> {
    let rel = run_git(root, &["rev-parse", "--git-path", "agentmon-inbox"])?;
    let d = root.join(rel.trim());
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

/// Queue a message in inbox `key` (a task id or a `session_key`) about task `task`. `mode` is ask, act or discuss.
pub fn send(root: &Path, key: &str, task: u32, mode: &str, text: &str, now: &str) -> R<()> {
    let line = format!("{now}\t{mode}\t{task}\t{}\n", text.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', " "));
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir(root)?.join(format!("{key}.in"))).map_err(|e| e.to_string())?;
    f.write_all(line.as_bytes()).map_err(|e| e.to_string())
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (c, it.clone().next()) {
            ('\\', Some('n')) => {
                out.push('\n');
                it.next();
            }
            ('\\', Some('\\')) => {
                out.push('\\');
                it.next();
            }
            _ => out.push(c),
        }
    }
    out
}

fn read(root: &Path, key: &str) -> R<Vec<Msg>> {
    let p = dir(root)?.join(format!("{key}.in"));
    let text = std::fs::read_to_string(&p).unwrap_or_default();
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\t');
            Some(Msg { time: f.next()?.into(), mode: f.next()?.into(), task: f.next()?.parse().ok()?, text: unescape(f.next()?) })
        })
        .collect())
}

/// How many messages wait in inbox `key`.
pub fn pending(root: &Path, key: &str) -> usize {
    read(root, key).map(|m| m.len()).unwrap_or(0)
}

/// Hand over every waiting message of inbox `key` and clear it, so each message is shown to the agent once.
pub fn take(root: &Path, key: &str) -> R<Vec<Msg>> {
    let msgs = read(root, key)?;
    if !msgs.is_empty() {
        let d = dir(root)?;
        let done = d.join(format!("{key}.delivered"));
        let old = std::fs::read_to_string(&done).unwrap_or_default();
        let add: String = msgs.iter().map(|m| format!("{}\t{}\t{}\t{}\n", m.time, m.mode, m.task, m.text.replace('\n', "\\n"))).collect();
        std::fs::write(&done, format!("{old}{add}")).map_err(|e| e.to_string())?;
        std::fs::remove_file(d.join(format!("{key}.in"))).map_err(|e| e.to_string())?;
    }
    Ok(msgs)
}

/// The text the agent is shown: who wrote, what each mode allows, and the command to answer with.
pub fn for_agent(msgs: &[Msg]) -> String {
    let id = msgs.first().map_or(0, |m| m.task);
    let mut s = format!("agentmon: the owner wrote to you about task {id} while you work.\n");
    for m in msgs {
        let rule = match m.mode.as_str() {
            "act" => "you may change this task's own work as asked",
            "discuss" => "propose child tasks only, change nothing else",
            _ => "answer only, change no file",
        };
        let about = if m.task == id { String::new() } else { format!(" (about task {})", m.task) };
        s.push_str(&format!("- [{} {}]{about} {} ({rule})\n", m.time, m.mode, m.text));
    }
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "agent-monitor".into());
    let store = std::env::var("AGENT_MONITOR_STORE").map(|s| format!("AGENT_MONITOR_STORE={s} ")).unwrap_or_default();
    s.push_str(&format!("Answer with: {store}AGENT_MONITOR_AGENT=<your name>:{id} {exe} reply {id} \"your answer\"\n"));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str) -> PathBuf {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(".devenv/state/{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run_git(&d, &["init", "-q", "-b", "main"]).unwrap();
        d
    }

    #[test]
    fn a_message_is_delivered_once_and_keeps_newlines_and_backslashes() {
        let d = repo("inbox");
        assert_eq!(pending(&d, "7"), 0);
        send(&d, "7", 7, "ask", "why is it\nslow? a\\b\tc", "2026-12-25 10:00").unwrap();
        send(&d, "7", 7, "act", "shorten the title", "2026-12-25 10:01").unwrap();
        send(&d, "8", 8, "ask", "other task", "2026-12-25 10:02").unwrap();
        assert_eq!(pending(&d, "7"), 2);
        let m = take(&d, "7").unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].text, "why is it\nslow? a\\b c", "newline and backslash survive, a tab becomes a space");
        assert_eq!((m[1].mode.as_str(), pending(&d, "7"), pending(&d, "8")), ("act", 0, 1), "taken once; another task is untouched");
        assert!(take(&d, "7").unwrap().is_empty(), "nothing is delivered twice");
        let text = for_agent(&m);
        assert!(text.contains("answer only") && text.contains("you may change") && text.contains(" reply 7 ") && text.contains("AGENT_MONITOR_AGENT=<your name>:7"), "{text}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_message_to_one_session_reaches_only_that_session_and_names_its_task() {
        let d = repo("inbox-session");
        let (a, b) = (session_key("aaa-1"), session_key("bbb-2"));
        send(&d, &a, 15, "ask", "from the picker", "2026-12-25 10:00").unwrap();
        assert_eq!((pending(&d, &a), pending(&d, &b), pending(&d, "15")), (1, 0, 0));
        let m = take(&d, &a).unwrap();
        assert_eq!((m[0].task, take(&d, &a).unwrap().len(), take(&d, &b).unwrap().len()), (15, 0, 0), "once, and not to the other session");
        assert!(for_agent(&m).contains("about task 15"));
        assert_eq!(session_key("a/../b c"), "s-abc", "unsafe characters are dropped");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Tell the monitor which task the agent working in `cwd` is on. The hooks of every session in that folder then carry the task,
/// so the session shows up on the task and ask reaches it. `None` clears the link.
pub fn link(root: &Path, cwd: &str, id: Option<u32>) -> R<()> {
    let d = root.join(run_git(root, &["rev-parse", "--git-path", "agentmon-work"])?.trim());
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let f = d.join(crate::util::fnv(cwd.as_bytes()));
    match id {
        Some(id) => std::fs::write(&f, format!("{cwd}\t{id}\n")).map_err(|e| e.to_string()),
        None => {
            let _ = std::fs::remove_file(&f);
            Ok(())
        }
    }
}

/// The task linked to exactly this folder, if any.
pub fn linked(root: &Path, cwd: &str) -> Option<u32> {
    let rel = run_git(root, &["rev-parse", "--git-path", "agentmon-work"]).ok()?;
    let text = std::fs::read_to_string(root.join(rel.trim()).join(crate::util::fnv(cwd.as_bytes()))).ok()?;
    let (dir, id) = text.trim().split_once('\t')?;
    (dir == cwd).then(|| id.parse().ok()).flatten()
}

fn socket_file(root: &Path, session: &str) -> R<PathBuf> {
    let d = root.join(run_git(root, &["rev-parse", "--git-path", "agentmon-socket"])?.trim());
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.join(session_key(session)))
}

/// Remember the socket a session reported in its own hook (the path only, never the token).
pub fn set_socket(root: &Path, session: &str, path: &str) -> R<()> {
    let f = socket_file(root, session)?;
    if std::fs::read_to_string(&f).is_ok_and(|old| old == path) {
        return Ok(());
    }
    std::fs::write(f, path).map_err(|e| e.to_string())
}

/// The socket of a session, if its hook ever reported one.
pub fn socket_of(root: &Path, session: &str) -> Option<String> {
    std::fs::read_to_string(socket_file(root, session).ok()?).ok().filter(|p| !p.is_empty())
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn a_session_socket_is_remembered_by_session_and_unknown_sessions_have_none() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(".devenv/state/socket-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run_git(&d, &["init", "-q", "-b", "main"]).unwrap();
        assert_eq!(socket_of(&d, "s1"), None);
        set_socket(&d, "s1", "/run/user/1000/cc-socks/9.sock").unwrap();
        set_socket(&d, "s1", "/run/user/1000/cc-socks/9.sock").unwrap();
        assert_eq!((socket_of(&d, "s1").as_deref(), socket_of(&d, "s2")), (Some("/run/user/1000/cc-socks/9.sock"), None));
        set_socket(&d, "s1", "/run/user/1000/cc-socks/10.sock").unwrap();
        assert_eq!(socket_of(&d, "s1").as_deref(), Some("/run/user/1000/cc-socks/10.sock"), "a restarted session reports a new path");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_links_to_one_task_until_cleared() {
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(".devenv/state/link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run_git(&d, &["init", "-q", "-b", "main"]).unwrap();
        assert_eq!(linked(&d, "/work/a"), None);
        link(&d, "/work/a", Some(5)).unwrap();
        link(&d, "/work/b", Some(9)).unwrap();
        assert_eq!((linked(&d, "/work/a"), linked(&d, "/work/b")), (Some(5), Some(9)));
        link(&d, "/work/a", Some(6)).unwrap();
        assert_eq!(linked(&d, "/work/a"), Some(6), "a new link replaces the old one");
        link(&d, "/work/a", None).unwrap();
        assert_eq!((linked(&d, "/work/a"), linked(&d, "/work/b")), (None, Some(9)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
