//! The task health panel: five tiles for one task, computed from what the monitor already has.
//! The panel only reports and names an action; it never changes a status. A parent is measured over itself and its descendants.
use crate::event::{Event, EventKind, ToolResult};
use crate::health::{transitions, Verdict};
use crate::status::Status;
use crate::store::Store;
use crate::task::Task;
use crate::tree;
use crate::util::minutes;
use std::path::Path;

const REVIEW_WAIT_H: i64 = 24;
const QUIET_H: i64 = 4;
const AGENT_OK_PCT: u32 = 95;

/// What a tile's row can do: every one is a place the screen already has.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Deliverables,
    Task(u32),
    Deadline,
    None,
}

#[derive(Debug, Clone)]
pub struct HTile {
    pub name: &'static str,
    /// The lifecycle step the tile is in, for example "explain" or "approve".
    pub mode: &'static str,
    /// Counted progress, only where something is counted.
    pub bar: Option<(u32, u32)>,
    pub line: String,
    pub verdict: Verdict,
    pub act: Act,
    /// The action in words, for the row under the tiles.
    pub todo: String,
}

fn tile(name: &'static str, mode: &'static str, bar: Option<(u32, u32)>, line: impl Into<String>, verdict: Verdict, act: Act, todo: impl Into<String>) -> HTile {
    HTile { name, mode, bar, line: line.into(), verdict, act, todo: todo.into() }
}

fn subtree(all: &[Task], id: u32) -> Vec<u32> {
    let mut v = vec![id];
    v.extend(all.iter().filter(|t| tree::is_descendant(all, t.id(), id)).map(|t| t.id()));
    v
}

fn deliverables(all: &[Task], root: &Path, t: &Task, status: Status) -> HTile {
    let ds: Vec<_> = Store::review_list(all, t.id(), 0, usize::MAX).map(|l| l.entries).unwrap_or_default();
    let m = ds.len() as u32;
    if m == 0 {
        let v = if matches!(status, Status::Review | Status::Done) { Verdict::Act } else { Verdict::Warn };
        return tile("Deliverables", "attach", None, "none attached", v, Act::Deliverables, "attach a deliverable");
    }
    let explained = ds.iter().filter(|e| !e.d.explanation.is_empty()).count() as u32;
    if explained < m {
        let first = ds.iter().find(|e| e.d.explanation.is_empty()).map(|e| e.d.label()).unwrap_or_default();
        return tile("Deliverables", "explain", Some((explained, m)), format!("{explained} of {m} explained"), Verdict::Warn, Act::Deliverables, format!("explain {first}"));
    }
    let bad: Vec<_> = ds.iter().filter(|e| e.d.check(root).is_err()).collect();
    if !bad.is_empty() {
        let changed = bad.iter().any(|e| !e.d.hash.is_empty());
        let first = bad[0].d.label();
        let (verdict, word) = if changed { (Verdict::Act, "changed or missing since recorded") } else { (Verdict::Warn, "not recorded") };
        return tile("Deliverables", "record", Some((m - bad.len() as u32, m)), format!("{} of {m} valid, {word}", m as usize - bad.len()), verdict, Act::Deliverables, format!("record {first}"));
    }
    let approved = ds.iter().filter(|e| e.d.is_approved()).count() as u32;
    if approved < m {
        return tile("Deliverables", "approve", Some((approved, m)), format!("{approved} of {m} approved, yours"), Verdict::Warn, Act::Deliverables, "approve on the deliverables page");
    }
    tile("Deliverables", "approved", Some((m, m)), format!("all {m} approved"), Verdict::Ok, Act::None, "")
}

