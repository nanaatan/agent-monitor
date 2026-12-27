//! WBS and AON schedule: the leaves are the work packages and the after field is the finish to start network.
//! Times are working hours from now: every worker has `work_hours_day` hours on every day of the week (the owner's calendar fact), so the
//! hours between now and a deadline are the elapsed hours times that share of the day. Unknown effort is never zero: it spreads to every leaf after it.
use crate::task::Task;
use crate::tree;
use crate::util::minutes;
use std::collections::{HashMap, HashSet};

/// Fact work_hours_day: hours of work in one day of 24, for each worker.
pub const HOURS_DAY: f64 = 16.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: u32,
    pub preds: Vec<u32>,
    pub dur: Option<f64>,
    pub es: Option<f64>,
    pub ef: Option<f64>,
    pub ls: Option<f64>,
    pub lf: Option<f64>,
    pub slack: Option<f64>,
    pub critical: bool,
}

fn open(t: &Task) -> bool {
    !matches!(t.status().map(|s| s.as_str()), Ok("done") | Ok("cancelled"))
}

/// Task files write deadlines as a date alone; that means the end of the day, not no deadline.
pub(crate) fn deadline_hours(t: &Task, now: i64) -> Option<f64> {
    let d = t.get("deadline").filter(|d| !d.is_empty())?;
    let at = if d.contains(' ') { d.to_string() } else { format!("{d} 23:59") };
    minutes(&at).map(|d| (d - now) as f64 / 60.0 * HOURS_DAY / 24.0)
}

/// The open leaves with their forward and backward pass. Err names a cycle, which the schedule refuses.
pub fn plan(tasks: &[Task], now: &str) -> Result<Vec<Node>, String> {
    let now_m = minutes(now).ok_or("bad time")?;
    let parents: std::collections::BTreeSet<u32> = tasks.iter().filter_map(|t| t.parent()).collect();
    let leaves: Vec<&Task> = tasks.iter().filter(|t| !parents.contains(&t.id()) && open(t)).collect();
    let ids: HashSet<u32> = leaves.iter().map(|t| t.id()).collect();
    let leaves_by_id: HashMap<u32, &Task> = leaves.iter().map(|t| (t.id(), *t)).collect();
    let ix = tree::Index::new(tasks);
    let preds_of = |t: &Task| -> Vec<u32> {
        let mut v = vec![];
        for a in t.after() {
            if ids.contains(&a) {
                v.push(a);
            } else {
                v.extend(ix.leaves_of(a).iter().map(|l| l.id()).filter(|i| ids.contains(i)));
            }
        }
        v.sort();
        v.dedup();
        v
    };
    // topological order; a leftover is a cycle
    let mut order: Vec<u32> = vec![];
    let mut placed: HashSet<u32> = HashSet::new();
    let mut left: Vec<(u32, Vec<u32>)> = leaves.iter().map(|t| (t.id(), preds_of(t))).collect();
    while !left.is_empty() {
        let (ready, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|(_, p)| p.iter().all(|x| placed.contains(x)));
        if ready.is_empty() {
            let mut names: Vec<String> = rest.iter().map(|(i, _)| i.to_string()).collect();
            names.sort();
            return Err(format!("the after links form a cycle through tasks {}; the schedule refuses it", names.join(", ")));
        }
        placed.extend(ready.iter().map(|(i, _)| *i));
        order.extend(ready.into_iter().map(|(i, _)| i));
        left = rest;
    }
    let by = |id: u32| leaves_by_id.get(&id).copied();
    let mut nodes: Vec<Node> = order
        .iter()
        .map(|id| {
            let t = by(*id).expect("a leaf");
            let workers = t.get("workers").and_then(|w| w.parse::<f64>().ok()).filter(|w| *w >= 1.0).unwrap_or(1.0);
            let dur = t.effort_minutes().map(|m| m as f64 / 60.0 / workers);
            Node { id: *id, preds: preds_of(t), dur, es: None, ef: None, ls: None, lf: None, slack: None, critical: false }
        })
        .collect();
    // forward pass: unknown spreads
    let at: HashMap<u32, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    for i in 0..nodes.len() {
        let preds = nodes[i].preds.clone();
        let efs: Vec<Option<f64>> = preds.iter().map(|p| at.get(p).and_then(|j| nodes[*j].ef)).collect();
        nodes[i].es = if efs.iter().any(|e| e.is_none()) { None } else { Some(efs.iter().flatten().cloned().fold(0.0, f64::max)) };
        nodes[i].ef = nodes[i].es.zip(nodes[i].dur).map(|(s, d)| s + d);
    }
    // backward pass: the earliest of the leaf's own and every ancestor's deadline, and the latest start of each successor
    let own: Vec<Option<f64>> = nodes
        .iter()
        .map(|n| {
            let mut best: Option<f64> = None;
            let mut cur = by(n.id);
            while let Some(t) = cur {
                if let Some(h) = deadline_hours(t, now_m) {
                    best = Some(best.map_or(h, |b: f64| b.min(h)));
                }
                cur = t.parent().and_then(|p| ix.find(p));
            }
            best
        })
        .collect();
    let mut succs: HashMap<u32, Vec<usize>> = HashMap::new();
    for (j, n) in nodes.iter().enumerate() {
        for p in &n.preds {
            succs.entry(*p).or_default().push(j);
        }
    }
    for i in (0..nodes.len()).rev() {
        let id = nodes[i].id;
        let succ_ls: Vec<f64> = succs.get(&id).into_iter().flatten().filter_map(|j| nodes[*j].ls).collect();
        let bound = succ_ls.into_iter().chain(own[i]).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))));
        nodes[i].lf = bound;
        nodes[i].ls = bound.zip(nodes[i].dur).map(|(l, d)| l - d);
        nodes[i].slack = nodes[i].ls.zip(nodes[i].es).map(|(l, e)| l - e);
    }
    let min = nodes.iter().filter_map(|n| n.slack).fold(f64::INFINITY, f64::min);
    for n in nodes.iter_mut() {
        n.critical = n.slack.is_some_and(|s| (s - min).abs() < 1e-9);
    }
    Ok(nodes)
}

