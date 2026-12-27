use crate::status::Status;
use crate::task::Task;
use std::collections::{HashMap, HashSet};

/// Id and parent lookups built once, for code that asks about many tasks of one list: the queue, the schedule, the editor rows.
/// The free functions below scan the whole list on every call, which is fine for one question and quadratic for thousands.
pub struct Index<'a> {
    pos: HashMap<u32, &'a Task>,
    kids: HashMap<u32, Vec<&'a Task>>,
}

impl<'a> Index<'a> {
    pub fn new(all: &'a [Task]) -> Index<'a> {
        let mut kids: HashMap<u32, Vec<&Task>> = HashMap::new();
        for t in all {
            if let Some(p) = t.parent() {
                kids.entry(p).or_default().push(t);
            }
        }
        kids.values_mut().for_each(|v| v.sort_by_key(|t| t.id()));
        Index { pos: all.iter().map(|t| (t.id(), t)).collect(), kids }
    }

    pub fn find(&self, id: u32) -> Option<&'a Task> {
        self.pos.get(&id).copied()
    }

    pub fn has_children(&self, id: u32) -> bool {
        self.kids.contains_key(&id)
    }

    /// Same answer as `leaves_of`: the leaves under a task in pre-order, or the task itself when it is a leaf.
    pub fn leaves_of(&self, id: u32) -> Vec<&'a Task> {
        let mut out = Vec::new();
        let mut stack: Vec<&Task> = self.find(id).into_iter().collect();
        while let Some(t) = stack.pop() {
            match self.kids.get(&t.id()) {
                Some(c) => stack.extend(c.iter().rev()),
                None => out.push(t),
            }
        }
        out
    }
}

pub fn children(all: &[Task], id: u32) -> Vec<&Task> {
    let mut c: Vec<&Task> = all.iter().filter(|t| t.parent() == Some(id)).collect();
    c.sort_by_key(|t| t.id());
    c
}

pub fn find(all: &[Task], id: u32) -> Option<&Task> {
    all.iter().find(|t| t.id() == id)
}

/// Ancestors from the parent up to the root.
pub fn ancestors(all: &[Task], id: u32) -> Vec<&Task> {
    let mut out = Vec::new();
    let mut cur = find(all, id).and_then(|t| t.parent());
    while let Some(p) = cur {
        match find(all, p) {
            Some(t) if !out.iter().any(|o: &&Task| o.id() == t.id()) => {
                cur = t.parent();
                out.push(t);
            }
            _ => break,
        }
    }
    out
}

pub fn is_descendant(all: &[Task], id: u32, of: u32) -> bool {
    ancestors(all, id).iter().any(|a| a.id() == of)
}

fn leaves<'a>(all: &'a [Task], t: &'a Task, out: &mut Vec<&'a Task>) {
    let c = children(all, t.id());
    if c.is_empty() {
        out.push(t);
    }
    for k in c {
        leaves(all, k, out);
    }
}

/// The leaves under a task, or the task itself when it is a leaf.
pub fn leaves_of(all: &[Task], id: u32) -> Vec<&Task> {
    let mut out = Vec::new();
    if let Some(t) = find(all, id) {
        leaves(all, t, &mut out);
    }
    out
}

/// Container progress: leaves done over leaves not removed, weighted by effort
/// when every leaf has one, else equal. Returns (done, total) in the same unit; (0, 0) when nothing counts.
pub fn progress(all: &[Task], id: u32) -> (u32, u32) {
    let Some(t) = find(all, id) else { return (0, 0) };
    let mut ls = Vec::new();
    leaves(all, t, &mut ls);
    ls.retain(|l| l.status() != Ok(Status::Cancelled));
    let weighted = !ls.is_empty() && ls.iter().all(|l| l.effort_minutes().is_some_and(|m| m > 0));
    let w = |l: &Task| if weighted { l.effort_minutes().unwrap_or(1) } else { 1 };
    let total = ls.iter().map(|l| w(l)).sum();
    let done = ls.iter().filter(|l| l.status() == Ok(Status::Done)).map(|l| w(l)).sum();
    (done, total)
}

/// Tasks in `after` that are not yet done or removed.
pub fn blockers<'a>(all: &'a [Task], t: &Task) -> Vec<&'a Task> {
    t.after()
        .into_iter()
        .filter_map(|i| find(all, i))
        .filter(|b| !matches!(b.status(), Ok(Status::Done) | Ok(Status::Cancelled)))
        .collect()
}

/// The tasks `t` follows that have not even reached review: work on `t` waits for these. A blocker in review does not stop work on `t`,
/// only its approval and done (see `blockers`).
pub fn unready<'a>(all: &'a [Task], t: &Task) -> Vec<&'a Task> {
    blockers(all, t).into_iter().filter(|b| !matches!(b.status(), Ok(Status::Review))).collect()
}

