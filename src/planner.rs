//! The planner: Claude decides the dates of every open leaf; the owner's only input is the hard deadline.
//! Method: the latest finish of a leaf is its own or an ancestor's deadline, pulled earlier by the successors that need it; then the
//! leaves are laid on the clock in order of latest finish (priority, then number, break ties). The owner's own leaves (`who: human`)
//! share one pair of hands, so they run one after another; agent leaves run as soon as their predecessors finish.
//! A leaf with no effort gets GUESS_H hours and is marked as a guess; nothing is hidden.
use crate::schedule::{self, HOURS_DAY};
use crate::task::Task;
use crate::tree;
use crate::util::minutes;
use std::collections::HashMap;

/// Hours planned for a leaf that has no effort.
pub const GUESS_H: f64 = 2.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub id: u32,
    /// Minutes since the epoch, laid on the wall clock the way the schedule page lays working hours (HOURS_DAY of 24).
    pub start: i64,
    pub end: i64,
    /// The effort was not set, so GUESS_H was used.
    pub guess: bool,
    pub deadline: Option<i64>,
    pub late: bool,
}

fn wall(now_m: i64, working_h: f64) -> i64 {
    now_m + (working_h * 24.0 / HOURS_DAY * 60.0).round() as i64
}

/// Every open leaf with its planned start and end, in the order they start. Err names an `after` cycle.
pub fn plan_dates(tasks: &[Task], now: &str) -> Result<Vec<Slot>, String> {
    let nodes = schedule::plan(tasks, now)?; // open leaves in dependency order, and the cycle check
    let now_m = minutes(now).ok_or("bad time")?;
    let by: HashMap<u32, &Task> = tasks.iter().map(|t| (t.id(), t)).collect();
    let dur = |id: u32| by[&id].effort_minutes().map_or(GUESS_H, |m| m as f64 / 60.0);
    let own_deadline = |id: u32| -> Option<f64> {
        std::iter::once(by[&id]).chain(tree::ancestors(tasks, id)).filter_map(|t| schedule::deadline_hours(t, now_m)).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))))
    };
    // latest finish, backwards: the deadline, or the latest start of the leaf that needs this one
    let mut lf: HashMap<u32, f64> = HashMap::new();
    for n in nodes.iter().rev() {
        let mut best = own_deadline(n.id);
        for s in nodes.iter().filter(|s| s.preds.contains(&n.id)) {
            if let Some(l) = lf.get(&s.id) {
                let ls = l - dur(s.id);
                best = Some(best.map_or(ls, |b| b.min(ls)));
            }
        }
        if let Some(b) = best {
            lf.insert(n.id, b);
        }
    }
    let prio = |id: u32| match by[&id].get("priority") {
        Some("A") => 0,
        Some("B") => 1,
        _ => 2,
    };
    let mut done: HashMap<u32, (f64, f64)> = HashMap::new();
    let mut human_free = 0.0_f64;
    let mut out = vec![];
    let mut left: Vec<&schedule::Node> = nodes.iter().collect();
    while !left.is_empty() {
        let pick = left
            .iter()
            .enumerate()
            .filter(|(_, n)| n.preds.iter().all(|p| done.contains_key(p)))
            .min_by(|(_, a), (_, b)| {
                let key = |n: &schedule::Node| (lf.get(&n.id).copied().unwrap_or(f64::MAX), prio(n.id), n.id);
                let (ka, kb) = (key(a), key(b));
                ka.0.partial_cmp(&kb.0).unwrap_or(std::cmp::Ordering::Equal).then((ka.1, ka.2).cmp(&(kb.1, kb.2)))
            })
            .map(|(i, _)| i)
            .ok_or("the after links leave no leaf ready")?;
        let n = left.remove(pick);
        let human = by[&n.id].is_human();
        let ready = n.preds.iter().map(|p| done[p].1).fold(0.0, f64::max);
        let start = if human { ready.max(human_free) } else { ready };
        let end = start + dur(n.id);
        if human {
            human_free = end;
        }
        done.insert(n.id, (start, end));
        let deadline = own_deadline(n.id).map(|d| wall(now_m, d));
        out.push(Slot { id: n.id, start: wall(now_m, start), end: wall(now_m, end), guess: by[&n.id].effort_minutes().is_none(), deadline, late: own_deadline(n.id).is_some_and(|d| end > d + 1e-9) });
    }
    out.sort_by_key(|s| (s.start, s.id));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, who: &str, effort: &str, after: &str, deadline: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: todo\npriority: C\ntags: \ndeadline: {deadline}\nscheduled: \neffort: {effort}\nrepeat: \nparent: \nafter: {after}\nwho: {who}\nby: owner\ncreated: 2026-12-25 10:00\nclosed: \n---\n")).unwrap()
    }

    const NOW: &str = "2026-12-25 10:00";

    #[test]
    fn dependencies_order_the_dates_and_the_owners_own_work_never_overlaps() {
        // 1 then 2 and 3 (both human) then 4 (ai) after both; 5 is human with no links
        let tasks = vec![task(1, "human", "2:00", "", ""), task(2, "human", "3:00", "1", ""), task(3, "human", "1:00", "1", ""), task(4, "ai", "1:00", "2,3", ""), task(5, "human", "1:00", "", "2026-12-31")];
        let p = plan_dates(&tasks, NOW).unwrap();
        let s = |id: u32| p.iter().find(|x| x.id == id).unwrap().clone();
        assert!(s(2).start >= s(1).end && s(3).start >= s(1).end && s(4).start >= s(2).end.max(s(3).end));
        let human: Vec<&Slot> = p.iter().filter(|x| x.id != 4).collect();
        for a in &human {
            for b in &human {
                assert!(a.id == b.id || a.end <= b.start || b.end <= a.start, "owner's tasks {} and {} overlap", a.id, b.id);
            }
        }
        assert!(s(5).start < s(2).start, "the leaf with a deadline goes before the leaves with none");
    }

    #[test]
    fn a_missed_deadline_is_late_and_a_missing_effort_is_a_guess() {
        let tasks = vec![task(1, "human", "30:00", "", "2026-12-26"), task(2, "human", "", "1", "")];
        let p = plan_dates(&tasks, NOW).unwrap();
        assert!(p[0].late, "30 working hours do not fit before the end of 26 Dec (about 25): {p:?}");
        assert!(p[1].guess && !p[0].guess);
        assert_eq!(p[1].end - p[1].start, (GUESS_H * 24.0 / HOURS_DAY * 60.0).round() as i64);
        assert!(plan_dates(&[task(1, "ai", "1:00", "2", ""), task(2, "ai", "1:00", "1", "")], NOW).is_err(), "a cycle is refused");
    }
}
