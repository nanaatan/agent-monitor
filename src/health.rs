//! Health tab data: one error budget tile per indicator, each measured from what is recorded:
//! the event log (tool calls, outcome, context, loop, human wait, progress), the usage feed (quota windows) and the task store (ownership, late start, proof gate).
use crate::event::{Event, EventKind, State, ToolResult};
use crate::json::{parse, J};
use crate::status::Status;
use crate::task::Task;
use crate::util::{fmt_minutes, minutes};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const WINDOW_DAYS: i64 = 7;
const DAY: i64 = 1440;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Unknown,
    Ok,
    Warn,
    Act,
}

#[derive(Debug, Clone)]
pub struct Tile {
    pub name: &'static str,
    pub target: &'static str,
    pub target_pct: u32,
    pub valid: u32,
    /// Valid events needed before the budget is at least one event.
    pub needed: u32,
    pub bad: u32,
    pub verdict: Verdict,
    /// Whole budget in valid events, left in valid events, burn as a multiple, hours until empty.
    pub budget: u32,
    pub left: u32,
    pub burn: Option<f64>,
    pub empty_hours: Option<f64>,
    /// The bad events behind the budget, oldest first.
    pub bads: Vec<Bad>,
}

/// One bad event: when, what happened, and the tags it carries (tool, session, agent, wait kind). A tag is a contributing cause, never the sole reason.
#[derive(Debug, Clone)]
pub struct Bad {
    pub time: String,
    pub line: String,
    pub tags: Vec<String>,
}

