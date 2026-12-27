//! Chains and automation: a chain is the leaves under a task in order. Arming is the owner's key press for that chain only,
//! recorded as an `arm` event; the armed chain launches fresh sessions one leaf at a time and stops at the first human leaf, review, wait,
//! a leaf whose predecessor is not done, a leaf already tried in this run, an ACT alert or the limit of leaves per run.
use crate::event::{Arm, Event, EventKind, Payload};
use crate::status::Status;
use crate::task::Task;
use crate::tree;

/// Fact auto_max_leaves: leaves one arming may launch.
pub const MAX_LEAVES: usize = 8;

/// The leaves of a chain in order; a leaf is its own chain.
pub fn leaves(tasks: &[Task], root: u32) -> Vec<&Task> {
    fn walk<'a>(tasks: &'a [Task], id: u32, out: &mut Vec<&'a Task>) {
        let kids = tree::children(tasks, id);
        match (kids.is_empty(), tree::find(tasks, id)) {
            (true, Some(t)) => out.push(t),
            _ => kids.iter().for_each(|k| walk(tasks, k.id(), out)),
        }
    }
    let mut v = vec![];
    walk(tasks, root, &mut v);
    v.sort_by_key(|t| t.id());
    v
}

/// The open leaves of the AON network in two orders: by early start as planned, and packed. Packed keeps every `after` link but,
/// whenever it can, stays on the kind of work it just did, so ai leaves run together and the human steps do not cut them up.
pub struct Packed {
    pub current: Vec<u32>,
    pub packed: Vec<u32>,
}

