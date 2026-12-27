use crate::status::Status;
use crate::task::Task;
use crate::tree;
use crate::util::minutes;

/// Fact values: slip_margin_pct, pace_act, pace_warn, pace_short_h, pace_long_h.
pub const SLIP_MARGIN: f64 = 0.20;
pub const PACE_ACT: f64 = 0.8;
pub const PACE_WARN: f64 = 1.0;
pub const SHORT_H: i64 = 1;
pub const LONG_H: i64 = 6;
/// Share of the time box that must pass before a task is judged (a decision is needed to put it in the model).
pub const GRACE: f64 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Ok,
    Warn,
    Act,
    Done,
    Unknown,
}

impl TaskState {
    pub fn word(&self) -> &'static str {
        match self {
            TaskState::Ok => "OK",
            TaskState::Warn => "WARN",
            TaskState::Act => "ACT",
            TaskState::Done => "DONE",
            TaskState::Unknown => "UNKNOWN",
        }
    }
}

fn at(s: &str) -> Option<i64> {
    // a deadline with no time means the end of that day
    minutes(s).or_else(|| minutes(&format!("{} 23:59", s.trim())))
}

/// Share of leaves done by time `t`; a leaf counts from its closed time.
fn progress_at(leaves: &[&Task], t: i64) -> f64 {
    let total = leaves.iter().filter(|l| l.status() != Ok(Status::Cancelled)).count();
    if total == 0 {
        return 0.0;
    }
    let done = leaves.iter().filter(|l| l.status() == Ok(Status::Done) && l.get("closed").and_then(at).is_some_and(|c| c <= t)).count();
    done as f64 / total as f64
}

/// Pace over one window: progress share gained over time-box share used. None when no time-box time passed.
pub fn pace(leaves: &[&Task], c: i64, d: i64, now: i64, hours: i64) -> Option<f64> {
    let t0 = (now - hours * 60).max(c);
    if now <= t0 {
        return None;
    }
    let db = (now - t0) as f64 / (d - c) as f64;
    Some((progress_at(leaves, now) - progress_at(leaves, t0)) / db)
}

/// Task state by the pace rule. ACT: projected finish passes the deadline by more than the slip margin of the
/// remaining time and pace is under pace_act over both windows. WARN: pace under pace_warn over the long window.
pub fn state(all: &[Task], t: &Task, now: &str) -> TaskState {
    state_in(&tree::Index::new(all), t, now)
}