fn schedule(all: &[Task], t: &Task, status: Status, now: &str) -> HTile {
    let now_m = minutes(now).unwrap_or(0);
    let none = || tile("Schedule", "no deadline", None, "no deadline set", Verdict::Unknown, Act::Deadline, "set a deadline");
    if matches!(status, Status::Done | Status::Cancelled) {
        return tile("Schedule", "closed", None, "closed", Verdict::Ok, Act::None, "");
    }
    let Some(due_h) = crate::schedule::deadline_hours(t, now_m) else { return none() };
    if status == Status::Review {
        let (v, line) = if due_h < 0.0 { (Verdict::Act, format!("deadline passed {:.0} working h ago", -due_h)) } else { (Verdict::Ok, format!("due in {:.0} working h", due_h)) };
        return tile("Schedule", "due", None, line, v, Act::Deadline, if v == Verdict::Act { "move the deadline or close it" } else { "" });
    }
    let ids = subtree(all, t.id());
    let slack = crate::schedule::plan(all, now).ok().and_then(|nodes| nodes.iter().filter(|n| ids.contains(&n.id)).filter_map(|n| n.slack).fold(None, |a: Option<f64>, s| Some(a.map_or(s, |x| x.min(s)))));
    let mode = if status == Status::Todo { "start by" } else { "forecast" };
    match slack {
        Some(s) if s < 0.0 => tile("Schedule", mode, None, format!("late by {:.0} working h", -s), Verdict::Act, Act::Deadline, "cut scope or move the deadline"),
        Some(s) => tile("Schedule", mode, None, format!("{s:.0} working h of slack"), Verdict::Ok, Act::None, ""),
        None => tile("Schedule", mode, None, format!("due in {:.0} working h, no effort to forecast", due_h), Verdict::Unknown, Act::None, "set an effort"),
    }
}

fn blocked(all: &[Task], t: &Task) -> HTile {
    let b = tree::blockers(all, t);
    match b.first() {
        None => tile("Blocked", "open", None, "not blocked", Verdict::Ok, Act::None, ""),
        Some(x) => {
            let st = x.status().map(|s| s.as_str().to_string()).unwrap_or_default();
            tile("Blocked", "blocked", None, format!("waits for {} ({st})", x.id()), Verdict::Warn, Act::Task(x.id()), format!("go to {} {}", x.id(), x.title()))
        }
    }
}

fn agent_run(all: &[Task], events: &[Event], id: u32, now: &str) -> HTile {
    let from = minutes(now).unwrap_or(0) - 24 * 60;
    let ids = subtree(all, id);
    let (mut ok, mut failed) = (0u32, 0u32);
    for e in events.iter().filter(|e| e.is(EventKind::Tool) && e.task.is_some_and(|x| ids.contains(&x)) && minutes(&e.time).is_some_and(|m| m >= from)) {
        match e.tool_result() {
            Some(ToolResult::Ok) => ok += 1,
            Some(ToolResult::Failed) => failed += 1,
            Some(ToolResult::Pending) | None => {}
        }
    }
    let n = ok + failed;
    if n == 0 {
        return tile("Agent run", "24 h", None, "no tool calls linked", Verdict::Unknown, Act::None, "");
    }
    let pct = ok * 100 / n;
    let v = if pct >= AGENT_OK_PCT { Verdict::Ok } else { Verdict::Act };
    tile("Agent run", "24 h", Some((ok, n)), format!("{ok} of {n} tool calls ok"), v, Act::None, if v == Verdict::Act { "ask the agent what failed" } else { "" })
}

fn last_log_minutes(t: &Task) -> Option<i64> {
    t.log_lines().last().and_then(|l| l.get(3..19)).and_then(minutes)
}

fn wait(all: &[Task], events: &[Event], t: &Task, status: Status, now: &str) -> HTile {
    let now_m = minutes(now).unwrap_or(0);
    let since = |to: Status| transitions(t).iter().rev().find(|x| x.2 == to).map(|x| (now_m - x.0) / 60);
    match status {
        Status::Review => {
            let h = since(Status::Review).unwrap_or(0);
            let v = if h > REVIEW_WAIT_H { Verdict::Act } else { Verdict::Ok };
            tile("Wait", "you", None, format!("waits for you {h} h"), v, Act::None, if v == Verdict::Act { "review it: approve or send it back" } else { "" })
        }
        Status::Doing => {
            let ids = subtree(all, t.id());
            let last = events.iter().filter(|e| e.task.is_some_and(|x| ids.contains(&x))).filter_map(|e| minutes(&e.time)).chain(last_log_minutes(t)).max();
            match last {
                None => tile("Wait", "agent", None, "no log or event yet", Verdict::Unknown, Act::None, ""),
                Some(m) => {
                    let h = (now_m - m) / 60;
                    let v = if h > QUIET_H { Verdict::Warn } else { Verdict::Ok };
                    tile("Wait", "agent", None, format!("quiet for {h} h"), v, Act::None, if v == Verdict::Warn { "ask the agent, or set handover" } else { "" })
                }
            }
        }
        Status::Handover | Status::Wait => tile("Wait", "someone", None, format!("{} for {} h", status.as_str(), since(status).unwrap_or(0)), Verdict::Warn, Act::None, "pick it up or change its status"),
        Status::Todo | Status::Next | Status::Done | Status::Cancelled => tile("Wait", "nobody", None, "nobody", Verdict::Ok, Act::None, ""),
    }
}

