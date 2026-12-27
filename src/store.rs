use crate::deliverable::{Deliverable, Kind};
use crate::git::{diff_size, run_git, snapshot, R};
use crate::status::Status;
use crate::task::{Field, Task, Who};
use crate::tree;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::process::Command;

/// Review size limit in changed lines (fact review_limit_lines).
pub const REVIEW_LIMIT_LINES: usize = 400;

/// Who is acting. Every write records it in the `by` field or the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Owner,
    Agent { name: String, assigned: u32 },
}

impl Actor {
    pub fn name(&self) -> &str {
        match self {
            Actor::Owner => "owner",
            Actor::Agent { name, .. } => name,
        }
    }
}

/// A title stays one short line; the detail goes in the brief.
pub const TITLE_MAX: usize = 80;

fn title_ok(title: &str) -> R<()> {
    let n = title.chars().count();
    if n > TITLE_MAX {
        return Err(format!("title is {n} characters, the limit is {TITLE_MAX}; put the detail in the brief"));
    }
    Ok(())
}

/// One line of the flat review list: a deliverable, the task it belongs to and its number in that task (see `Store::review_list`).
#[derive(Debug, PartialEq, Eq)]
pub struct ReviewEntry {
    pub task: u32,
    pub title: String,
    pub depth: usize,
    pub index: usize,
    pub d: Deliverable,
}

/// A page of the flat review list plus the totals over the whole list.
#[derive(Debug)]
pub struct ReviewList {
    pub entries: Vec<ReviewEntry>,
    pub total: usize,
    pub approved: usize,
    pub unexplained: usize,
}

/// What `Store::add` needs to make a task. Name only what differs from the empty default: tags, effort and deadline are empty, the task is the agent's.
pub struct NewTask<'a> {
    pub title: &'a str,
    pub parent: Option<u32>,
    pub who: Who,
    pub tags: &'a str,
    pub effort: &'a str,
    pub deadline: &'a str,
}

impl Default for NewTask<'_> {
    fn default() -> Self {
        NewTask { title: "", parent: None, who: Who::Ai, tags: "", effort: "", deadline: "" }
    }
}