fn words_of(s: &str) -> HashSet<String> {
    const SKIP: [&str; 8] = ["the", "and", "for", "with", "from", "that", "this", "into"];
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3 && !SKIP.contains(w)).map(String::from).collect()
}

/// Which chain a new task belongs to: every task that has subtasks is a chain, ranked by how many words of `title` appear in its own
/// title (3 points a word), its tags (2) and its subtasks' titles (1). Each line says the score, the chain, how much is done, and its
/// tail: the open subtasks nothing else follows, which is where a task that continues the chain goes (`add --after`). Best first.
pub fn where_chains(all: &[Task], title: &str, limit: usize) -> Vec<String> {
    let want = words_of(title);
    let mut scored: Vec<(usize, &Task)> = all
        .iter()
        .filter(|c| !matches!(c.status(), Ok(Status::Cancelled)) && !children(all, c.id()).is_empty())
        .map(|c| {
            let kids = children(all, c.id());
            let own = words_of(c.title());
            let tags: HashSet<String> = c.tags().iter().flat_map(|t| words_of(t)).collect();
            let below: HashSet<String> = kids.iter().flat_map(|k| words_of(k.title())).collect();
            let hit = |set: &HashSet<String>| want.iter().filter(|w| set.contains(*w)).count();
            (3 * hit(&own) + 2 * hit(&tags) + hit(&below), c)
        })
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by_key(|(s, c)| (std::cmp::Reverse(*s), c.id()));
    scored
        .into_iter()
        .take(limit)
        .map(|(s, c)| {
            let kids = children(all, c.id());
            let (done, total) = progress(all, c.id());
            let ends: Vec<&&Task> = kids.iter().filter(|k| !matches!(k.status(), Ok(Status::Done) | Ok(Status::Cancelled)) && !kids.iter().any(|o| o.after().contains(&k.id()))).collect();
            let mut tail: Vec<String> = ends.iter().take(4).map(|k| format!("{} {}", k.id(), k.title())).collect();
            if ends.len() > 4 {
                tail.push(format!("and {} more", ends.len() - 4));
            }
            format!("score {s}: {} {} ({done}/{total} done); tail: {}", c.id(), c.title(), if tail.is_empty() { "none open".to_string() } else { tail.join("; ") })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, parent: Option<u32>, status: &str, effort: &str) -> Task {
        let p = parent.map(|p| p.to_string()).unwrap_or_default();
        Task::parse(&format!("---\nid: {id}\ntitle: t{id}\nstatus: {status}\nparent: {p}\neffort: {effort}\nafter: \n---\n")).unwrap()
    }

    fn named(id: u32, title: &str, parent: Option<u32>, after: &str) -> Task {
        let p = parent.map(|p| p.to_string()).unwrap_or_default();
        Task::parse(&format!("---\nid: {id}\ntitle: {title}\nstatus: todo\nparent: {p}\neffort: \nafter: {after}\n---\n")).unwrap()
    }

    #[test]
    fn where_ranks_the_chains_by_shared_words_and_names_the_tail() {
        // chain 10 = a b c with a -> b -> c, chain 20 = e f
        let all = [
            named(10, "Release the website", None, ""),
            named(1, "Write copy", Some(10), ""),
            named(2, "Design the pages", Some(10), "1"),
            named(3, "Publish website", Some(10), "2"),
            named(20, "Backup the database", None, ""),
            named(4, "Dump tables", Some(20), ""),
            named(5, "Restore test", Some(20), "4"),
        ];
        let got = where_chains(&all, "Add a website footer", 5);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].starts_with("score 4: 10 Release the website (0/3 done); tail: 3 Publish website"), "only the end of the chain is the tail: {got:?}");
        assert!(where_chains(&all, "Zebra crossing", 5).is_empty(), "no shared word, no chain");
        assert!(where_chains(&all, "Dump", 5)[0].contains("20 Backup the database"));
    }

    #[test]
    fn progress_equal_weights_and_removed_excluded() {
        let all = [task(1, None, "doing", ""), task(2, Some(1), "done", ""), task(3, Some(1), "todo", ""), task(4, Some(1), "cancelled", "")];
        assert_eq!(progress(&all, 1), (1, 2));
        assert_eq!(progress(&all, 2), (1, 1));
    }

    #[test]
    fn progress_weighted_by_effort() {
        let all = [task(1, None, "doing", ""), task(2, Some(1), "done", "3:00"), task(3, Some(1), "todo", "1:00")];
        assert_eq!(progress(&all, 1), (180, 240));
    }

    #[test]
    fn ancestors_and_cycle_safe() {
        let all = [task(1, Some(2), "todo", ""), task(2, Some(1), "todo", "")];
        assert_eq!(ancestors(&all, 1).len(), 2);
    }
}