/// The ready leaves in the order to do them: smallest slack first, then priority A before B before C, then the earliest deadline; with the reason.
pub fn do_first(tasks: &[Task], nodes: &[Node]) -> Vec<(u32, String)> {
    let mut v: Vec<(&Node, &Task)> = nodes
        .iter()
        .filter(|n| n.preds.is_empty())
        .filter_map(|n| tree::find(tasks, n.id).map(|t| (n, t)))
        .filter(|(_, t)| matches!(t.status().map(|s| s.as_str()), Ok("todo") | Ok("next")))
        .collect();
    let prio = |t: &Task| match t.get("priority") {
        Some("A") => 0,
        Some("B") => 1,
        _ => 2,
    };
    v.sort_by(|a, b| {
        let (sa, sb) = (a.0.slack.unwrap_or(f64::MAX), b.0.slack.unwrap_or(f64::MAX));
        sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal).then(prio(a.1).cmp(&prio(b.1))).then(a.1.get("deadline").unwrap_or("9999").cmp(b.1.get("deadline").unwrap_or("9999")))
    });
    v.into_iter()
        .map(|(n, t)| {
            let why = match (n.critical, n.slack) {
                (true, Some(s)) => format!("critical, slack {s:.1} h"),
                (_, Some(s)) => format!("slack {s:.1} h"),
                _ => format!("no deadline or no effort above it, priority {}", t.get("priority").unwrap_or("C")),
            };
            (n.id, why)
        })
        .collect()
}

/// The earliest finish of a leaf as a date and time: its working hours from now laid on the clock.
pub fn forecast_finish(n: &Node, now: &str) -> Option<String> {
    Some(crate::util::fmt_minutes(minutes(now)? + (n.ef? * 24.0 / HOURS_DAY * 60.0) as i64))
}