/// The tags of the bad events, most frequent first. Bars built from these overlap: one event carries several tags.
pub fn causes(bads: &[Bad]) -> Vec<(String, u32)> {
    let mut m: BTreeMap<&str, u32> = BTreeMap::new();
    for t in bads.iter().flat_map(|b| b.tags.iter()) {
        *m.entry(t.as_str()).or_insert(0) += 1;
    }
    let mut v: Vec<(String, u32)> = m.into_iter().map(|(k, n)| (k.to_string(), n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// Done tasks and how many of them have every deliverable valid and approved: the proof gate, which has no budget.
pub fn proof_gate(tasks: &[Task], root: &std::path::Path) -> (u32, u32) {
    let (mut done, mut proven) = (0, 0);
    for t in tasks.iter().filter(|t| t.status().map(|s| s == Status::Done).unwrap_or(false)) {
        done += 1;
        let ds = crate::store::Store::deliverables(t).unwrap_or_default();
        if !ds.is_empty() && ds.iter().all(|d| d.check(root).is_ok() && d.is_approved()) {
            proven += 1;
        }
    }
    (done, proven)
}

/// shortcut: burn is the share of budget spent over the share of the window the log covers; a real rate needs the burn windows of 1 h, 6 h and 24 h.
fn tile(name: &'static str, target: &'static str, target_pct: u32, valid: u32, bads: Vec<Bad>, span_min: i64) -> Tile {
    let bad = bads.len() as u32;
    // a budget of less than one event is no budget: say how many events are needed, never a verdict
    let needed = 100u32.div_ceil(100 - target_pct);
    if valid < needed {
        return Tile { name, target, target_pct, valid, needed, bad, verdict: Verdict::Unknown, budget: 0, left: 0, burn: None, empty_hours: None, bads };
    }
    let budget = valid * (100 - target_pct) / 100;
    let left = budget.saturating_sub(bad);
    let window_min = (WINDOW_DAYS * DAY) as f64;
    // shortcut: a log shorter than an hour is judged as an hour, so a burst does not read as a thousandfold burn
    let span_min = span_min.max(60);
    let share = span_min as f64 / window_min;
    let burn = if budget == 0 { if bad > 0 { f64::INFINITY } else { 0.0 } } else { (bad as f64 / budget as f64) / share };
    let per_hour = bad as f64 / (span_min as f64 / 60.0);
    let empty_hours = if left == 0 || per_hour <= 0.0 { if left == 0 && bad > 0 { Some(0.0) } else { None } } else { Some(left as f64 / per_hour) };
    let verdict = if bad > budget {
        Verdict::Act
    } else if burn > 1.0 {
        Verdict::Warn
    } else {
        Verdict::Ok
    };
    Tile { name, target, target_pct, valid, needed, bad, verdict, budget, left, burn: Some(burn), empty_hours, bads }
}

fn in_window(e: &Event, from: i64) -> bool {
    minutes(&e.time).is_some_and(|t| t >= from)
}

/// Events judged one by one: Some(None) is a good one, Some(Some(..)) a bad one with its line and tags.
fn judge(events: &[Event], from: i64, f: impl Fn(&Event) -> Option<Option<(String, Vec<String>)>>) -> (u32, Vec<Bad>) {
    let (mut valid, mut bads) = (0, vec![]);
    for e in events.iter().filter(|e| in_window(e, from)) {
        match f(e) {
            Some(None) => valid += 1,
            Some(Some((line, tags))) => {
                valid += 1;
                bads.push(Bad { time: e.time.clone(), line, tags });
            }
            None => {}
        }
    }
    (valid, bads)
}

fn by_session(events: &[Event], from: i64) -> Vec<Vec<&Event>> {
    let mut order: Vec<&str> = vec![];
    let mut by: HashMap<&str, Vec<&Event>> = HashMap::new();
    for e in events.iter().filter(|e| in_window(e, from)) {
        by.entry(e.session.as_str()).or_insert_with(|| {
            order.push(e.session.as_str());
            vec![]
        }).push(e);
    }
    order.into_iter().map(|s| by.remove(s).unwrap_or_default()).collect()
}

/// shortcut: a loop is the third identical call in a row, counted in calls and not in minutes; the idle turns rule needs file change events.
fn loops(events: &[Event], from: i64) -> (u32, Vec<Bad>) {
    let (mut valid, mut bads) = (0, vec![]);
    for s in by_session(events, from) {
        let mut last: Option<(&str, &str)> = None;
        let mut run = 0;
        for e in s.iter().filter(|e| e.tool_result() == Some(ToolResult::Pending)) {
            let Some(key) = e.tool_call() else { continue };
            run = if last == Some(key) { run + 1 } else { 1 };
            last = Some(key);
            valid += 1;
            if run >= 3 {
                bads.push(Bad { time: e.time.clone(), line: format!("{} {} repeated {run} times", key.0, key.1), tags: vec![format!("tool {}", key.0), format!("session {}", e.session)] });
            }
        }
    }
    (valid, bads)
}

/// shortcut: every wait counts, whether or not the owner was at the keyboard; the owner-active rule needs key events.
fn waits(events: &[Event], from: i64, now: i64) -> (u32, Vec<Bad>) {
    let (mut valid, mut bads) = (0, vec![]);
    for s in by_session(events, from) {
        let mut open: Option<(i64, String, String)> = None;
        let finish = |o: (i64, String, String), end: i64, valid: &mut u32, bads: &mut Vec<Bad>, session: &str| {
            *valid += 1;
            if end - o.0 > 10 {
                bads.push(Bad { time: o.1, line: format!("waited {} min", end - o.0), tags: vec![format!("wait kind {}", o.2), format!("session {session}")] });
            }
        };
        for e in &s {
            let waiting = matches!(e.state(), Some(State::Waiting | State::Asking));
            let ends = (e.is(EventKind::State) && !waiting) || e.is(EventKind::End);
            if waiting && open.is_none() {
                open = minutes(&e.time).map(|m| (m, e.time.clone(), e.state().map_or(String::new(), |s| s.to_string())));
            } else if ends {
                if let (Some(o), Some(t)) = (open.take(), minutes(&e.time)) {
                    finish(o, t, &mut valid, &mut bads, &e.session);
                }
            }
        }
        if let Some(o) = open.take() {
            finish(o, now, &mut valid, &mut bads, &s[0].session);
        }
    }
    (valid, bads)
}

/// shortcut: progress is a progress event or a successful tool call within the last 30 minutes, judged per five minute bucket in which the session was active.
fn progress(events: &[Event], from: i64) -> (u32, Vec<Bad>) {
    let (mut valid, mut bads) = (0, vec![]);
    for s in by_session(events, from) {
        let moved: Vec<i64> = s.iter().filter(|e| e.is(EventKind::Progress) || (e.tool_result() == Some(ToolResult::Ok))).filter_map(|e| minutes(&e.time)).collect();
        let active: BTreeSet<i64> = s.iter().filter(|e| matches!(e.kind(), EventKind::Tool | EventKind::Turn | EventKind::Usage) || (e.state() == Some(State::Working))).filter_map(|e| minutes(&e.time)).map(|m| m / 5).collect();
        for b in active {
            valid += 1;
            let at = b * 5;
            if !moved.iter().any(|m| *m <= at + 4 && *m >= at - 30) {
                bads.push(Bad { time: fmt_minutes(at), line: "active with no progress for 30 minutes".into(), tags: vec![format!("session {}", s[0].session), format!("agent {}", s[0].agent)] });
            }
        }
    }
    (valid, bads)
}

/// Quota windows that have ended: (end minute, reached the limit). Read from the usage feeds, one JSON line per sample.
/// shortcut: only the five hour window is read; the weekly window needs its own tile.
pub fn quota_windows(feeds: &[(String, String)]) -> Vec<(String, i64, bool)> {
    // The screen asks several times per frame and a feed grows to hundreds of KB, so a feed is parsed again only when its
    // size or modified time changed.
    type Stamp = (u64, Option<std::time::SystemTime>);
    type Parsed = Vec<(i64, bool)>;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, (Stamp, Parsed)>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut out = vec![];
    for (name, path) in feeds {
        let Ok(meta) = std::fs::metadata(path) else { continue };
        let stamp: Stamp = (meta.len(), meta.modified().ok());
        let hit = cache.lock().ok().and_then(|c| c.get(path).filter(|e| e.0 == stamp).map(|e| e.1.clone()));
        let windows = match hit {
            Some(w) => w,
            None => {
                let Ok(text) = std::fs::read_to_string(path) else { continue };
                let mut by: BTreeMap<i64, f64> = BTreeMap::new();
                for l in text.lines() {
                    let Ok(j) = parse(l) else { continue };
                    let five = j.get("five");
                    if let (Some(J::Num(r)), Some(J::Num(u))) = (five.and_then(|f| f.get("resets_at")), five.and_then(|f| f.get("used"))) {
                        let m = by.entry(*r as i64).or_insert(0.0);
                        if *u > *m {
                            *m = *u;
                        }
                    }
                }
                let w: Parsed = by.into_iter().map(|(r, u)| (r / 60, u >= 100.0)).collect();
                if let Ok(mut c) = cache.lock() {
                    c.insert(path.clone(), (stamp, w.clone()));
                }
                w
            }
        };
        out.extend(windows.into_iter().map(|(m, full)| (name.clone(), m, full)));
    }
    out
}

fn quota(windows: &[(String, i64, bool)], from: i64, now: i64) -> (u32, Vec<Bad>) {
    let ended: Vec<_> = windows.iter().filter(|w| w.1 >= from && w.1 <= now).collect();
    let bads = ended.iter().filter(|w| w.2).map(|w| Bad { time: fmt_minutes(w.1), line: "window ended at the limit".into(), tags: vec![format!("harness {}", w.0)] }).collect();
    (ended.len() as u32, bads)
}

/// The status changes of a task from its log: (minute, from, to).
pub(crate) fn transitions(t: &Task) -> Vec<(i64, Status, Status)> {
    t.log_lines()
        .iter()
        .filter_map(|l| {
            let time = l.split_once('[')?.1.split_once(']')?.0;
            let rest = l.split_once("status ")?.1;
            let (a, b) = rest.split_once(" -> ")?;
            Some((minutes(time)?, Status::parse(a.trim()).ok()?, Status::parse(b.split_whitespace().next()?).ok()?))
        })
        .collect()
}

/// A next task is picked up when it moves to doing within the owned hours; one still waiting past that is bad.
fn ownership(tasks: &[Task], from: i64, now: i64) -> (u32, Vec<Bad>) {
    let (mut valid, mut bads) = (0, vec![]);
    for t in tasks {
        let tr = transitions(t);
        let Some(next) = tr.iter().find(|x| x.2 == Status::Next) else { continue };
        if next.0 < from {
            continue;
        }
        let picked = tr.iter().find(|x| x.2 == Status::Doing && x.0 >= next.0).map(|x| x.0);
        match picked {
            Some(p) => {
                valid += 1;
                if p - next.0 > DAY {
                    bads.push(Bad { time: fmt_minutes(next.0), line: format!("{} waited {} h to be picked up", t.title(), (p - next.0) / 60), tags: vec![format!("task {}", t.id())] });
                }
            }
            None if now - next.0 > DAY => {
                valid += 1;
                bads.push(Bad { time: fmt_minutes(next.0), line: format!("{} not picked up for {} h", t.title(), (now - next.0) / 60), tags: vec![format!("task {}", t.id())] });
            }
            None => {}
        }
    }
    (valid, bads)
}

/// shortcut: a ready leaf is late when it starts more than one calendar day after its last predecessor closed; the working calendar comes with the schedule slice.
fn late_start(tasks: &[Task], from: i64, now: i64) -> (u32, Vec<Bad>) {
    let (mut valid, mut bads) = (0, vec![]);
    let parents: BTreeSet<u32> = tasks.iter().filter_map(|t| t.parent()).collect();
    for t in tasks.iter().filter(|t| !parents.contains(&t.id())) {
        let preds: Vec<&Task> = t.after().iter().filter_map(|a| tasks.iter().find(|x| x.id() == *a)).collect();
        let closed: Vec<i64> = preds.iter().filter_map(|p| p.get("closed").and_then(minutes)).collect();
        if closed.len() != preds.len() {
            continue; // a predecessor is not done: the leaf is not ready
        }
        let Some(ready) = closed.into_iter().max().or_else(|| t.get("created").and_then(minutes)) else { continue };
        if ready < from {
            continue;
        }
        let started = transitions(t).iter().find(|x| x.2 == Status::Doing).map(|x| x.0);
        match started {
            Some(s) => {
                valid += 1;
                if s - ready > DAY {
                    bads.push(Bad { time: fmt_minutes(ready), line: format!("{} started {} h after it was ready", t.title(), (s - ready) / 60), tags: vec![format!("task {}", t.id())] });
                }
            }
            None if now - ready > DAY => {
                valid += 1;
                bads.push(Bad { time: fmt_minutes(ready), line: format!("{} ready for {} h and not started", t.title(), (now - ready) / 60), tags: vec![format!("task {}", t.id())] });
            }
            None => {}
        }
    }
    (valid, bads)
}

/// Schedule feasible: open leaves with a deadline above them, a known effort and no unknown predecessor; bad when the slack is below zero.
fn schedule_feasible(tasks: &[Task], now: &str) -> (u32, Vec<Bad>) {
    let Ok(nodes) = crate::schedule::plan(tasks, now) else { return (0, vec![]) };
    let (mut valid, mut bads) = (0, vec![]);
    for n in nodes.iter().filter(|n| n.slack.is_some()) {
        valid += 1;
        if n.slack.is_some_and(|s| s < 0.0) {
            let title = tasks.iter().find(|t| t.id() == n.id).map(|t| t.title().to_string()).unwrap_or_default();
            bads.push(Bad { time: now.to_string(), line: format!("{title} has slack {:.1} h, it cannot meet its deadline", n.slack.unwrap_or(0.0)), tags: vec![format!("task {}", n.id)] });
        }
    }
    (valid, bads)
}

/// How many tiles the Health tab draws.
pub const TILES: usize = 10;

/// The tiles, worst first: act, warn, ok, unknown, and inside a verdict by the least hours to empty.
pub fn tiles(events: &[Event], tasks: &[Task], quota_w: &[(String, i64, bool)], now: &str) -> Vec<Tile> {
    let now_m = minutes(now).unwrap_or(0);
    let from = now_m - WINDOW_DAYS * DAY;
    let first = events.iter().filter_map(|e| minutes(&e.time)).filter(|t| *t >= from).min().unwrap_or(now_m);
    let span = now_m - first;
    let tool = judge(events, from, |e| (matches!(e.tool_result(), Some(ToolResult::Ok | ToolResult::Failed))).then(|| (e.tool_result() == Some(ToolResult::Failed)).then(|| (format!("{} failed", e.tool_call().map_or("", |c| c.0)), vec![format!("tool {}", e.tool_call().map_or("", |c| c.0)), format!("session {}", e.session)]))));
    let outcome = judge(events, from, |e| (matches!(e.state(), Some(State::Done | State::Error))).then(|| (e.state() == Some(State::Error)).then(|| ("ended in error".to_string(), vec![format!("session {}", e.session), format!("agent {}", e.agent)]))));
    let ctx = judge(events, from, |e| e.usage().map(|u| Some(u).filter(|p| *p >= 85).map(|p| (format!("context at {p}%"), vec![format!("session {}", e.session)]))));
    let (lp, wt, pg, qt) = (loops(events, from), waits(events, from, now_m), progress(events, from), quota(quota_w, from, now_m));
    let (ow, ls) = (ownership(tasks, from, now_m), late_start(tasks, from, now_m));
    let sf = schedule_feasible(tasks, now);
    let mut v = vec![
        tile("Quota", ">=95% windows ok", 95, qt.0, qt.1, span),
        tile("Loop", ">=98% loop-free", 98, lp.0, lp.1, span),
        tile("Progress", ">=85% moving", 85, pg.0, pg.1, span),
        tile("Human wait", ">=90% in 10 min", 90, wt.0, wt.1, span),
        tile("Tool calls", ">=95% ok", 95, tool.0, tool.1, span),
        tile("Outcome", ">=90% done", 90, outcome.0, outcome.1, span),
        tile("Context", ">=97% under 85%", 97, ctx.0, ctx.1, span),
        tile("Ownership", ">=90% picked up", 90, ow.0, ow.1, span),
        tile("Late start", ">=90% on time", 90, ls.0, ls.1, span),
        tile("Schedule", ">=90% can finish", 90, sf.0, sf.1, span),
    ];
    let rank = |t: &Tile| match t.verdict {
        Verdict::Act => 0,
        Verdict::Warn => 1,
        Verdict::Ok => 2,
        Verdict::Unknown => 3,
    };
    v.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then(a.empty_hours.unwrap_or(f64::MAX).partial_cmp(&b.empty_hours.unwrap_or(f64::MAX)).unwrap_or(std::cmp::Ordering::Equal))
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(time: &str, kind: &str, a: &str) -> Event {
        Event::new(time, "h", "claude", "s1", None, crate::event::Payload::parse(kind, [a, if kind == "tool" { "Bash" } else { "" }, ""]).unwrap())
    }

    fn session_event(time: &str, session: &str, kind: &str, a: &str, b: &str) -> Event {
        Event::new(time, "h", "claude", session, None, crate::event::Payload::parse(kind, [a, b, "x"]).unwrap())
    }

    fn task(id: u32, parent: &str, after: &str, created: &str, closed: &str, log: &[&str]) -> Task {
        let mut text = format!("---\nid: {id}\ntitle: T{id}\nstatus: todo\nparent: {parent}\nafter: {after}\ncreated: {created}\nclosed: {closed}\n---\n\n## Log\n");
        for l in log {
            text.push_str(&format!("- {l}\n"));
        }
        Task::parse(&text).unwrap()
    }

    #[test]
    fn a_third_identical_call_in_a_row_is_a_loop_and_a_different_call_resets_it() {
        let mut log = vec![];
        for _ in 0..4 {
            log.push(session_event("2026-12-24 09:00", "s1", "tool", "pending", "Bash"));
        }
        log.push(session_event("2026-12-24 09:01", "s1", "tool", "pending", "Read"));
        log.push(session_event("2026-12-24 09:02", "s2", "tool", "pending", "Bash"));
        let (valid, bads) = loops(&log, 0);
        assert_eq!((valid, bads.len()), (6, 2), "calls three and four of the first run are the loop");
        assert!(bads[0].tags.contains(&"tool Bash".to_string()));
    }

    #[test]
    fn a_wait_over_ten_minutes_is_bad_and_an_open_wait_counts_against_now() {
        let log = vec![
            session_event("2026-12-24 09:00", "s1", "state", "waiting", ""),
            session_event("2026-12-24 09:05", "s1", "state", "working", ""),
            session_event("2026-12-24 09:10", "s1", "state", "asking", ""),
            session_event("2026-12-24 09:40", "s1", "state", "working", ""),
            session_event("2026-12-24 09:50", "s2", "state", "waiting", ""),
        ];
        let (valid, bads) = waits(&log, 0, minutes("2026-12-24 10:00").unwrap());
        assert_eq!((valid, bads.len()), (3, 1), "five minutes is fine, thirty is bad, the open wait of ten is not over ten");
        assert!(bads[0].tags.contains(&"wait kind asking".to_string()));
    }

    #[test]
    fn quota_windows_come_from_the_feed_and_a_full_window_is_bad() {
        let dir = std::env::temp_dir().join("agentmon-quota-test");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("usage.jsonl");
        std::fs::write(&f, "{\"ts\":1,\"five\":{\"used\":40.0,\"resets_at\":6000},\"week\":{\"used\":1.0,\"resets_at\":9}}\n{\"ts\":2,\"five\":{\"used\":100.0,\"resets_at\":6000},\"week\":{\"used\":1.0,\"resets_at\":9}}\n{\"ts\":3,\"five\":{\"used\":20.0,\"resets_at\":9000},\"week\":{\"used\":1.0,\"resets_at\":9}}\nnot json\n").unwrap();
        let w = quota_windows(&[("claude".into(), f.to_string_lossy().into())]);
        assert_eq!(w, vec![("claude".to_string(), 100, true), ("claude".to_string(), 150, false)]);
        let (valid, bads) = quota(&w, 0, 1000);
        assert_eq!((valid, bads.len()), (2, 1));
    }

    #[test]
    fn progress_needs_a_progress_signal_in_the_last_thirty_minutes() {
        let log = vec![
            session_event("2026-12-24 09:00", "s1", "tool", "ok", "Bash"),
            session_event("2026-12-24 09:10", "s1", "turn", "", ""),
            session_event("2026-12-24 10:00", "s1", "turn", "", ""),
        ];
        let (valid, bads) = progress(&log, 0);
        assert_eq!((valid, bads.len()), (3, 1), "the turn at ten has no progress in the half hour before it");
    }

    #[test]
    fn ownership_is_picked_up_within_a_day_and_late_start_counts_from_the_last_predecessor() {
        let a = task(1, "", "", "2026-12-20 08:00", "2026-12-22 08:00", &["[2026-12-20 08:00] owner: status todo -> next", "[2026-12-20 09:00] owner: status next -> doing"]);
        let b = task(2, "", "1", "2026-12-20 08:00", "", &["[2026-12-20 08:00] owner: status todo -> next", "[2026-12-23 12:00] owner: status next -> doing"]);
        let now = minutes("2026-12-24 10:00").unwrap();
        let (valid, bads) = ownership(&[a.clone(), b.clone()], 0, now);
        assert_eq!((valid, bads.len()), (2, 1), "one hour is fine, three days is bad");
        let (valid, bads) = late_start(&[a, b], 0, now);
        assert_eq!(valid, 2, "the first leaf has no predecessor and counts from its creation");
        assert_eq!(bads.len(), 1, "the second started a day and four hours after the first closed");
    }

    #[test]
    fn no_data_is_unknown_never_a_full_bar() {
        let t = tiles(&[], &[], &[], "2026-12-24 10:00");
        assert_eq!(t.len(), TILES);
        assert!(t.iter().all(|t| t.verdict == Verdict::Unknown && t.burn.is_none() && t.budget == 0));
    }

    #[test]
    fn tool_budget_spent_left_and_burn_follow_the_target() {
        let mut log = vec![];
        for i in 0..100 {
            log.push(event("2026-12-24 09:00", "tool", if i < 3 { "failed" } else { "ok" }));
        }
        let t = tiles(&log, &[], &[], "2026-12-24 10:00");
        let tool = t.iter().find(|t| t.name == "Tool calls").unwrap();
        assert_eq!((tool.valid, tool.bad, tool.budget, tool.left), (100, 3, 5, 2));
        assert_eq!(tool.verdict, Verdict::Warn, "three of five spent in one hour of a seven day window burns above one");
        assert!(tool.burn.unwrap() > 1.0 && tool.empty_hours.unwrap() > 0.0);
        assert_eq!(causes(&tool.bads)[0].1, 3, "every bad call carries the session tag");
    }

    #[test]
    fn over_budget_is_act_and_sorted_first_and_old_events_fall_out_of_the_window() {
        let mut log = vec![event("2026-12-01 09:00", "tool", "failed")];
        for i in 0..20 {
            log.push(event("2026-12-24 09:00", "tool", if i < 5 { "failed" } else { "ok" }));
        }
        let t = tiles(&log, &[], &[], "2026-12-24 10:00");
        assert_eq!(t[0].name, "Tool calls");
        assert_eq!((t[0].valid, t[0].bad, t[0].verdict), (20, 5, Verdict::Act));
    }
}