/// The five tiles of one task, in the order the page draws them.
pub fn tiles(all: &[Task], root: &Path, events: &[Event], id: u32, now: &str) -> Vec<HTile> {
    let Some(t) = tree::find(all, id) else { return vec![] };
    let status = t.status().unwrap_or(Status::Todo);
    vec![deliverables(all, root, t, status), schedule(all, t, status, now), wait(all, events, t, status, now), blocked(all, t), agent_run(all, events, id, now)]
}

/// The single most useful action, in a fixed order: deliverables, blocked, schedule, agent run, wait.
pub fn next(tiles: &[HTile]) -> Option<&HTile> {
    ["Deliverables", "Blocked", "Schedule", "Agent run", "Wait"].iter().filter_map(|n| tiles.iter().find(|t| t.name == *n)).find(|t| matches!(t.verdict, Verdict::Act | Verdict::Warn) && !t.todo.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, extra: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: t{id}\nstatus: doing\nafter: \nwho: ai\ncreated: 2026-12-20 00:00\n{extra}---\nbrief\n\n## Log\n- [2026-12-26 09:30] started\n")).unwrap()
    }

    #[test]
    fn a_task_with_no_deliverable_asks_to_attach_and_has_no_bar() {
        let all = vec![task(1, "")];
        let ts = tiles(&all, Path::new("."), &[], 1, "2026-12-26 10:00");
        assert_eq!(ts.len(), 5);
        assert_eq!((ts[0].mode, ts[0].bar, ts[0].verdict), ("attach", None, Verdict::Warn));
        assert_eq!(ts[1].verdict, Verdict::Unknown); // no deadline
        assert_eq!(ts[3].verdict, Verdict::Ok); // not blocked
        assert_eq!(ts[4].verdict, Verdict::Unknown); // no tool calls linked
        assert_eq!(next(&ts).map(|t| t.name), Some("Deliverables"));
    }

    #[test]
    fn a_blocked_task_names_its_blocker_and_links_it() {
        let mut all = vec![task(1, ""), task(2, "")];
        all[1].set("after", "1");
        let ts = tiles(&all, Path::new("."), &[], 2, "2026-12-26 10:00");
        assert_eq!(ts[3].act, Act::Task(1));
        assert!(ts[3].line.contains("waits for 1"), "{}", ts[3].line);
    }

    #[test]
    fn agent_run_counts_tool_calls_of_the_task_and_below_it() {
        let all = vec![task(1, ""), task(2, "parent: 1\n")];
        let tool_event = |a: &str| Event::new("2026-12-26 09:00", "h", "claude", "s", Some(2), crate::event::Payload::parse("tool", [a, "Bash", ""]).unwrap());
        let mut log: Vec<Event> = (0..4).map(|_| tool_event("ok")).collect();
        log.push(tool_event("failed"));
        let ts = tiles(&all, Path::new("."), &log, 1, "2026-12-26 10:00");
        assert_eq!(ts[4].bar, Some((4, 5)));
        assert_eq!(ts[4].verdict, Verdict::Act); // 80% is under 95%
    }

    #[test]
    fn a_task_in_review_waits_for_the_owner_and_has_no_bar() {
        let all = vec![task(1, "")];
        let mut all = all;
        all[0].set("status", "review");
        let ts = tiles(&all, Path::new("."), &[], 1, "2026-12-26 10:00");
        assert_eq!((ts[2].mode, ts[2].bar), ("you", None));
    }
}
