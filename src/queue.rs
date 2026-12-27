use crate::deliverable::Deliverable;
use crate::event::{Event, EventKind, Payload, State, ToolResult};
use crate::pace::{self, TaskState};
use crate::status::Status;
use crate::store::Store;
use crate::task::Task;
use crate::tree;
use crate::util::minutes;
use std::path::Path;

/// Fact values: ctx_limit_pct, loop_repeat_calls, failing_window, failing_floor_pct, failing_evidence_n, progress_gap_min.
pub const CTX_LIMIT: u32 = 85;
pub const LOOP_REPEAT: usize = 3;
pub const FAILING_WINDOW: usize = 20;
pub const FAILING_FLOOR_PCT: usize = 80;
pub const FAILING_MIN_CALLS: usize = 5; // shortcut: judge the rate only after five calls; tune on real sessions
pub const FAILING_EVIDENCE: usize = 3;
pub const GAP_MIN: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub agent: String,
    pub host: String,
    pub task: Option<u32>,
    pub state: State,
    pub since: String,
    pub last: String,
    pub detail: String,
    pub pending: String,
    pub ctx: Option<u32>,
    pub ended: bool,
    pub name: String, // what the owner or the agent called this session; empty until named
    pub tools: Vec<(bool, String)>, // (ok, name + argument) of finished calls
    pub calls: Vec<String>,         // name + argument of every started call, in order
}

/// Replay the log into one record per session; the log is the only truth.
pub fn sessions(events: &[Event]) -> Vec<Session> {
    let mut out: Vec<Session> = Vec::new();
    // an arm event is the owner's key press on a chain, not a session
    for e in events.iter().filter(|e| !e.is(EventKind::Arm)) {
        let i = match out.iter().position(|s| s.id == e.session) {
            Some(i) => i,
            None => {
                out.push(Session { id: e.session.clone(), agent: e.agent.clone(), host: e.host.clone(), task: e.task, state: State::Idle, since: e.time.clone(), last: e.time.clone(), detail: String::new(), pending: String::new(), ctx: None, ended: false, name: String::new(), tools: vec![], calls: vec![] });
                out.len() - 1
            }
        };
        let s = &mut out[i];
        s.last = e.time.clone();
        s.task = e.task.or(s.task);
        // /clear ends a session and goes on under the same id: any real event after an end brings it back (the done state written with the end does not)
        if !e.is(EventKind::End) && !(e.state() == Some(State::Done)) {
            s.ended = false;
        }
        match &e.payload {
            Payload::State { state, detail } => {
                if s.state != *state {
                    s.since = e.time.clone();
                }
                s.state = *state;
                s.detail = detail.clone();
            }
            Payload::Tool { result: ToolResult::Pending, name, detail } => {
                s.pending = format!("{name} {detail}").trim().to_string();
                s.calls.push(s.pending.clone());
            }
            Payload::Tool { result, name, detail } => {
                s.tools.push((*result == ToolResult::Ok, format!("{name} {detail}").trim().to_string()));
                s.pending.clear();
            }
            Payload::Usage { percent } => s.ctx = Some(*percent),
            Payload::End => s.ended = true,
            Payload::Name { name } => s.name = name.trim().to_string(),
            Payload::Start { .. } | Payload::Turn | Payload::Progress { .. } | Payload::Launch { .. } | Payload::Open { .. } | Payload::Arm { .. } => {}
        }
    }
    out.sort_by(|a, b| b.last.cmp(&a.last));
    out
}

pub const ACT: u8 = 3;
pub const WARN: u8 = 2;
pub const INFO: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: &'static str,
    pub sev: u8,
    pub cost: u8,
    pub age_min: i64,
    pub title: String,
    pub evidence: String,
    pub trigger: &'static str,
    pub action: &'static str,
    pub task: Option<u32>,
    pub session: Option<String>,
}

fn age(now: i64, since: &str) -> i64 {
    minutes(since).map(|s| (now - s).max(0)).unwrap_or(0)
}

fn last_touch(t: &Task) -> String {
    t.log_lines().last().and_then(|l| l.get(3..19)).map(String::from).or_else(|| t.get("created").map(String::from)).unwrap_or_default()
}