/// Forecast against baseline in working hours, positive when later. Shown, never alerting.
pub fn variance_h(baseline: &str, forecast: &str) -> Option<f64> {
    Some((minutes(forecast)? - minutes(baseline)?) as f64 / 60.0 * HOURS_DAY / 24.0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Impact {
    pub effort_h: f64,
    pub slack_dropped: Vec<u32>,
    pub new_critical: Vec<u32>,
}

/// What an unplanned task does to the plan, from two passes: without it and with it. Nothing is moved.
pub fn unplanned_impact(tasks: &[Task], id: u32, now: &str) -> Result<Impact, String> {
    let without: Vec<Task> = tasks.iter().filter(|t| t.id() != id).cloned().collect();
    let (before, after) = (plan(&without, now)?, plan(tasks, now)?);
    let was = |i: u32| before.iter().find(|n| n.id == i);
    Ok(Impact {
        effort_h: tree::find(tasks, id).and_then(|t| t.effort_minutes()).map_or(0.0, |m| m as f64 / 60.0),
        slack_dropped: after.iter().filter(|n| n.id != id).filter(|n| was(n.id).and_then(|b| b.slack).zip(n.slack).is_some_and(|(b, a)| a < b - 1e-9)).map(|n| n.id).collect(),
        new_critical: after.iter().filter(|n| n.id != id && n.critical && !was(n.id).is_some_and(|b| b.critical)).map(|n| n.id).collect(),
    })
}

/// Share of the known open effort that is tagged unplanned. An information line, never an alert.
pub fn unplanned_share(tasks: &[Task]) -> Option<f64> {
    let parents: std::collections::BTreeSet<u32> = tasks.iter().filter_map(|t| t.parent()).collect();
    let efforts: Vec<(bool, f64)> = tasks.iter().filter(|t| !parents.contains(&t.id()) && open(t)).filter_map(|t| Some((t.tags().contains(&"unplanned"), t.effort_minutes()? as f64))).collect();
    let total: f64 = efforts.iter().map(|e| e.1).sum();
    (total > 0.0).then(|| efforts.iter().filter(|e| e.0).map(|e| e.1).sum::<f64>() / total)
}

/// Fact slack_burn_multiple and slack_burn_window_days.
pub const SLACK_BURN_X: f64 = 2.0;
pub const SLACK_BURN_DAYS: i64 = 3;

/// The project's smallest slack, sampled to `data/slack.tsv` (minute, hours) at most once an hour. Host-private, never in git.
pub fn sample_slack(root: &std::path::Path, now: i64, slack: f64) {
    let path = root.join("data/slack.tsv");
    if slack_samples(root).last().is_some_and(|s| now - s.0 < 60) {
        return;
    }
    let _ = std::fs::create_dir_all(root.join("data"));
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::write(path, format!("{old}{now}\t{slack}\n"));
}

pub fn slack_samples(root: &std::path::Path) -> Vec<(i64, f64)> {
    std::fs::read_to_string(root.join("data/slack.tsv")).unwrap_or_default().lines().filter_map(|l| l.split_once('\t').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Burn {
    pub lost_h: f64,
    /// Rate of loss over the even rate that would spend the first slack evenly across the horizon.
    pub multiple: f64,
}

/// Slack lost over the last window against an even spend of the spare time over `horizon_h` working hours.
/// None when the window has no two samples an hour apart or no spare time to spend.
pub fn slack_burn(samples: &[(i64, f64)], horizon_h: f64, now: i64) -> Option<Burn> {
    let inside: Vec<&(i64, f64)> = samples.iter().filter(|s| s.0 >= now - SLACK_BURN_DAYS * 1440).collect();
    let (a, b) = (inside.first()?, inside.last()?);
    let elapsed = (b.0 - a.0) as f64 / 60.0 * HOURS_DAY / 24.0;
    (elapsed >= 1.0 && a.1 > 0.0 && horizon_h > 0.0).then(|| Burn { lost_h: a.1 - b.1, multiple: ((a.1 - b.1) / elapsed) / (a.1 / horizon_h) })
}

/// ACT when a critical leaf is late or the slack burns at the multiple or more; WARN when slack is positive but shrinking.
pub fn burn_severity(min_slack: Option<f64>, burn: Option<&Burn>) -> Option<u8> {
    match (min_slack, burn) {
        (Some(s), _) if s < 0.0 => Some(crate::queue::ACT),
        (_, Some(b)) if b.multiple >= SLACK_BURN_X => Some(crate::queue::ACT),
        (_, Some(b)) if b.lost_h > 0.0 => Some(crate::queue::WARN),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, parent: &str, status: &str, effort: &str, after: &str, deadline: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: {status}\nparent: {parent}\nafter: {after}\neffort: {effort}\ndeadline: {deadline}\ncreated: 2026-12-24 00:00\n---\n")).unwrap()
    }

    const NOW: &str = "2026-12-24 00:00";

    #[test]
    fn forward_and_backward_pass_match_a_hand_calculation() {
        // container 1 has a deadline in 48 hours = 32 working hours; A 4h then B 6h, C 2h parallel with B, D 3h after B and C
        let tasks = vec![
            task(1, "", "todo", "", "", "2026-12-26 00:00"),
            task(2, "1", "todo", "4:00", "", ""),
            task(3, "1", "todo", "6:00", "2", ""),
            task(4, "1", "todo", "2:00", "2", ""),
            task(5, "1", "todo", "3:00", "3,4", ""),
        ];
        let p = plan(&tasks, NOW).unwrap();
        let node = |id: u32| p.iter().find(|x| x.id == id).unwrap().clone();
        assert_eq!((node(2).es, node(2).ef), (Some(0.0), Some(4.0)));
        assert_eq!((node(3).es, node(3).ef), (Some(4.0), Some(10.0)));
        assert_eq!((node(5).es, node(5).ef), (Some(10.0), Some(13.0)), "D waits for the later of B and C");
        assert_eq!(node(5).lf, Some(32.0), "the container deadline is 48 hours, 32 working hours");
        assert_eq!(node(5).slack, Some(19.0), "latest start 29 minus earliest start 10");
        assert_eq!(node(3).slack, Some(19.0));
        assert_eq!(node(4).ls, Some(27.0), "C must finish by 29 when D starts, and it takes 2");
        assert_eq!(node(4).slack, Some(23.0), "C has four more hours of slack than B, which is longer");
        assert!(node(5).critical && node(3).critical && node(2).critical && !node(4).critical, "the longest chain is the critical path");
    }

    #[test]
    fn a_cycle_is_refused_and_unknown_effort_spreads_and_is_never_zero() {
        let cyc = vec![task(1, "", "todo", "1:00", "2", ""), task(2, "", "todo", "1:00", "1", "")];
        assert!(plan(&cyc, NOW).unwrap_err().contains("cycle"));
        let tasks = vec![task(1, "", "todo", "", "", "2026-12-26 00:00"), task(2, "1", "todo", "", "", ""), task(3, "1", "todo", "2:00", "2", "")];
        let p = plan(&tasks, NOW).unwrap();
        let (a, b) = (p.iter().find(|x| x.id == 2).unwrap(), p.iter().find(|x| x.id == 3).unwrap());
        assert_eq!((a.dur, a.ef), (None, None), "no effort is unknown, not zero");
        assert_eq!((b.es, b.ef, b.slack), (None, None, None), "every leaf after an unknown is unknown");
    }

    #[test]
    fn two_workers_halve_the_duration_and_done_leaves_drop_out() {
        let mut two = task(2, "1", "todo", "4:00", "", "");
        two.set("workers", "2");
        let tasks = vec![task(1, "", "todo", "", "", "2026-12-26 00:00"), two, task(3, "1", "done", "9:00", "", ""), task(4, "1", "todo", "2:00", "3", "")];
        let p = plan(&tasks, NOW).unwrap();
        assert_eq!(p.iter().find(|x| x.id == 2).unwrap().dur, Some(2.0));
        assert!(p.iter().all(|x| x.id != 3), "a done leaf is not in the network");
        assert_eq!(p.iter().find(|x| x.id == 4).unwrap().es, Some(0.0), "a done predecessor no longer holds anything back");
    }

    #[test]
    fn do_first_ranks_by_slack_then_priority_then_deadline_and_says_why() {
        let mut a = task(2, "1", "todo", "10:00", "", "");
        a.set("priority", "C");
        let mut b = task(3, "1", "todo", "1:00", "", "");
        b.set("priority", "A");
        let tasks = vec![task(1, "", "todo", "", "", "2026-12-25 00:00"), a, b];
        let p = plan(&tasks, NOW).unwrap();
        let r = do_first(&tasks, &p);
        assert_eq!(r[0].0, 2, "the long leaf has the least slack, so it goes first although its priority is lower");
        assert!(r[0].1.contains("critical") && r[1].1.contains("slack"));
    }

    #[test]
    fn unplanned_work_shows_its_impact_before_the_owner_decides_and_its_share() {
        let mut u = task(3, "1", "todo", "8:00", "", "");
        u.set("tags", "unplanned");
        let tasks = vec![task(1, "", "todo", "", "", "2026-12-25 00:00"), task(2, "1", "todo", "4:00", "3", ""), u, task(4, "1", "todo", "12:00", "", "")];
        let i = unplanned_impact(&tasks, 3, NOW).unwrap();
        assert_eq!((i.effort_h, i.slack_dropped, i.new_critical), (8.0, vec![2], vec![2]), "leaf 2 now waits for the new leaf, loses slack and joins the critical path");
        assert_eq!(tasks.iter().filter(|x| x.id() != 3).count(), 3, "nothing was removed or moved");
        assert!((unplanned_share(&tasks).unwrap() - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_deadline_written_as_a_date_alone_means_the_end_of_that_day() {
        // found on real task files: the date-only form was silently read as no deadline
        let tasks = vec![task(1, "", "todo", "4:00", "", "2026-12-25")];
        let n = &plan(&tasks, NOW).unwrap()[0];
        // from midnight to the end of the next day is 47 hours 59 minutes of clock, 32 of them working hours, minus 4 of effort
        assert!((n.slack.unwrap() - (47.0 + 59.0 / 60.0) * 16.0 / 24.0 + 4.0).abs() < 1e-9, "{:?}", n.slack);
    }

    #[test]
    fn baseline_variance_and_slack_burn_boundaries() {
        // a forecast of eight working hours is twelve hours of clock; four clock hours late is under three working hours
        let n = Node { id: 1, preds: vec![], dur: Some(8.0), es: Some(0.0), ef: Some(8.0), ls: None, lf: None, slack: None, critical: false };
        assert_eq!(forecast_finish(&n, NOW).as_deref(), Some("2026-12-24 12:00"));
        assert!((variance_h("2026-12-24 08:00", "2026-12-24 12:00").unwrap() - 4.0 * 16.0 / 24.0).abs() < 1e-9);
        // twelve spare hours spent evenly over forty-eight working hours is a quarter hour per hour
        let day = 1440;
        let even = slack_burn(&[(0, 12.0), (day, 8.0)], 48.0, day).unwrap();
        assert!((even.multiple - 1.0).abs() < 1e-9 && even.lost_h == 4.0);
        assert_eq!(burn_severity(Some(8.0), Some(&even)), Some(crate::queue::WARN), "positive but shrinking");
        let fast = slack_burn(&[(0, 12.0), (day, 2.0)], 48.0, day).unwrap();
        assert_eq!(burn_severity(Some(2.0), Some(&fast)), Some(crate::queue::ACT), "lost at more than twice the even rate");
        assert_eq!(burn_severity(Some(-1.0), None), Some(crate::queue::ACT), "negative slack is the signal");
        // unknown is not zero: one sample, or samples older than the window, give no burn and no alert
        assert_eq!(slack_burn(&[(0, 12.0)], 48.0, 0), None);
        assert_eq!(slack_burn(&[(0, 12.0), (60, 11.0)], 48.0, 10 * day), None);
        assert_eq!(burn_severity(Some(5.0), None), None);
        // samples are taken at most once an hour
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp/slack"));
        let _ = std::fs::remove_dir_all(root);
        sample_slack(root, 100, 5.0);
        sample_slack(root, 130, 4.0);
        sample_slack(root, 170, 3.0);
        assert_eq!(slack_samples(root), vec![(100, 5.0), (170, 3.0)]);
    }
}