/// A git repository holding one file per task in `tasks/`.
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn open(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    fn marker(&self) -> R<PathBuf> {
        Ok(self.root.join(run_git(&self.root, &["rev-parse", "--git-path", "agentmon-sync-failed"])?))
    }

    pub fn load_all(&self) -> R<Vec<Task>> {
        let mut out = Vec::new();
        let rd = match std::fs::read_dir(self.root.join("tasks")) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out), // a new store has no tasks yet
            Err(e) => return Err(format!("tasks/: {e}")),
        };
        let paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("md")).collect();
        let read = |p: &PathBuf| -> R<Task> { Task::parse(&std::fs::read_to_string(p).map_err(|er| er.to_string())?).map_err(|er| format!("{p:?}: {er}")) };
        // trial: 20000 files take 206 ms on one thread and 46 ms on eight; a small store stays on one thread
        let threads = if paths.len() < 500 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) };
        if threads == 1 {
            for p in &paths {
                out.push(read(p)?);
            }
        } else {
            let parts: Vec<R<Vec<Task>>> = std::thread::scope(|sc| {
                let hs: Vec<_> = paths.chunks(paths.len().div_ceil(threads)).map(|c| sc.spawn(move || c.iter().map(read).collect::<R<Vec<Task>>>())).collect();
                hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("a reader thread panicked".into()))).collect()
            });
            for part in parts {
                out.extend(part?);
            }
        }
        out.sort_by_key(|t| t.id());
        Ok(out)
    }

    /// The chains: one file per chain in `chains/`, same file format as a task (id, title, parent chain, by, created).
    pub fn load_chains(&self) -> R<Vec<Task>> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(self.root.join("chains")) else { return Ok(out) };
        for e in rd.flatten() {
            if e.path().extension().and_then(|x| x.to_str()) == Some("md") {
                let text = std::fs::read_to_string(e.path()).map_err(|er| er.to_string())?;
                out.push(Task::parse(&text).map_err(|er| format!("{:?}: {er}", e.path()))?);
            }
        }
        out.sort_by_key(|t| t.id());
        Ok(out)
    }

    /// Add a chain, optionally nested in a parent chain. The owner and agents may both define chains.
    pub fn add_chain(&self, actor: &Actor, title: &str, parent: Option<u32>, now: &str) -> R<u32> {
        title_ok(title)?;
        if title.trim().is_empty() {
            return Err("empty title".into());
        }
        if self.marker()?.exists() {
            return Err("writes are stopped: the last sync failed (pull was not a fast-forward); fix the repository first".into());
        }
        let all = self.load_chains()?;
        if let Some(p) = parent {
            tree::find(&all, p).ok_or(format!("no parent chain {p}"))?;
        }
        let id = all.iter().map(|t| t.id()).max().unwrap_or(0) + 1;
        let mut c = Task { fields: vec![], body: String::new() };
        for (k, v) in [("id", id.to_string()), ("title", title.trim().into()), ("parent", parent.map(|p| p.to_string()).unwrap_or_default()), ("by", actor.name().into()), ("created", now.into())] {
            c.set(k, &v);
        }
        std::fs::create_dir_all(self.root.join("chains")).map_err(|e| e.to_string())?;
        std::fs::write(self.root.join(format!("chains/{id:04}.md")), c.render()).map_err(|e| e.to_string())?;
        run_git(&self.root, &["add", "chains"])?;
        run_git(&self.root, &["commit", "-q", "-m", &format!("add: chain {title} ({id}) by {}", actor.name())])?;
        Ok(id)
    }

    pub fn get(&self, id: u32) -> R<Task> {
        self.load_all()?.into_iter().find(|t| t.id() == id).ok_or(format!("no task {id}"))
    }

    /// Exclusive lock for one writing command, from its read of the store to its commit: two writers share neither a commit
    /// nor a stale view. The operating system frees it when the process ends, so a killed writer leaves nothing behind.
    pub fn lock(&self) -> R<std::fs::File> {
        let path = self.root.join(run_git(&self.root, &["rev-parse", "--git-path", "agentmon.lock"])?);
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).map_err(|e| format!("lock: {e}"))?;
        f.lock().map_err(|e| format!("lock: {e}"))?;
        Ok(f)
    }

    /// Write a task and commit it. Writes stop while the last sync failed.
    /// shortcut: one commit per change; undo reverts exactly one change, so batch only if the history gets too noisy.
    fn write(&self, t: &Task, msg: &str) -> R<()> {
        if self.marker()?.exists() {
            return Err("writes are stopped: the last sync failed (pull was not a fast-forward); fix the repository first".into());
        }
        std::fs::create_dir_all(self.root.join("tasks")).map_err(|e| e.to_string())?;
        // written beside the repository files and renamed into place, so a reader never meets a half-written task
        let tmp = self.root.join(run_git(&self.root, &["rev-parse", "--git-path", "agentmon-write.tmp"])?);
        std::fs::write(&tmp, t.render()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.root.join(format!("tasks/{:04}.md", t.id()))).map_err(|e| e.to_string())?;
        run_git(&self.root, &["add", "tasks", "proofs"]).or_else(|_| run_git(&self.root, &["add", "tasks"]))?;
        // an edit that sets a field to the value it already has changes nothing and makes no commit
        if run_git(&self.root, &["diff", "--cached", "--quiet"]).is_ok() {
            return Ok(());
        }
        run_git(&self.root, &["commit", "-q", "-m", msg]).map(|_| ())
    }

    /// May the actor act on this task (log, deliverable, doing and review)? The owner always; an agent on
    /// its assigned task and on tasks it created.
    pub(crate) fn touches(actor: &Actor, t: &Task) -> bool {
        match actor {
            Actor::Owner => true,
            Actor::Agent { name, assigned } => t.id() == *assigned || t.get("by") == Some(name.as_str()),
        }
    }

    pub(crate) fn deny(actor: &Actor, what: &str) -> String {
        format!("{} may not {what}", actor.name())
    }

    /// Title and explain the newest deliverable of a task, for deliverables the monitor makes itself (a proof run, a code snapshot),
    /// so the input guard does not lock the task.
    fn describe_new_deliverable(&self, actor: &Actor, id: u32, title: &str, parts: [&str; 5], now: &str) -> R<()> {
        let n = Self::deliverables(&self.get(id)?)?.len() - 1;
        let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
        self.set_deliverable_explanation(actor, id, n, &parts, now)?; // first: the guard refuses a title on an unexplained task
        self.set_deliverable_title(actor, id, n, title, now)
    }

    /// Test helper: add a deliverable and explain it at once, so the input guard lets the test go on.
    pub fn add_explained(&self, actor: &Actor, id: u32, kind: Kind, value: &str, now: &str) -> R<()> {
        self.add_deliverable(actor, id, kind, value, now)?;
        let n = Self::deliverables(&self.get(id)?)?.len() - 1;
        let parts: Vec<String> = ["what", "why", "look", "not", "current"].iter().map(|s| s.to_string()).collect();
        self.set_deliverable_explanation(actor, id, n, &parts, now)
    }

    /// Input guard: a task with a deliverable that has no explanation cannot be changed until it is explained.
    /// Exempt: log, explain, summary and removing a deliverable, so the block can always be lifted. A program deliverable is explained
    /// like any other (its value is already the steps).
    pub(crate) fn guard_explained(t: &Task) -> R<()> {
        let bad: Vec<String> = Self::deliverables(t).unwrap_or_default().iter().enumerate().filter(|(_, d)| d.explanation.is_empty()).map(|(i, _)| i.to_string()).collect();
        if bad.is_empty() {
            return Ok(());
        }
        Err(format!("task {} has deliverable {} with no explanation; write it first: mon deliverable explain {} N WHAT WHY LOOK NOT STATUS", t.id(), bad.join(", "), t.id()))
    }

    pub fn add(&self, actor: &Actor, task: NewTask, now: &str) -> R<u32> {
        let NewTask { title, parent, who, tags, effort, deadline } = task;
        title_ok(title)?;
        if title.trim().is_empty() {
            return Err("empty title".into());
        }
        let all = self.load_all()?;
        if let Some(p) = parent {
            tree::find(&all, p).ok_or(format!("no parent task {p}"))?;
        }
        let mut tags = tags.to_string();
        if let Actor::Agent { .. } = actor {
            // any agent may add under any task; a root task stays the owner's
            parent.ok_or_else(|| Self::deny(actor, "add a task with no parent"))?;
            tags = if tags.is_empty() { "proposed".into() } else { format!("{tags},proposed") };
        }
        let id = all.iter().map(|t| t.id()).max().unwrap_or(0) + 1;
        let mut t = Task { fields: vec![], body: "\n## Log\n".into() };
        for (k, v) in [
            ("id", id.to_string()), ("title", title.into()), ("status", "todo".into()), ("priority", "C".into()),
            ("tags", tags), ("deadline", deadline.into()), ("scheduled", String::new()), ("effort", effort.into()),
            ("repeat", String::new()), ("parent", parent.map(|p| p.to_string()).unwrap_or_default()), ("after", String::new()),
            ("who", who.as_str().into()), ("by", actor.name().into()), ("created", now.into()), ("closed", String::new()),
        ] {
            t.set(k, &v);
        }
        self.write(&t, &format!("add: {title} ({id}) by {}", actor.name()))?;
        Ok(id)
    }

    /// Change one field. Any agent may edit any task.
    pub fn update(&self, actor: &Actor, id: u32, key: &str, value: &str) -> R<()> {
        let field = Field::parse(key);
        // an unknown key that only looks like the deliverable field (`deliverables`) must not become a stray front-matter line
        if field.is_some_and(|f| !f.is_updatable()) || (field.is_none() && key.starts_with("deliverable")) {
            return Err(format!("{key} is not changed with update"));
        }
        if field == Some(Field::Title) {
            title_ok(value.trim())?;
        }
        let mut t = self.get(id)?;
        Self::guard_explained(&t)?;
        if matches!(actor, Actor::Agent { .. }) {
            if t.tags().contains(&"proposed") && field == Some(Field::Tags) && !value.split([',', ' ']).any(|g| g == "proposed") {
                return Err(Self::deny(actor, "accept its own proposed task"));
            }
        }
        if field == Some(Field::Parent) && !value.trim().is_empty() {
            let p: u32 = value.trim().parse().map_err(|_| "parent is a task number, or empty for a root task".to_string())?;
            let all = self.load_all()?;
            tree::find(&all, p).ok_or(format!("no task {p}"))?;
            if p == id || tree::is_descendant(&all, p, id) {
                return Err("cannot move a task under itself or one of its own descendants".into());
            }
        }
        if field == Some(Field::Chain) && !value.trim().is_empty() {
            let c: u32 = value.trim().parse().map_err(|_| "chain is a chain number, or empty for no chain".to_string())?;
            tree::find(&self.load_chains()?, c).ok_or(format!("no chain {c}"))?;
        }
        if field == Some(Field::Baseline) && t.get(key).is_some_and(|b| !b.is_empty()) {
            return Err("the baseline is written once and not changed".into());
        }
        t.set(key, value.trim());
        self.write(&t, &format!("update: {key} of {id} by {}", actor.name()))
    }

    pub fn log(&self, actor: &Actor, id: u32, text: &str, now: &str) -> R<()> {
        let mut t = self.get(id)?;
        if !Self::touches(actor, &t) {
            return Err(Self::deny(actor, "log on a task that is not its own"));
        }
        t.add_log(now, &format!("{}: {text}", actor.name()));
        self.write(&t, &format!("log: {id} by {}", actor.name()))
    }

    /// Why this task cannot be done yet, or Ok: every listed
    /// deliverable valid and approved, every child done or removed, and at least one deliverable of its own or below it (a parent's
    /// deliverables are its descendants', so a parent needs none of its own while deliverables exist below,
    /// and they are approved when their own tasks are done). No force option.
    pub fn check_done(&self, all: &[Task], t: &Task) -> R<()> {
        let ds = Self::deliverables(t)?;
        if Self::review_list(all, t.id(), 0, 0)?.total == 0 {
            return Err("a task with no deliverable of its own or below it cannot be done".into());
        }
        for d in &ds {
            d.check(&self.root)?;
            if !d.is_approved() {
                return Err(format!("{} {}: not approved by the owner", d.kind, d.value));
            }
        }
        for c in tree::children(all, t.id()) {
            if !matches!(c.status(), Ok(Status::Done) | Ok(Status::Cancelled)) {
                return Err(format!("child {} ({}) is not done or removed", c.id(), c.title()));
            }
        }
        Ok(())
    }

    /// Why this task cannot go to review yet: review is "built and tested", so it needs at least one
    /// deliverable, of its own or anywhere below it (a parent's deliverables are its descendants', checked on their own tasks), and
    /// every deliverable of its own must be recorded, exist and be unchanged since. For the owner and for agents.
    pub fn check_review(&self, all: &[Task], t: &Task) -> R<()> {
        let ds = Self::deliverables(t)?;
        if Self::review_list(all, t.id(), 0, 0)?.total == 0 {
            return Err("a task with no deliverable of its own or below it cannot go to review: add one with `deliverable add`, then `deliverable record`".into());
        }
        for d in &ds {
            d.check(&self.root).map_err(|e| format!("cannot go to review: {e}"))?;
        }
        Ok(())
    }

    pub fn set_status(&self, actor: &Actor, id: u32, to: Status, reason: &str, now: &str) -> R<()> {
        let all = self.load_all()?;
        let mut t = tree::find(&all, id).ok_or(format!("no task {id}"))?.clone();
        let from = t.status()?;
        Self::guard_explained(&t)?;
        if let Actor::Agent { name, .. } = actor {
            let own_proposed = t.get("by") == Some(name.as_str()) && t.tags().contains(&"proposed");
            // An approved task can come back: when the owner approved but has more feedback, the agent reopens it
            // (done to todo, doing or review, with a note; a removed task stays removed). Done and approval stay the owner's.
            let reopen = from == Status::Done && matches!(to, Status::Todo | Status::Doing | Status::Review);
            let may = match to {
                _ if reopen => true,
                Status::Doing | Status::Handover | Status::Review => Self::touches(actor, &t) && !matches!(from, Status::Done | Status::Cancelled),
                Status::Cancelled => own_proposed,
                _ => false,
            };
            if !may {
                return Err(Self::deny(actor, &format!("set {} on task {id}", to.as_str())));
            }
        }
        if to == Status::Cancelled && reason.trim().is_empty() {
            return Err("removed needs a reason".into());
        }
        if to == Status::Handover && reason.trim().is_empty() {
            return Err("handover needs a note: what is done, the next step, what was tested".into());
        }
        if to == Status::Done {
            Self::check_blockers(&all, &t, "done")?;
            self.check_done(&all, &t)?;
        }
        if to == Status::Review {
            self.check_review(&all, &t)?;
        }
        if matches!(from, Status::Done | Status::Cancelled) && !matches!(to, Status::Done | Status::Cancelled) && reason.trim().is_empty() {
            return Err("reopening needs a note".into());
        }
        t.set("status", to.as_str());
        t.set("closed", if matches!(to, Status::Done | Status::Cancelled) { now } else { "" });
        let why = if reason.is_empty() { String::new() } else { format!(" ({reason})") };
        t.add_log(now, &format!("{}: status {} -> {}{why}", actor.name(), from.display(), to.display()));
        self.write(&t, &format!("status: {id} {} by {}", to.display(), actor.name()))
    }

    pub fn deliverables(t: &Task) -> R<Vec<Deliverable>> {
        t.get_all("deliverable").into_iter().map(Deliverable::parse).collect()
    }

    /// The deliverables page of a task is one FLAT list: the task's own deliverables and those of every descendant at
    /// every depth, each with the task it belongs to, not grouped and not a page to descend into. Those still to be reviewed (not approved)
    /// come first, then the approved ones; inside each, tree order. Paged (`after` skipped, at most `limit`) because a parent can hold
    /// dozens; the totals cover the whole list.
    pub fn review_list(all: &[Task], id: u32, after: usize, limit: usize) -> R<ReviewList> {
        let t = tree::find(all, id).ok_or(format!("no task {id}"))?;
        // depth-first from the task itself, children in id order; `seen` stops a broken parent loop from running forever
        let mut order: Vec<(&Task, usize)> = Vec::new();
        let mut seen: HashSet<u32> = HashSet::from([id]);
        let mut stack: Vec<(&Task, usize)> = vec![(t, 0)];
        while let Some((cur, depth)) = stack.pop() {
            let mut kids = tree::children(all, cur.id());
            kids.sort_by_key(|c| std::cmp::Reverse(c.id())); // popped smallest id first
            for c in kids {
                if seen.insert(c.id()) {
                    stack.push((c, depth + 1));
                }
            }
            order.push((cur, depth));
        }
        let mut entries: Vec<ReviewEntry> = vec![];
        for (task, depth) in order {
            for (index, d) in Self::deliverables(task)?.into_iter().enumerate() {
                entries.push(ReviewEntry { task: task.id(), title: task.title().to_string(), depth, index, d });
            }
        }
        entries.sort_by_key(|e| e.d.is_approved()); // stable: false (to review) first, tree order kept inside each half
        let (total, approved) = (entries.len(), entries.iter().filter(|e| e.d.is_approved()).count());
        let unexplained = entries.iter().filter(|e| e.d.explanation.is_empty()).count();
        let entries = entries.into_iter().skip(after).take(limit).collect();
        Ok(ReviewList { entries, total, approved, unexplained })
    }

    fn save_deliverables(&self, t: &mut Task, ds: &[Deliverable]) {
        t.fields.retain(|(k, _)| Field::parse(k) != Some(Field::Deliverable));
        // keep the list next to `after`, before who and by
        let pos = t.fields.iter().position(|(k, _)| Field::parse(k) == Some(Field::Who)).unwrap_or(t.fields.len());
        for (i, d) in ds.iter().enumerate() {
            t.fields.insert(pos + i, (Field::Deliverable.to_string(), d.render()));
        }
    }

    /// Add a typed deliverable and record it if it already exists.
    pub fn add_deliverable(&self, actor: &Actor, id: u32, kind: Kind, value: &str, now: &str) -> R<()> {
        let mut t = self.get(id)?;
        if !Self::touches(actor, &t) {
            return Err(Self::deny(actor, "add a deliverable to a task that is not its own"));
        }
        Self::guard_explained(&t)?;
        let mut ds = Self::deliverables(&t)?;
        let mut d = Deliverable::new(kind, value)?;
        let _ = d.record(&self.root); // a deliverable that does not exist yet stays unrecorded
        ds.push(d);
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &format!("{}: deliverable {kind} {value}", actor.name()));
        self.write(&t, &format!("deliverable: {kind} for {id} by {}", actor.name()))
    }

    /// Name a deliverable: `Role: what it is` (see `deliverable::check_title`). The title is not hashed, so it never undoes an approval.
    pub fn set_deliverable_title(&self, actor: &Actor, id: u32, index: usize, title: &str, now: &str) -> R<()> {
        let mut t = self.get(id)?;
        Self::guard_explained(&t)?;
        let mut ds = Self::deliverables(&t)?;
        let d = ds.get_mut(index).ok_or("no such deliverable")?;
        crate::deliverable::check_title(d.kind, title.trim())?;
        d.title = title.trim().to_string();
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &format!("{}: deliverable {index} titled {}", actor.name(), title.trim()));
        self.write(&t, &format!("deliverable: title {index} of {id} by {}", actor.name()))
    }

    /// Write the six-line task summary into its own field, `describe` keeps its meaning. One `|`-separated front
    /// matter value, so it is not changed with `update`. Exempt from the input guard like the explanation.
    pub fn set_summary(&self, actor: &Actor, id: u32, parts: &[String], now: &str) -> R<()> {
        crate::deliverable::check_summary(parts)?;
        let mut t = self.get(id)?;
        t.set("summary", &parts.iter().map(|p| p.trim()).collect::<Vec<_>>().join("|"));
        t.add_log(now, &format!("{}: summary written", actor.name()));
        self.write(&t, &format!("summary: {id} by {}", actor.name()))
    }

    /// The six summary lines of a task, or none when it has no summary yet.
    pub fn summary(t: &Task) -> Vec<String> {
        t.get("summary").map(|s| s.split('|').map(String::from).collect()).unwrap_or_default()
    }

    /// Write the five-part explanation of a deliverable: what it is, why, look at, it does not show, status.
    /// Not hashed, so it never undoes an approval. Like the title it is open to any agent, and it stays exempt from the input guard
    ///, otherwise a task blocked for a missing explanation could never be unblocked.
    pub fn set_deliverable_explanation(&self, actor: &Actor, id: u32, index: usize, parts: &[String], now: &str) -> R<()> {
        crate::deliverable::check_explanation(parts)?;
        let mut t = self.get(id)?;
        let mut ds = Self::deliverables(&t)?;
        ds.get_mut(index).ok_or("no such deliverable")?.explanation = parts.iter().map(|p| p.trim().to_string()).collect();
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &format!("{}: deliverable {index} explained", actor.name()));
        self.write(&t, &format!("deliverable: explain {index} of {id} by {}", actor.name()))
    }

    /// Record the deliverable as it is now (a new hash); an earlier approval no longer matches.
    pub fn record_deliverable(&self, actor: &Actor, id: u32, index: usize, now: &str) -> R<()> {
        let mut t = self.get(id)?;
        if !Self::touches(actor, &t) {
            return Err(Self::deny(actor, "record a deliverable of a task that is not its own"));
        }
        Self::guard_explained(&t)?;
        let mut ds = Self::deliverables(&t)?;
        ds.get_mut(index).ok_or("no such deliverable")?.record(&self.root)?;
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &format!("{}: deliverable {index} recorded", actor.name()));
        self.write(&t, &format!("deliverable: record {index} of {id} by {}", actor.name()))
    }

    /// Owner only. The approval names the deliverable and its hash; for a code change the approved commit becomes the new base.
    pub fn approve(&self, actor: &Actor, id: u32, index: usize, now: &str) -> R<()> {
        if *actor != Actor::Owner {
            return Err(Self::deny(actor, "approve a deliverable"));
        }
        let mut t = self.get(id)?;
        Self::guard_explained(&t)?;
        Self::check_blockers(&self.load_all()?, &t, "approved")?;
        let mut ds = Self::deliverables(&t)?;
        let d = ds.get_mut(index).ok_or("no such deliverable")?;
        d.check(&self.root)?;
        if d.is_approved() {
            return Err("already approved: it is approved again only after it changed and was recorded again".into());
        }
        d.approved = d.hash.clone();
        if d.kind == Kind::Code {
            let (repo, _) = d.value.split_once('@').ok_or("code value must be repo@ref")?;
            run_git(&crate::deliverable::locate(&self.root, repo), &["update-ref",&format!("refs/agentmon/{id}/base"), &d.hash])?;
        }
        let line = format!("owner approved {} {} ({})", d.kind, d.value, d.hash);
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &line);
        self.write(&t, &format!("deliverable: approve {index} of {id}"))
    }

    /// Work on a task that follows others goes on, but it cannot be approved or done until every task it follows is done.
    /// Nobody overrides it, the owner included: approve the tasks it follows first.
    fn check_blockers(all: &[Task], t: &Task, what: &str) -> R<()> {
        let open = tree::blockers(all, t);
        if open.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = open.iter().map(|b| format!("{} {} ({})", b.id(), b.title(), b.status().map_or("?", |s| s.display()))).collect();
        Err(format!("task {} cannot be {what} before what it follows is done: {}", t.id(), list.join("; ")))
    }

    /// Replace the brief, the text above the log. The owner, or the agent that created the task.
    pub fn set_description(&self, actor: &Actor, id: u32, text: &str, now: &str) -> R<()> {
        let mut t = self.get(id)?;
        Self::guard_explained(&t)?;
        let text = text.trim();
        let size = crate::context::tokens(text);
        if size > crate::context::BRIEF_MAX_TOKENS {
            return Err(format!("the brief is about {size} tokens, the limit is {} (about {} characters): shorten it", crate::context::BRIEF_MAX_TOKENS, crate::context::BRIEF_MAX_TOKENS * 4));
        }
        let log = t.body.find("## Log").map(|i| t.body[i..].to_string()).unwrap_or_else(|| "## Log\n".into());
        t.body = if text.is_empty() { format!("\n{log}") } else { format!("\n{text}\n\n{log}") };
        t.add_log(now, &format!("{}: brief edited", actor.name()));
        self.write(&t, &format!("describe: {id} by {}", actor.name()))
    }

    /// Remove a deliverable from the list. Owner only, written to the log; its approval goes with it.
    pub fn remove_deliverable(&self, actor: &Actor, id: u32, index: usize, now: &str) -> R<()> {
        if *actor != Actor::Owner {
            return Err(Self::deny(actor, "remove a deliverable"));
        }
        let mut t = self.get(id)?;
        let mut ds = Self::deliverables(&t)?;
        if index >= ds.len() {
            return Err("no such deliverable".into());
        }
        let d = ds.remove(index);
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &format!("owner removed deliverable {} {}", d.kind, d.value));
        self.write(&t, &format!("deliverable: remove {index} of {id}"))
    }

    /// Change the value of a deliverable. It must be recorded and approved again.
    pub fn edit_deliverable(&self, actor: &Actor, id: u32, index: usize, value: &str, now: &str) -> R<()> {
        let mut t = self.get(id)?;
        if !Self::touches(actor, &t) {
            return Err(Self::deny(actor, "edit a deliverable of a task that is not its own"));
        }
        Self::guard_explained(&t)?;
        let mut ds = Self::deliverables(&t)?;
        let old = ds.get(index).ok_or("no such deliverable")?;
        let mut d = Deliverable::new(old.kind, value)?;
        d.title = old.title.clone();
        d.explanation = old.explanation.clone(); // an edit must not lock the task; explain again if it is stale
        let _ = d.record(&self.root);
        ds[index] = d;
        self.save_deliverables(&mut t, &ds);
        t.add_log(now, &format!("{}: deliverable {index} is now {value}", actor.name()));
        self.write(&t, &format!("deliverable: edit {index} of {id} by {}", actor.name()))
    }

    /// Revert the last commit with a new commit, only when it is the monitor's own and nothing is half done.
    pub fn undo(&self) -> R<String> {
        if !run_git(&self.root, &["status", "--porcelain", "--", "tasks", "proofs"])?.is_empty() {
            return Err("tasks or proofs have uncommitted changes; commit or discard them first".into());
        }
        let author = run_git(&self.root, &["log", "-1", "--format=%an"])?;
        if author != "agent-monitor" {
            return Err(format!("the last commit is by {author}, and undo only reverts agent-monitor commits"));
        }
        let subject = run_git(&self.root, &["log", "-1", "--format=%s"])?;
        if let Err(e) = run_git(&self.root, &["revert", "--no-edit", "HEAD"]) {
            let _ = run_git(&self.root, &["revert", "--abort"]);
            return Err(e);
        }
        Ok(format!("undone: {subject}"))
    }

    /// The commits that touched one task file, newest first.
    pub fn history(&self, id: u32) -> R<String> {
        run_git(&self.root, &["log", "--format=%h %ad %an %s", "--date=format:%Y-%m-%d %H:%M", "--", &format!("tasks/{id:04}.md")])
    }

    /// Run a proof command here (not by the agent) and keep what it printed, its exit status, the UTC time and the commit.
    pub fn proof_run(&self, actor: &Actor, id: u32, repo: &Path, cmd: &str, now: &str) -> R<i32> {
        let t = self.get(id)?;
        if !Self::touches(actor, &t) {
            return Err(Self::deny(actor, "run a proof for a task that is not its own"));
        }
        let out = Command::new("sh").arg("-c").arg(cmd).current_dir(repo).output().map_err(|e| e.to_string())?;
        let code = out.status.code().unwrap_or(-1);
        let commit = run_git(repo, &["rev-parse", "HEAD"]).unwrap_or_else(|_| "none".into());
        let n = std::fs::read_dir(self.root.join("proofs")).map(|r| r.flatten().count()).unwrap_or(0) + 1;
        let rel = format!("proofs/{id:04}-{n}.txt");
        let text = format!(
            "command: {cmd}\nexit: {code}\nutc: {now}\ncommit: {commit}\nrun-for: {}\n--- output\n{}{}",
            actor.name(), String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)
        );
        std::fs::create_dir_all(self.root.join("proofs")).map_err(|e| e.to_string())?;
        std::fs::write(self.root.join(&rel), text).map_err(|e| e.to_string())?;
        self.add_deliverable(actor, id, Kind::Command, &rel, now)?;
        let shown: String = cmd.chars().filter(|c| *c != '|' && !c.is_control()).take(60).collect();
        let parts = ["The output and exit status of the proof command", "Shows the command ran and how it ended", "the exit line and the output below it", "anything the command did not print", "current"];
        self.describe_new_deliverable(actor, id, &format!("Command output: {shown}"), parts, now)?;
        Ok(code)
    }

    /// Pin the work of `repo` for review: a snapshot commit that moves no branch, under refs/agentmon/<id>/,
    /// with the base recorded the first time. Returns (files, changed lines, warning). A big diff warns and never blocks.
    pub fn snapshot_code(&self, actor: &Actor, id: u32, repo: &Path, now: &str) -> R<(usize, usize, Option<String>)> {
        let t = self.get(id)?;
        if !Self::touches(actor, &t) {
            return Err(Self::deny(actor, "snapshot code for a task that is not its own"));
        }
        Self::guard_explained(&t)?;
        let base_ref = format!("refs/agentmon/{id}/base");
        let result_ref = format!("refs/agentmon/{id}/result");
        if run_git(repo, &["rev-parse", "--verify", "-q", &base_ref]).is_err() {
            let head = run_git(repo, &["rev-parse", "HEAD"])?;
            run_git(repo, &["update-ref", &base_ref, &head])?;
        }
        let snap = snapshot(repo)?;
        run_git(repo, &["update-ref", &result_ref, &snap])?;
        let base = run_git(repo, &["rev-parse", &base_ref])?;
        let (lines, files) = diff_size(repo, &base, &snap)?;
        let value = format!("{}@{result_ref}", repo.display());
        let mut t = self.get(id)?;
        let mut ds = Self::deliverables(&t)?;
        let mut created = false;
        match ds.iter_mut().find(|d| d.kind == Kind::Code && d.value == value) {
            Some(d) => d.record(&self.root)?,
            None => {
                let mut d = Deliverable::new(Kind::Code, &value)?;
                d.record(&self.root)?;
                ds.push(d);
                created = true;
            }
        }
        self.save_deliverables(&mut t, &ds);
        let warn = (lines > REVIEW_LIMIT_LINES).then(|| {
            format!("warning: {lines} changed lines is over the review limit of {REVIEW_LIMIT_LINES}; split the task by adding child tasks by hand")
        });
        t.add_log(now, &format!("{}: code snapshot, {files} files, {lines} lines", actor.name()));
        self.write(&t, &format!("deliverable: code snapshot for {id} by {}", actor.name()))?;
        if created {
            let parts = ["A snapshot commit of the working tree, kept under a ref", "Pins the exact code that was reviewed", "the changed files and lines", "files outside the repository and anything not committed to the snapshot", "current"];
            self.describe_new_deliverable(actor, id, "Code: snapshot of the work", parts, now)?;
        }
        Ok((files, lines, warn))
    }

    fn remote(&self) -> String {
        run_git(&self.root, &["config", "agentmon.remote"]).unwrap_or_else(|_| "origin".into())
    }

    /// Pull fast-forward only, then push, for the configured task remote only. Never merges, rebases or forces.
    /// When the pull fails every write stops until the repository is fixed by hand.
    pub fn sync(&self) -> R<String> {
        let remote = self.remote();
        run_git(&self.root, &["remote", "get-url", &remote]).map_err(|_| format!("no remote named {remote}"))?;
        let branch = run_git(&self.root, &["symbolic-ref", "--short", "HEAD"])?; // works before the first commit
        let marker = self.marker()?;
        let remote_has_branch = !run_git(&self.root, &["ls-remote", "--heads", &remote, &branch])?.is_empty();
        if remote_has_branch {
            if let Err(e) = run_git(&self.root, &["pull", "--ff-only", &remote, &branch]) {
                let _ = std::fs::write(&marker, &e);
                return Err(format!("sync failed, writes stopped: {e}"));
            }
        }
        let _ = std::fs::remove_file(&marker);
        run_git(&self.root, &["push", &remote, &branch])?;
        Ok(format!("synced {branch} with {remote}"))
    }

    /// Warnings: a leaf with no who or no deliverable, and an ai leaf alone between two human leaves.
    pub fn check(&self) -> R<Vec<String>> {
        let all = self.load_all()?;
        let mut w = Vec::new();
        for t in &all {
            let leaf = tree::children(&all, t.id()).is_empty();
            if !leaf || matches!(t.status(), Ok(Status::Done) | Ok(Status::Cancelled)) {
                continue;
            }
            if t.who().is_none() {
                w.push(format!("{} ({}): leaf has no who", t.id(), t.title()));
            }
            if t.get_all("deliverable").is_empty() {
                w.push(format!("{} ({}): leaf has no deliverable", t.id(), t.title()));
            }
            if t.who() == Some(Who::Ai) {
                let sib = tree::children(&all, t.parent().unwrap_or(0));
                let at = sib.iter().position(|s| s.id() == t.id()).unwrap_or(0);
                let human = |i: usize| sib.get(i).is_some_and(|s| s.is_human());
                if at > 0 && human(at - 1) && human(at + 1) {
                    w.push(format!("{} ({}): ai leaf alone between two human leaves, it could be packed into a run", t.id(), t.title()));
                }
            }
        }
        Ok(w)
    }
}