/// The needs-you queue for the kinds the task store and the hook events can feed: BLOCKED, ASKS, STUCK, FAILING,
/// CONTEXT, STALLED, VERIFY, PROPOSED, NOPROOF and SLIPPING.
/// BLIND is not built: it needs a collector heartbeat, and hook events are silent while an agent waits. Ordered by severity, then cost of delay, then age.
pub fn derive(all: &[Task], root: &Path, events: &[Event], now: &str) -> Vec<Item> {
    let n = minutes(now).unwrap_or(0);
    let mut out: Vec<Item> = Vec::new();
    let ix = tree::Index::new(all);
    let title = |id: Option<u32>| id.and_then(|i| ix.find(i)).map(|t| t.title().to_string()).unwrap_or_default();
    let ss = sessions(events);
    for s in ss.iter().filter(|s| !s.ended) {
        let who = format!("{} {}", s.agent, s.id.chars().take(8).collect::<String>());
        let mk = |kind, sev, cost, trigger, evidence: String, action| Item { kind, sev, cost, age_min: age(n, &s.since), title: format!("{who} {}", title(s.task)).trim().to_string(), evidence: crate::util::redact(&evidence), trigger, action, task: s.task, session: Some(s.id.clone()) };
        match s.state {
            State::Waiting => out.push(mk("BLOCKED", ACT, 3, "agent waits on a permission prompt", if s.pending.is_empty() { s.detail.clone() } else { s.pending.clone() }, "jump")),
            State::Asking => out.push(mk("ASKS", ACT, 3, "agent asked a question", s.detail.lines().next().unwrap_or("").to_string(), "jump")),
            _ => {}
        }
        if s.calls.len() >= LOOP_REPEAT && s.calls[s.calls.len() - LOOP_REPEAT..].iter().all(|c| *c == s.calls[s.calls.len() - 1]) {
            out.push(mk("STUCK", WARN, 2, "identical calls in a row", format!("{} x{}", s.calls[s.calls.len() - 1], LOOP_REPEAT), "jump"));
        }
        let recent = &s.tools[s.tools.len().saturating_sub(FAILING_WINDOW)..];
        let bad = recent.iter().filter(|t| !t.0).count();
        if recent.len() >= FAILING_MIN_CALLS && (recent.len() - bad) * 100 < FAILING_FLOOR_PCT * recent.len() {
            let errs: Vec<&str> = recent.iter().rev().filter(|t| !t.0).take(FAILING_EVIDENCE).map(|t| t.1.as_str()).collect();
            out.push(mk("FAILING", WARN, 2, "tool success below the floor", errs.join("; "), "jump"));
        }
        if let Some(c) = s.ctx.filter(|c| *c > CTX_LIMIT) {
            out.push(mk("CONTEXT", WARN, 1, "context above the limit", format!("{c}% of context"), "renew hint"));
        }
        if s.state == State::Working && n - minutes(&s.last).unwrap_or(n) > GAP_MIN {
            out.push(mk("STALLED", WARN, 2, "agent active and no progress", format!("last event {}", s.last), "jump"));
        }
    }
    for t in all {
        let st = t.status();
        let id = Some(t.id());
        let mk = |kind, sev, cost, trigger, evidence: String, action| Item { kind, sev, cost, age_min: age(n, &last_touch(t)), title: t.title().to_string(), evidence: crate::util::redact(&evidence), trigger, action, task: id, session: None };
        if st == Ok(Status::Review) {
            let ds = Store::deliverables(t).unwrap_or_default();
            let ev = if ds.is_empty() { "no deliverable listed".to_string() } else { ds.iter().map(|d| format!("{}{}", d.label(), if d.is_approved() { " approved" } else { "" })).collect::<Vec<_>>().join("; ") };
            out.push(mk("VERIFY", WARN, 2, "a leaf is in review", ev, "focus, approve, done"));
        }
        if t.tags().contains(&"proposed") && st != Ok(Status::Cancelled) && st != Ok(Status::Done) {
            out.push(mk("PROPOSED", INFO, 1, "an agent added a task", format!("by {}", t.get("by").unwrap_or("?")), "accept or remove"));
        }
        if st == Ok(Status::Done) {
            let ds = Store::deliverables(t).unwrap_or_default();
            let bad: Vec<String> = ds.iter().filter_map(|d: &Deliverable| d.check(root).err()).collect();
            if !ds.is_empty() && !bad.is_empty() {
                out.push(mk("NOPROOF", ACT, 3, "a done task has an invalid deliverable", bad.join("; "), "reopen, run proof, open it"));
            }
        }
        if !matches!(st, Ok(Status::Done) | Ok(Status::Cancelled)) && ix.has_children(t.id()) {
            // containers carry the pace state; leaves are judged through their container
            match pace::state_in(&ix, t, now) {
                TaskState::Act => out.push(mk("SLIPPING", ACT, 2, "projected to miss the deadline", format!("deadline {}", t.get("deadline").unwrap_or("")), "jump, next step")),
                TaskState::Warn => out.push(mk("SLIPPING", WARN, 1, "pace under the plan", format!("deadline {}", t.get("deadline").unwrap_or("")), "jump, next step")),
                _ => {}
            }
        }
    }
    out.sort_by(|a, b| b.sev.cmp(&a.sev).then(b.cost.cmp(&a.cost)).then(b.age_min.cmp(&a.age_min)).then(a.kind.cmp(b.kind)).then(a.title.cmp(&b.title)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(time: &str, session: &str, kind: &str, a: &str, b: &str, detail: &str) -> Event {
        Event::new(time, "h", "claude", session, None, Payload::parse(kind, [a, b, detail]).unwrap())
    }

    #[test]
    fn queue_replay_blocked() {
        let root = Path::new(".");
        let mut log = vec![
            event("2026-12-24 10:00", "s1", "start", ".", "", ""),
            event("2026-12-24 10:01", "s1", "state", "working", "", ""),
            event("2026-12-24 10:02", "s1", "tool", "pending", "Bash", "rm -rf build"),
            event("2026-12-24 10:02", "s1", "state", "waiting", "", "Claude needs your permission to use Bash"),
        ];
        let q = derive(&[], root, &log, "2026-12-24 10:05");
        assert_eq!(q.len(), 1);
        assert_eq!((q[0].kind, q[0].sev, q[0].age_min), ("BLOCKED", ACT, 3));
        assert_eq!(q[0].evidence, "Bash rm -rf build", "the evidence is the command that asked");
        // the owner approves in the agent: the call finishes and the row clears
        log.push(event("2026-12-24 10:06", "s1", "tool", "ok", "Bash", ""));
        log.push(event("2026-12-24 10:06", "s1", "state", "working", "", ""));
        assert!(derive(&[], root, &log, "2026-12-24 10:07").is_empty());
        // a question outranks nothing else here, and an ended session leaves the queue
        log.push(event("2026-12-24 10:08", "s1", "state", "asking", "", "Which branch?\nsecond line"));
        let q = derive(&[], root, &log, "2026-12-24 10:09");
        assert_eq!((q[0].kind, q[0].evidence.as_str()), ("ASKS", "Which branch?"));
        log.push(event("2026-12-24 10:10", "s1", "end", "", "", ""));
        assert!(derive(&[], root, &log, "2026-12-24 10:11").is_empty());
    }

    #[test]
    fn the_latest_name_event_names_the_session() {
        let log = vec![event("2026-12-24 10:00", "s1", "name", "store design", "", ""), event("2026-12-24 10:01", "s1", "name", "store design v2", "", "")];
        assert_eq!(sessions(&log)[0].name, "store design v2");
        assert!(crate::event::Payload::parse("name", [" ", "", ""]).is_err(), "an empty name is refused");
    }

    #[test]
    fn a_session_that_goes_on_after_an_end_is_live_again() {
        // /clear ends the session and the same id carries on
        let log = vec![
            event("2026-12-24 10:00", "s1", "state", "working", "", ""),
            event("2026-12-24 10:01", "s1", "end", "", "", ""),
            event("2026-12-24 10:01", "s1", "state", "done", "", ""),
        ];
        assert!(sessions(&log)[0].ended, "the end and its done state leave it ended");
        let mut log = log;
        log.push(event("2026-12-24 10:02", "s1", "state", "working", "", ""));
        assert!(!sessions(&log)[0].ended, "a later working state brings it back");
    }

    #[test]
    fn order_is_severity_then_cost_then_age_and_loops_fire() {
        let root = Path::new(".");
        let mut log = vec![event("2026-12-24 10:00", "a", "state", "working", "", ""), event("2026-12-24 10:00", "b", "state", "asking", "", "q")];
        for _ in 0..3 {
            log.push(event("2026-12-24 10:01", "a", "tool", "pending", "Read", "f.rs"));
        }
        for i in 0..6 {
            log.push(event("2026-12-24 10:02", "a", "tool", if i < 4 { "failed" } else { "ok" }, "Bash", "x"));
        }
        log.push(event("2026-12-24 10:03", "a", "usage", "90", "", ""));
        let kinds: Vec<&str> = derive(&[], root, &log, "2026-12-24 10:04").iter().map(|i| i.kind).collect();
        assert_eq!(kinds, ["ASKS", "FAILING", "STUCK", "CONTEXT"]);
    }
}