pub fn pack(tasks: &[Task], nodes: &[crate::schedule::Node]) -> Packed {
    use crate::status::Status;
    use std::collections::{HashMap, HashSet};
    let live: HashSet<u32> = tasks.iter().filter(|t| tree::children(tasks, t.id()).is_empty() && !matches!(t.status(), Ok(Status::Done) | Ok(Status::Cancelled))).map(|t| t.id()).collect();
    let by: HashMap<u32, &crate::schedule::Node> = nodes.iter().filter(|n| live.contains(&n.id)).map(|n| (n.id, n)).collect();
    let mut ids: Vec<u32> = by.keys().copied().collect();
    ids.sort_by(|a, b| by[a].es.unwrap_or(f64::MAX).partial_cmp(&by[b].es.unwrap_or(f64::MAX)).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
    let ai = |id: u32| tree::find(tasks, id).is_some_and(|t| !t.is_human());
    let ready = |id: u32, done: &HashSet<u32>| by[&id].preds.iter().filter(|p| by.contains_key(p)).all(|p| done.contains(p));
    let (mut done, mut packed) = (HashSet::new(), vec![]);
    let mut kind = ids.first().map(|i| ai(*i));
    while packed.len() < ids.len() {
        let avail: Vec<u32> = ids.iter().copied().filter(|i| !done.contains(i) && ready(*i, &done)).collect();
        let Some(pick) = avail.iter().copied().find(|i| Some(ai(*i)) == kind).or_else(|| avail.first().copied()) else { break };
        kind = Some(ai(pick));
        done.insert(pick);
        packed.push(pick);
    }
    Packed { current: ids, packed }
}

/// How many separate ai runs a sequence has: each change from a human leaf back to an ai leaf starts a new one.
pub fn ai_runs(tasks: &[Task], seq: &[u32]) -> usize {
    let ai = |id: u32| tree::find(tasks, id).is_some_and(|t| !t.is_human());
    seq.iter().enumerate().filter(|(i, id)| ai(**id) && (*i == 0 || !ai(seq[i - 1]))).count()
}

/// The chains that are armed now: the last arm event of each root says on or off.
pub fn armed(events: &[Event]) -> Vec<u32> {
    let mut out: Vec<u32> = vec![];
    for e in events.iter().filter(|e| e.is(EventKind::Arm)) {
        let Some(id) = e.task else { continue };
        out.retain(|x| *x != id);
        if matches!(e.payload, Payload::Arm { arm: Arm::On }) {
            out.push(id);
        }
    }
    out
}

/// The leaves this arming has launched so far: launch events with the chain's detail after the last arm-on event.
pub fn launched(events: &[Event], root: u32) -> Vec<u32> {
    let from = events.iter().rposition(|e| e.is(EventKind::Arm) && e.task == Some(root) && matches!(e.payload, Payload::Arm { arm: Arm::On })).map(|i| i + 1).unwrap_or(events.len());
    let tag = format!("armed chain {root}");
    events[from.min(events.len())..].iter().filter(|e| matches!(&e.payload, Payload::Launch { by, .. } if *by == tag)).filter_map(|e| e.task).collect()
}

/// Leaves of the chain, or of two chains that run together, whose deliverables name the same file: each pair with the shared value.
pub fn overlaps(tasks: &[Task], root: u32) -> Vec<(u32, u32, String)> {
    let leaves = leaves(tasks, root);
    let vals: Vec<(u32, Vec<String>)> = leaves.iter().map(|t| (t.id(), crate::store::Store::deliverables(t).unwrap_or_default().into_iter().map(|d| d.value).collect())).collect();
    let mut out = vec![];
    for (i, (a, av)) in vals.iter().enumerate() {
        for (b, bv) in vals.iter().skip(i + 1) {
            if let Some(v) = av.iter().find(|x| bv.contains(x)) {
                out.push((*a, *b, v.clone()));
            }
        }
    }
    out
}

/// Why the chain does not go on, or the next leaf to launch. Err is the plain reason shown on the chain page.
pub fn next(tasks: &[Task], events: &[Event], root: u32, alert: bool) -> Result<u32, String> {
    let tried = launched(events, root);
    if tried.len() >= MAX_LEAVES {
        return Err(format!("stopped: the limit of {MAX_LEAVES} leaves per run was reached"));
    }
    if alert {
        return Err("stopped: an ACT alert is open".into());
    }
    if let Some((a, b, v)) = overlaps(tasks, root).first() {
        return Err(format!("refused: leaves {a} and {b} both name {v}; two agents would write the same file"));
    }
    for leaf in leaves(tasks, root) {
        let st = leaf.status().unwrap_or(Status::Todo);
        if matches!(st, Status::Done | Status::Cancelled) {
            continue;
        }
        if leaf.is_human() {
            return Err(format!("stopped at the human leaf {} {}", leaf.id(), leaf.title()));
        }
        if !matches!(st, Status::Todo | Status::Next) {
            return Err(format!("stopped at leaf {} which is {}", leaf.id(), st.as_str()));
        }
        if !tree::blockers(tasks, leaf).is_empty() {
            return Err(format!("stopped: leaf {} waits for a predecessor", leaf.id()));
        }
        if tried.contains(&leaf.id()) {
            return Err(format!("stopped: leaf {} was already tried in this run", leaf.id()));
        }
        return Ok(leaf.id());
    }
    Err("the chain is finished: every leaf is done".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, parent: &str, status: &str, who: &str, after: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: {status}\nparent: {parent}\nafter: {after}\nwho: {who}\ncreated: 2026-12-20 00:00\n---\n")).unwrap()
    }

    fn event(kind: &str, a: &str, task: u32, detail: &str) -> Event {
        Event::new("2026-12-24 10:00", "h", "agentmon", "owner", Some(task), Payload::parse(kind, [a, "", detail]).unwrap())
    }

    #[test]
    fn overlapping_deliverables_block_chain() {
        let leaf = |id: u32, file: &str| Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: todo\nparent: 1\nafter: \nwho: ai\ndeliverable: code|{file}|abc|\ncreated: 2026-12-20 00:00\n---\n")).unwrap();
        let tasks = vec![task(1, "", "todo", "ai", ""), leaf(2, "src/a.rs"), leaf(3, "src/b.rs"), leaf(4, "src/a.rs")];
        assert_eq!(overlaps(&tasks, 1), vec![(2, 4, "src/a.rs".to_string())]);
        let err = next(&tasks, &[event("arm", "on", 1, "")], 1, false).unwrap_err();
        assert!(err.contains("2 and 4") && err.contains("src/a.rs"), "the chain refuses to start and names both leaves: {err}");
        let fine = vec![task(1, "", "todo", "ai", ""), leaf(2, "src/a.rs"), leaf(3, "src/b.rs")];
        assert!(overlaps(&fine, 1).is_empty() && next(&fine, &[], 1, false).is_ok());
    }

    #[test]
    fn arm_and_disarm_come_from_the_last_event_and_a_restart_loses_nothing() {
        let log = vec![event("arm", "on", 1, "owner key"), event("arm", "on", 5, "owner key"), event("arm", "off", 1, "owner key")];
        assert_eq!(armed(&log), vec![5]);
        assert!(armed(&[]).is_empty());
    }

    #[test]
    fn the_chain_runs_ai_leaves_in_order_and_stops_at_each_gate() {
        let tasks = vec![task(1, "", "todo", "ai", ""), task(2, "1", "done", "ai", ""), task(3, "1", "todo", "ai", ""), task(4, "1", "todo", "human", ""), task(5, "1", "todo", "ai", "")];
        let log = vec![event("arm", "on", 1, "")];
        assert_eq!(next(&tasks, &log, 1, false), Ok(3), "the done leaf is skipped, the next ai leaf goes");
        assert!(next(&tasks, &log, 1, true).unwrap_err().contains("ACT alert"));
        let mut log2 = log.clone();
        log2.push(event("launch", "act", 3, "armed chain 1"));
        assert!(next(&tasks, &log2, 1, false).unwrap_err().contains("already tried"), "a leaf is launched once per arming");
        let tasks2 = vec![task(1, "", "todo", "ai", ""), task(3, "1", "done", "ai", ""), task(4, "1", "todo", "human", ""), task(5, "1", "todo", "ai", "")];
        assert!(next(&tasks2, &log, 1, false).unwrap_err().contains("human leaf 4"), "the run never passes a human leaf");
        let tasks3 = vec![task(1, "", "todo", "ai", ""), task(3, "1", "review", "ai", "")];
        assert!(next(&tasks3, &log, 1, false).unwrap_err().contains("review"));
        let tasks4 = vec![task(1, "", "todo", "ai", ""), task(3, "1", "todo", "ai", "9"), task(9, "1", "todo", "ai", "")];
        assert!(next(&tasks4, &log, 1, false).unwrap_err().contains("predecessor"), "the first leaf in order waits, so the chain stops and never skips ahead");
    }

    #[test]
    fn the_limit_of_leaves_per_run_stops_the_chain_and_a_new_arming_starts_a_new_run() {
        let tasks: Vec<Task> = std::iter::once(task(1, "", "todo", "ai", "")).chain((2..=12).map(|i| task(i, "1", "todo", "ai", ""))).collect();
        let mut log = vec![event("arm", "on", 1, "")];
        for i in 2..2 + MAX_LEAVES as u32 {
            log.push(event("launch", "act", i, "armed chain 1"));
        }
        assert!(next(&tasks, &log, 1, false).unwrap_err().contains("limit"));
        log.push(event("arm", "off", 1, ""));
        log.push(event("arm", "on", 1, ""));
        assert!(next(&tasks, &log, 1, false).is_ok(), "arming again starts a new run");
    }
}
