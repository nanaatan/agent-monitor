use crate::deliverable::Kind;
use std::io::Write;
use std::path::Path;

/// One fact about one session, one tab-separated line in `events/<host>.log`.
/// What it says is a typed `Payload`, one variant per kind; only `line` and `parse` know the file's columns kind, a, b, detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub time: String,
    pub host: String,
    pub agent: String,
    pub session: String,
    pub task: Option<u32>,
    pub payload: Payload,
}

crate::word_enum!(
    /// What an event says (the `kind` column).
    EventKind { Start => "start", State => "state", Turn => "turn", Tool => "tool", Usage => "usage", Progress => "progress", Launch => "launch", Open => "open", End => "end", Arm => "arm", Name => "name" }
);
crate::word_enum!(
    /// A session's state.
    State { Working => "working", Waiting => "waiting", Asking => "asking", Idle => "idle", Done => "done", Error => "error" }
);
crate::word_enum!(
    /// How a tool call went.
    ToolResult { Pending => "pending", Ok => "ok", Failed => "failed" }
);
crate::word_enum!(
    /// Whether a chain is armed.
    Arm { On => "on", Off => "off" }
);

/// The content of an event, by kind. The file stores it in the columns a, b and detail (see `columns`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    Start { cwd: String },
    State { state: State, detail: String },
    Turn,
    Tool { result: ToolResult, name: String, detail: String },
    /// Context used, percent of the window.
    Usage { percent: u32 },
    Progress { done: u32, total: u32 },
    /// A session launched on a task: the mode word, the agent, and who asked (the owner's key or an armed chain's tag).
    Launch { mode: String, agent: String, by: String },
    /// The owner opened a deliverable: its kind and value.
    Open { kind: Kind, value: String },
    End,
    Arm { arm: Arm },
    Name { name: String },
}

impl Payload {
    pub fn kind(&self) -> EventKind {
        match self {
            Payload::Start { .. } => EventKind::Start,
            Payload::State { .. } => EventKind::State,
            Payload::Turn => EventKind::Turn,
            Payload::Tool { .. } => EventKind::Tool,
            Payload::Usage { .. } => EventKind::Usage,
            Payload::Progress { .. } => EventKind::Progress,
            Payload::Launch { .. } => EventKind::Launch,
            Payload::Open { .. } => EventKind::Open,
            Payload::End => EventKind::End,
            Payload::Arm { .. } => EventKind::Arm,
            Payload::Name { .. } => EventKind::Name,
        }
    }

    /// The three text values the log stores after the kind: the reverse of `parse`.
    pub fn args(&self) -> [String; 3] {
        let s = |x: &str| x.to_string();
        match self {
            Payload::Start { cwd } => [s(cwd), String::new(), String::new()],
            Payload::State { state, detail } => [s(state.as_str()), String::new(), s(detail)],
            Payload::Turn | Payload::End => [String::new(), String::new(), String::new()],
            Payload::Tool { result, name, detail } => [s(result.as_str()), s(name), s(detail)],
            Payload::Usage { percent } => [percent.to_string(), String::new(), String::new()],
            Payload::Progress { done, total } => [done.to_string(), total.to_string(), String::new()],
            Payload::Launch { mode, agent, by } => [s(mode), s(agent), s(by)],
            Payload::Open { kind, value } => [s(kind.as_str()), String::new(), s(value)],
            Payload::Arm { arm } => [s(arm.as_str()), String::new(), String::new()],
            Payload::Name { name } => [s(name), String::new(), String::new()],
        }
    }