/// Reads the task folder and keeps what it read: a file is read again only when its size or modification time changed
///. The cache lives in memory and is rebuilt from the files at every start, so deleting it changes nothing.
#[derive(Default)]
pub struct Loader {
    cache: HashMap<PathBuf, ((u64, Option<SystemTime>), Task)>,
    /// How many files were read from disk since this loader was made.
    pub reads: usize,
}

impl Loader {
    pub fn load(&mut self, root: &Path) -> R<Vec<Task>> {
        let rd = match std::fs::read_dir(root.join("tasks")) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.cache.clear();
                return Ok(vec![]);
            }
            Err(e) => return Err(format!("tasks/: {e}")),
        };
        let mut seen = HashSet::new();
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let m = e.metadata().map_err(|er| er.to_string())?;
            let key = (m.len(), m.modified().ok());
            if self.cache.get(&path).is_none_or(|c| c.0 != key) {
                let text = std::fs::read_to_string(&path).map_err(|er| er.to_string())?;
                let t = Task::parse(&text).map_err(|er| format!("{path:?}: {er}"))?;
                self.cache.insert(path.clone(), (key, t));
                self.reads += 1;
            }
            seen.insert(path);
        }
        self.cache.retain(|p, _| seen.contains(p));
        let mut out: Vec<Task> = self.cache.values().map(|c| c.1.clone()).collect();
        out.sort_by_key(|t| t.id());
        Ok(out)
    }
}