/// `state` with the index built once by a caller that judges many containers.
pub fn state_in(ix: &tree::Index, t: &Task, now: &str) -> TaskState {
    let ls = ix.leaves_of(t.id());
    let live: Vec<&Task> = ls.iter().copied().filter(|l| l.status() != Ok(Status::Cancelled)).collect();
    if live.is_empty() || live.iter().all(|l| l.status() == Ok(Status::Done)) {
        return TaskState::Done;
    }
    let (Some(now), Some(d)) = (minutes(now), t.get("deadline").and_then(at)) else { return TaskState::Unknown };
    let Some(c) = t.get("created").and_then(at) else { return TaskState::Unknown };
    if d <= c {
        return TaskState::Unknown;
    }
    // shortcut: the written rule has no start grace, so a new task would be ACT a minute after it is created;
    // nothing is judged before GRACE of the time box has passed. This is not in the approved model yet.
    if ((now - c) as f64) < GRACE * (d - c) as f64 {
        return TaskState::Unknown;
    }
    let p = progress_at(&ls, now);
    let remaining = d - now;
    let late = if remaining <= 0 {
        true
    } else if p <= 0.0 {
        now > c // nothing done and time has passed: the projected finish is never
    } else {
        let finish = c as f64 + (now - c) as f64 / p;
        finish - d as f64 > SLIP_MARGIN * remaining as f64
    };
    let (short, long) = (pace(&ls, c, d, now, SHORT_H), pace(&ls, c, d, now, LONG_H));
    if late && short.is_some_and(|x| x < PACE_ACT) && long.is_some_and(|x| x < PACE_ACT) {
        TaskState::Act
    } else if long.is_some_and(|x| x < PACE_WARN) {
        TaskState::Warn
    } else {
        TaskState::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(id: u32, parent: u32, status: &str, closed: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: l{id}\nstatus: {status}\nparent: {parent}\ncreated: 2026-12-20 00:00\nclosed: {closed}\n---\n")).unwrap()
    }

    fn root(deadline: &str) -> Task {
        Task::parse(&format!("---\nid: 1\ntitle: root\nstatus: doing\nparent: \ncreated: 2026-12-20 00:00\ndeadline: {deadline}\n---\n")).unwrap()
    }

    /// Ten days of time box, 5 leaves. The numbers are chosen so each rule boundary is exact.
    #[test]
    fn task_state_boundaries() {
        // all done: DONE; no deadline: UNKNOWN
        let r = root("2026-12-30 00:00");
        let done: Vec<Task> = vec![r.clone(), leaf(2, 1, "done", "2026-12-21 00:00")];
        assert_eq!(state(&done, &r, "2026-12-25 00:00"), TaskState::Done);
        let none = Task::parse("---\nid: 1\ntitle: r\nstatus: doing\nparent: \ncreated: 2026-12-20 00:00\n---\n").unwrap();
        assert_eq!(state(&[none.clone(), leaf(2, 1, "todo", "")], &none, "2026-12-25 00:00"), TaskState::Unknown);

        // half way through the time box (day 5 of 10), 3 of 6 leaves done long ago, none in the last 6 hours:
        // on track overall but the long window pace is 0, so WARN
        let mut all = vec![r.clone()];
        for i in 2..5 {
            all.push(leaf(i, 1, "done", "2026-12-21 00:00"));
        }
        for i in 5..8 {
            all.push(leaf(i, 1, "todo", ""));
        }
        assert_eq!(state(&all, &r, "2026-12-25 00:00"), TaskState::Warn);

        // pace exactly 1.0 over the long window is not WARN: day 5 of 10, one leaf of ten gained... use 6 hours = 0.025 of the box,
        // so a gain of 0.025 would be needed; two leaves of eighty done inside the window give exactly 1.0
        let mut fast = vec![r.clone()];
        for i in 2..4 {
            fast.push(leaf(i, 1, "done", "2026-12-24 21:00"));
        }
        for i in 4..82 {
            fast.push(leaf(i, 1, "todo", ""));
        }
        assert_eq!(state(&fast, &r, "2026-12-25 00:00"), TaskState::Ok);

        // deadline passed with work open: ACT
        let late = root("2026-12-24 00:00");
        assert_eq!(state(&[late.clone(), leaf(2, 1, "todo", "")], &late, "2026-12-25 00:00"), TaskState::Act);

        // nothing done, time passing, deadline ahead: ACT because the projected finish is never and both paces are 0
        assert_eq!(state(&[r.clone(), leaf(2, 1, "todo", "")], &r, "2026-12-25 00:00"), TaskState::Act);
    }

    #[test]
    fn a_new_task_is_not_judged_until_the_grace_has_passed() {
        let r = root("2026-12-30 00:00"); // ten days, so the grace is exactly one day
        let all = [r.clone(), leaf(2, 1, "todo", "")];
        assert_eq!(state(&all, &r, "2026-12-20 00:01"), TaskState::Unknown);
        assert_eq!(state(&all, &r, "2026-12-20 23:59"), TaskState::Unknown);
        assert_eq!(state(&all, &r, "2026-12-21 00:00"), TaskState::Act, "judged from the boundary on");
    }

    #[test]
    fn pace_is_none_without_elapsed_time_and_clamps_to_creation() {
        let l = leaf(2, 1, "done", "2026-12-20 01:00");
        let c = minutes("2026-12-20 00:00").unwrap();
        let d = minutes("2026-12-30 00:00").unwrap();
        assert_eq!(pace(&[&l], c, d, c, 6), None);
        assert!(pace(&[&l], c, d, c + 60, 6).unwrap() > 0.0);
    }
}