    /// Build the payload of a kind from the file's columns, refusing what no reader understands.
    pub fn parse(kind: &str, args: [&str; 3]) -> Result<Payload, String> {
        let [a, b, detail] = args;
        let kind = EventKind::parse(kind).ok_or_else(|| format!("unknown event kind: {kind}"))?;
        let num = |s: &str| s.parse::<u32>().map_err(|_| format!("not a number: {s}"));
        Ok(match kind {
            EventKind::Start => Payload::Start { cwd: a.into() },
            EventKind::State => Payload::State { state: State::parse(a).ok_or_else(|| format!("unknown state: {a}"))?, detail: detail.into() },
            EventKind::Turn => Payload::Turn,
            EventKind::Tool => match ToolResult::parse(a) {
                Some(result) if !b.is_empty() => Payload::Tool { result, name: b.into(), detail: detail.into() },
                _ => return Err("tool needs ok|failed|pending and a name".into()),
            },
            EventKind::Usage => {
                let percent = num(a)?;
                if percent > 100 {
                    return Err("usage is a context percent, 0 to 100".into());
                }
                Payload::Usage { percent }
            }
            EventKind::Progress => {
                let (done, total) = (num(a)?, num(b)?);
                if done > total {
                    return Err("progress done is more than total".into());
                }
                Payload::Progress { done, total }
            }
            EventKind::Launch => Payload::Launch { mode: a.into(), agent: b.into(), by: detail.into() },
            EventKind::Open => Payload::Open { kind: Kind::parse(a)?, value: detail.into() },
            EventKind::End => Payload::End,
            EventKind::Arm => Payload::Arm { arm: Arm::parse(a).ok_or("arm needs on or off and a task")? },
            EventKind::Name if a.trim().is_empty() => return Err("name needs a text".into()),
            EventKind::Name => Payload::Name { name: a.into() },
        })
    }
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

impl Event {
    pub fn new(time: &str, host: &str, agent: &str, session: &str, task: Option<u32>, payload: Payload) -> Event {
        Event { time: time.into(), host: host.into(), agent: agent.into(), session: session.into(), task, payload }
    }

    pub fn kind(&self) -> EventKind {
        self.payload.kind()
    }

    pub fn is(&self, k: EventKind) -> bool {
        self.kind() == k
    }

    /// The session state of a `state` event.
    pub fn state(&self) -> Option<State> {
        match &self.payload {
            Payload::State { state, .. } => Some(*state),
            _ => None,
        }
    }

    /// The result of a `tool` event.
    pub fn tool_result(&self) -> Option<ToolResult> {
        match &self.payload {
            Payload::Tool { result, .. } => Some(*result),
            _ => None,
        }
    }

    /// The tool a `tool` event is about, and what it was given (the command, file or pattern).
    pub fn tool_call(&self) -> Option<(&str, &str)> {
        match &self.payload {
            Payload::Tool { name, detail, .. } => Some((name, detail)),
            _ => None,
        }
    }

    /// Context percent of a `usage` event.
    pub fn usage(&self) -> Option<u32> {
        match self.payload {
            Payload::Usage { percent } => Some(percent),
            _ => None,
        }
    }

    pub fn line(&self) -> String {
        let t = self.task.map(|t| t.to_string()).unwrap_or_default();
        let [a, b, d] = self.payload.args();
        [&self.time, &self.host, &self.agent, &self.session, &t, &self.kind().as_str().to_string(), &a, &b, &d]
            .iter()
            .map(|f| clean(f))
            .collect::<Vec<_>>()
            .join("\t")
    }

    pub fn parse(line: &str) -> Option<Event> {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 9 {
            return None;
        }
        Payload::parse(f[5], [f[6], f[7], f[8]]).ok().map(|p| Event::new(f[0], f[1], f[2], f[3], f[4].parse().ok(), p))
    }

    /// Malformed input is refused so the log only holds facts the readers understand (the payload is typed, so only the envelope is left to check).
    pub fn validate(&self) -> Result<(), String> {
        if self.agent.is_empty() || self.session.is_empty() {
            return Err("agent and session are required".into());
        }
        if crate::util::minutes(&self.time).is_none() {
            return Err(format!("bad time: {}", self.time));
        }
        if self.is(EventKind::Arm) && self.task.is_none() {
            return Err("arm needs on or off and a task".into());
        }
        Ok(())
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "local".into())
}

/// Append one event to this host's log. The log is private data, so it is kept out of git.
pub fn append(root: &Path, e: &Event) -> Result<(), String> {
    e.validate()?;
    let dir = root.join("events");
    std::fs::create_dir_all(&dir).map_err(|er| er.to_string())?;
    let name: String = e.host.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{name}.log"))).map_err(|er| er.to_string())?;
    // one write call per line so parallel emitters never interleave inside a line
    f.write_all(format!("{}\n", e.line()).as_bytes()).map_err(|er| er.to_string())?;
    ignore_events(root);
    Ok(())
}

fn ignore_events(root: &Path) {
    let Ok(p) = crate::git::run_git(root, &["rev-parse", "--git-path", "info/exclude"]) else { return };
    let p = root.join(p);
    let cur = std::fs::read_to_string(&p).unwrap_or_default();
    if !cur.lines().any(|l| l.trim() == "events/") {
        let _ = std::fs::create_dir_all(p.parent().unwrap_or(root));
        let _ = std::fs::write(&p, format!("{cur}{}events/\n", if cur.is_empty() || cur.ends_with('\n') { "" } else { "\n" }));
    }
}

/// All events of all hosts in time order, and the number of lines that were skipped.
/// A line without its newline (a writer killed mid-line) and a corrupt line are skipped, never fatal.
pub fn load(root: &Path) -> (Vec<Event>, usize) {
    let (mut out, mut bad) = (Vec::new(), 0);
    let Ok(rd) = std::fs::read_dir(root.join("events")) else { return (out, 0) };
    let mut files: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    files.sort();
    for p in files {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        let complete = text.rfind('\n').map(|i| &text[..=i]).unwrap_or("");
        if complete.len() < text.len() {
            bad += 1;
        }
        for l in complete.lines() {
            match Event::parse(l) {
                Some(e) => out.push(e),
                None => bad += 1,
            }
        }
    }
    out.sort_by(|a, b| a.time.cmp(&b.time)); // stable: file order breaks ties
    (out, bad)
}

/// The text of a JSON string value for `key`, first occurrence anywhere. Enough for the flat hook payloads.
pub fn json_get(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let mut from = 0;
    while let Some(i) = text[from..].find(&pat) {
        let rest = text[from + i + pat.len()..].trim_start();
        from += i + pat.len();
        let Some(rest) = rest.strip_prefix(':') else { continue };
        let Some(rest) = rest.trim_start().strip_prefix('"') else { continue };
        let mut out = String::new();
        let mut it = rest.chars();
        while let Some(c) = it.next() {
            match c {
                '"' => return Some(out),
                '\\' => match it.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'u' => {
                        let h: String = it.by_ref().take(4).collect();
                        out.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('?'));
                    }
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        return None;
    }
    None
}

/// Map one Claude Code hook payload (read from stdin by `emit --claude-hook`) to events.
/// Permission waits are only visible through the Notification hook; the transcript does not record them.
pub fn from_claude_hook(json: &str, now: &str, host: &str, task: Option<u32>) -> Result<Vec<Event>, String> {
    let get = |k| json_get(json, k).unwrap_or_default();
    let (name, session) = (get("hook_event_name"), get("session_id"));
    if session.is_empty() || name.is_empty() {
        return Err("hook payload needs session_id and hook_event_name".into());
    }
    let ev = |p: Payload| Event::new(now, host, "claude", &session, task, p);
    let state = |state: State, detail: &str| ev(Payload::State { state, detail: detail.into() });
    let tool = get("tool_name");
    let detail = ["command", "file_path", "pattern", "url"].iter().map(|k| get(k)).find(|v| !v.is_empty()).unwrap_or_default();
    let msg = get("message");
    let call = |result: ToolResult, detail: &str| ev(Payload::Tool { result, name: tool.clone(), detail: detail.into() });
    Ok(match name.as_str() {
        "SessionStart" => vec![ev(Payload::Start { cwd: get("cwd") }), state(State::Idle, "")],
        "UserPromptSubmit" => vec![state(State::Working, "")],
        "PreToolUse" => vec![call(ToolResult::Pending, &detail)],
        "PostToolUse" => vec![call(ToolResult::Ok, ""), state(State::Working, "")],
        "PostToolUseFailure" => vec![call(ToolResult::Failed, &detail)],
        "Notification" => {
            let ty = get("notification_type");
            let low = msg.to_lowercase();
            if ty == "permission_prompt" || (ty.is_empty() && low.contains("permission")) {
                vec![state(State::Waiting, &msg)]
            } else if ty == "elicitation_dialog" {
                vec![state(State::Asking, &msg)]
            } else if ty == "idle_prompt" || (ty.is_empty() && low.contains("waiting for your input")) {
                vec![state(State::Idle, &msg)]
            } else {
                vec![]
            }
        }
        "Stop" => vec![ev(Payload::Turn), state(State::Idle, "")],
        "SessionEnd" => vec![ev(Payload::End), state(State::Done, "")],
        _ => vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_round_trip_and_validation() {
        let e = Event::new("2026-12-24 10:00", "h", "claude", "s1", Some(7), Payload::State { state: State::Waiting, detail: "needs\tpermission".into() });
        let back = Event::parse(&e.line()).unwrap();
        assert_eq!(back.payload, Payload::State { state: State::Waiting, detail: "needs permission".into() });
        assert!(e.validate().is_ok());
        // every kind survives the file's columns
        for p in [
            Payload::Start { cwd: "/x".into() },
            Payload::Turn,
            Payload::Tool { result: ToolResult::Failed, name: "Bash".into(), detail: "ls".into() },
            Payload::Usage { percent: 42 },
            Payload::Progress { done: 3, total: 5 },
            Payload::Launch { mode: "act".into(), agent: "claude".into(), by: "owner key".into() },
            Payload::Open { kind: Kind::Code, value: "r@abc1234".into() },
            Payload::End,
            Payload::Arm { arm: Arm::On },
            Payload::Name { name: "main".into() },
        ] {
            let ev = Event::new("2026-12-24 10:00", "h", "a", "s", Some(1), p.clone());
            assert_eq!(Event::parse(&ev.line()).map(|e| e.payload), Some(p));
        }
        for bad in [("state", "sleeping", ""), ("tool", "ok", ""), ("usage", "101", ""), ("progress", "5", "3"), ("open", "bogus", ""), ("bogus", "", "")] {
            assert!(Payload::parse(bad.0, [bad.1, bad.2, ""]).is_err(), "{bad:?}");
        }
        assert!(Event::new("nope", "h", "a", "s", None, Payload::Turn).validate().is_err());
        assert!(Event::new("2026-12-24 10:00", "h", "a", "s", None, Payload::Arm { arm: Arm::On }).validate().is_err(), "arm needs a task");
    }

    #[test]
    fn hook_payloads_map_to_waits() {
        let pre = r#"{"session_id":"s1","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"rm -rf \"x\""}}"#;
        let ev = from_claude_hook(pre, "2026-12-24 10:00", "h", None).unwrap();
        assert_eq!(ev[0].payload, Payload::Tool { result: ToolResult::Pending, name: "Bash".into(), detail: "rm -rf \"x\"".into() });
        let note = r#"{"session_id":"s1","hook_event_name":"Notification","notification_type":"permission_prompt","message":"Claude needs your permission to use Bash"}"#;
        let ev = from_claude_hook(note, "2026-12-24 10:00", "h", None).unwrap();
        assert_eq!(ev[0].state(), Some(State::Waiting));
        assert!(from_claude_hook("{}", "2026-12-24 10:00", "h", None).is_err());
    }
}
