//! Headless face for editors: the state as flat JSON Lines and one-shot writes that carry the sequence number.
use crate::status::Status;
use crate::store::{Actor, Store};
use crate::task::Task;
use crate::util::{json_str, minutes};
use crate::{cli, config::Config, event, health, queue, quota};
use std::collections::HashMap;

pub const FORMAT: u32 = 2; // 2: seq is the HEAD commit hash, a string

/// The HEAD commit hash of the store; every task change is one commit, so a write drawn from an older view is stale.
/// A commit count is not sound across clones: two clones with different histories can reach the same count.
pub fn seq(store: &Store) -> String {
    crate::git::run_git(&store.root, &["rev-parse", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "none".into())
}

fn opt(v: Option<&str>) -> String {
    v.filter(|s| !s.is_empty()).map(json_str).unwrap_or_else(|| "null".into())
}

/// The task rows in pre-order, the parent on each row. A task whose parent is missing is a root.
fn task_rows(all: &[Task], out: &mut Vec<String>) {
    let ids: std::collections::HashSet<u32> = all.iter().map(|t| t.id()).collect();
    let mut kids: HashMap<Option<u32>, Vec<&Task>> = HashMap::new();
    for t in all {
        kids.entry(t.parent().filter(|p| ids.contains(p))).or_default().push(t);
    }
    let mut stack: Vec<(&Task, usize)> = kids.get(&None).map(|v| v.iter().rev().map(|t| (*t, 0)).collect()).unwrap_or_default();
    while let Some((t, depth)) = stack.pop() {
        out.push(format!(
            "{{\"t\":\"task\",\"id\":{},\"parent\":{},\"depth\":{depth},\"title\":{},\"status\":{},\"who\":{},\"pri\":{},\"deadline\":{},\"effort\":{}}}",
            t.id(), t.parent().filter(|p| ids.contains(p)).map(|p| p.to_string()).unwrap_or("null".into()), json_str(t.title()),
            json_str(t.get("status").unwrap_or("")), opt(t.get("who")), opt(t.get("priority")), opt(t.get("deadline")), opt(t.get("effort")),
        ));
        if let Some(c) = kids.get(&Some(t.id())) {
            stack.extend(c.iter().rev().map(|t| (*t, depth + 1)));
        }
    }
}

/// Every row the editors read: hello, tasks, queue, sessions, quota and the SLO verdicts. Only identifiers, status and queue text, never proof or lineage records.
pub fn rows(store: &Store, now: &str) -> Result<String, String> {
    rows_page(store, now, None, 0)
}

/// `rows --limit N --after K`: N task rows from the K-th in pre-order on, then a `page` row with the next K or null.
/// The queue, session, quota and SLO rows come with the first page only. Without a limit it is every row, as before.
pub fn rows_page(store: &Store, now: &str, limit: Option<usize>, after: usize) -> Result<String, String> {
    let all = store.load_all()?;
    let (ev, _) = event::load(&store.root);
    let cfg = Config::load(&store.root);
    let mut out = vec![format!("{{\"t\":\"hello\",\"v\":{FORMAT},\"seq\":\"{}\"}}", seq(store))];
    let mut tasks = vec![];
    task_rows(&all, &mut tasks);
    let total = tasks.len();
    let end = limit.map_or(total, |l| (after + l).min(total));
    out.extend(tasks.into_iter().skip(after).take(end.saturating_sub(after)));
    if limit.is_some() {
        out.push(format!("{{\"t\":\"page\",\"count\":{},\"after\":{}}}", end.saturating_sub(after), if end < total { end.to_string() } else { "null".into() }));
        if after > 0 {
            return Ok(out.join("\n"));
        }
    }
    for i in queue::derive(&all, &store.root, &ev, now) {
        out.push(format!(
            "{{\"t\":\"queue\",\"kind\":{},\"sev\":{},\"title\":{},\"evidence\":{},\"age_min\":{},\"task\":{}}}",
            json_str(i.kind), i.sev, json_str(&i.title), json_str(&i.evidence), i.age_min, i.task.map(|t| t.to_string()).unwrap_or("null".into())
        ));
    }
    for s in queue::sessions(&ev) {
        out.push(format!(
            "{{\"t\":\"session\",\"id\":{},\"agent\":{},\"state\":{},\"task\":{},\"ctx\":{}}}",
            json_str(&s.id), json_str(&s.agent), json_str(s.state.as_str()), s.task.map(|t| t.to_string()).unwrap_or("null".into()), s.ctx.map(|c| c.to_string()).unwrap_or("null".into())
        ));
    }
    for q in quota::read(&cfg, minutes(now).unwrap_or(0)) {
        out.push(format!("{{\"t\":\"quota\",\"name\":{},\"used\":{},\"state\":{}}}", json_str(&q.name), q.used, json_str(&format!("{:?}", q.state).to_lowercase())));
    }
    for t in health::tiles(&ev, &all, &health::quota_windows(&cfg.usage), now) {
        out.push(format!("{{\"t\":\"slo\",\"name\":{},\"verdict\":{},\"budget\":{},\"left\":{}}}", json_str(t.name), json_str(&format!("{:?}", t.verdict).to_lowercase()), t.budget, t.left));
    }
    Ok(out.join("\n"))
}

crate::word_enum!(
    /// The verb of `mon do ID VERB`.
    DoVerb { Log => "log", Update => "update", Add => "add", Status => "status" }
);

/// `do ID VERB ARGS --expect SEQ`: log, update, add (a child) or status doing, review, wait, todo. Done, removed, reopening a closed task and approvals are not here.
pub fn write(store: &Store, actor: &Actor, expect: Option<String>, args: &[String], now: &str) -> Result<String, String> {
    let expect: String = expect.ok_or("do needs --expect SEQ, the seq of the view you read")?;
    let have = seq(store);
    if expect != have {
        return Err(format!("stale: the view is at seq {expect}, the store is at {have}; read it again"));
    }
    let id = cli::num(args.first().ok_or("do needs a task id")?)?;
    let word = args.get(1).ok_or("do needs a verb: log, update, add or status")?;
    let a = |i: usize| args.get(i).cloned().ok_or(format!("{word} needs more words"));
    match DoVerb::parse(word).ok_or(format!("unknown verb {word}: log, update, add or status"))? {
        DoVerb::Log => store.log(actor, id, &args[2..].join(" "), now),
        DoVerb::Update => store.update(actor, id, &a(2)?, &a(3)?),
        DoVerb::Add => {
            let who = store.get(id)?.who_or_ai();
            store.add(actor, crate::store::NewTask { title: &args[2..].join(" "), parent: Some(id), who: who, ..Default::default() }, now).map(|_| ())
        }
        DoVerb::Status => {
            let to = Status::parse(&a(2)?)?;
            if matches!(to, Status::Done | Status::Cancelled) {
                return Err("the headless face never sets done or removed; use the screen".into());
            }
            if matches!(store.get(id)?.status()?, Status::Done | Status::Cancelled) {
                return Err("the headless face never reopens a task; use the screen".into());
            }
            store.set_status(actor, id, to, "", now)
        }
    }?;
    Ok(format!("ok seq {}", seq(store)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn store(name: &str) -> Store {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        crate::git::run_git(&root, &["init", "-q", "-b", "main"]).unwrap();
        let s = Store::open(&root);
        let o = Actor::Owner;
        let a = s.add(&o, crate::store::NewTask { title: "root \"q\"\ttab", parent: None, who: crate::task::Who::Ai, ..Default::default() }, "2026-12-24 10:00").unwrap();
        let b = s.add(&o, crate::store::NewTask { title: "kid", parent: Some(a), who: crate::task::Who::Human, effort: "1:00", ..Default::default() }, "2026-12-24 10:00").unwrap();
        s.add(&o, crate::store::NewTask { title: "grandkid", parent: Some(b), who: crate::task::Who::Ai, ..Default::default() }, "2026-12-24 10:00").unwrap();
        s.add(&o, crate::store::NewTask { title: "second root", parent: None, who: crate::task::Who::Ai, ..Default::default() }, "2026-12-24 10:00").unwrap();
        s
    }

    #[test]
    fn rows_come_in_pages_that_chain_and_cover_every_task_once() {
        let s = store("rows_paged");
        let now = "2026-12-24 11:00";
        let kinds = |out: &str| out.lines().map(|l| json::parse(l).unwrap()).collect::<Vec<_>>();
        let tasks = |v: &[json::J]| v.iter().filter(|l| l.get("t").unwrap().str() == Some("task")).map(|l| l.get("id").unwrap().num().unwrap()).collect::<Vec<_>>();
        let page_of = |v: &[json::J]| v.iter().find(|l| l.get("t").unwrap().str() == Some("page")).unwrap().get("after").unwrap().num();
        let p1 = kinds(&rows_page(&s, now, Some(2), 0).unwrap());
        assert_eq!(tasks(&p1), [1.0, 2.0]);
        assert!(p1.iter().any(|l| l.get("t").unwrap().str() == Some("slo")), "the first page carries the health rows");
        assert_eq!(page_of(&p1), Some(2.0));
        let p2 = kinds(&rows_page(&s, now, Some(2), 2).unwrap());
        assert_eq!(tasks(&p2), [3.0, 4.0]);
        assert!(!p2.iter().any(|l| l.get("t").unwrap().str() == Some("slo")), "later pages are tasks only");
        assert_eq!(page_of(&p2), None, "the last page ends the chain with a null");
        assert_eq!(tasks(&kinds(&rows(&s, now).unwrap())), [1.0, 2.0, 3.0, 4.0], "no limit is every task, as before");
    }

    #[test]
    fn rows_are_flat_json_lines_in_pre_order_with_a_hello_first() {
        let s = store("rows_pre_order");
        let out = rows(&s, "2026-12-24 11:00").unwrap();
        let lines: Vec<json::J> = out.lines().map(|l| json::parse(l).unwrap()).collect();
        assert_eq!(lines[0].get("t").unwrap().str(), Some("hello"));
        assert_eq!(lines[0].get("seq").unwrap().str(), Some(seq(&s).as_str()));
        assert_eq!(seq(&s).len(), 40, "the seq is the HEAD commit hash");
        let tasks: Vec<(f64, f64)> = lines.iter().filter(|l| l.get("t").unwrap().str() == Some("task")).map(|l| (l.get("id").unwrap().num().unwrap(), l.get("depth").unwrap().num().unwrap())).collect();
        assert_eq!(tasks, [(1.0, 0.0), (2.0, 1.0), (3.0, 2.0), (4.0, 0.0)]);
        assert!(lines.iter().any(|l| l.get("t").unwrap().str() == Some("slo")));
        assert!(out.contains("root \\\"q\\\"\\ttab"), "tab and quote are escaped so a raw newline never occurs in a row");
        assert!(!out.contains("deliverable") && !out.contains("hash"), "no proof or lineage fields");
    }

    #[test]
    fn writes_need_the_current_seq_and_never_close_or_reopen() {
        let s = store("rows_writes");
        let o = Actor::Owner;
        let now = "2026-12-24 11:00";
        let w = |s: &Store, e: Option<String>, a: &[&str]| write(s, &o, e, &a.iter().map(|x| x.to_string()).collect::<Vec<_>>(), now);
        assert!(w(&s, None, &["1", "log", "x"]).unwrap_err().contains("--expect"));
        let seq0 = seq(&s);
        assert!(w(&s, Some("0".repeat(40)), &["1", "log", "x"]).unwrap_err().contains("stale"));
        w(&s, Some(seq0.clone()), &["1", "log", "hello", "there"]).unwrap();
        assert!(w(&s, Some(seq0.clone()), &["1", "log", "again"]).unwrap_err().contains("stale"), "the first write moved the seq");
        let now_seq = seq(&s);
        assert_ne!(now_seq, seq0);
        w(&s, Some(now_seq), &["1", "status", "doing"]).unwrap();
        w(&s, Some(seq(&s)), &["1", "add", "new child"]).unwrap();
        assert_eq!(s.get(5).unwrap().parent(), Some(1));
        let e = seq(&s);
        assert!(w(&s, Some(e), &["4", "status", "done"]).unwrap_err().contains("never sets done"));
        s.set_status(&o, 3, Status::Cancelled, "x", now).unwrap();
        let e = seq(&s);
        assert!(w(&s, Some(e.clone()), &["3", "status", "todo"]).unwrap_err().contains("never reopens"));
        assert!(w(&s, Some(e), &["3", "deliverable", "approve"]).unwrap_err().contains("unknown verb"));
        assert_eq!(s.get(3).unwrap().status(), Ok(Status::Cancelled));
    }
}

/// What `search` filters on. Words must all appear in the title, brief or log (case-insensitive).
#[derive(Default)]
pub struct SearchOpts {
    pub words: Vec<String>,
    pub status: Option<String>,
    pub who: Option<crate::task::Who>,
    pub tag: Option<String>,
    pub parent: Option<u32>,
    pub limit: usize,
    pub after: u32,
    pub all: bool,
    /// Only tasks whose `dir` (or the nearest ancestor's) is under this path.
    pub dir: Option<String>,
    /// Best match first (title counts more than brief, brief more than log); then `after` is a count of hits to skip, not a task number.
    pub rank: bool,
}

fn clip80(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= 80 {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(79).collect::<String>())
    }
}

/// The line that matched, so an agent can tell hits apart without opening each task.
fn snippet(t: &Task, words: &[String]) -> String {
    let first = words.first().map(|w| w.to_lowercase());
    let lines = std::iter::once(t.title()).chain(t.description().lines()).chain(t.log_lines());
    match first {
        Some(w) => lines.into_iter().find(|l| l.to_lowercase().contains(&w)).map(clip80).unwrap_or_default(),
        None => clip80(t.title()),
    }
}

/// `next [--parent ID]`: the one open leaf an agent should work on, as one JSON line. Only ai leaves count, with no open predecessor.
/// A leaf already `doing` comes first (continue it), then `next`, then `todo`; ties go to the lowest task number.
pub fn next(store: &Store, parent: Option<u32>) -> Result<String, String> {
    let all = store.load_all()?;
    let rank = |t: &Task| match t.status() {
        Ok(Status::Doing) => Some(0),
        Ok(Status::Next) => Some(1),
        Ok(Status::Todo) => Some(2),
        _ => None,
    };
    let mut c: Vec<(u8, &Task)> = all
        .iter()
        .filter(|t| crate::tree::children(&all, t.id()).is_empty() && !t.is_human())
        .filter(|t| parent.is_none_or(|p| t.id() != p && crate::tree::is_descendant(&all, t.id(), p)))
        .filter(|t| crate::tree::unready(&all, t).is_empty())
        .filter_map(|t| rank(t).map(|r| (r, t)))
        .collect();
    c.sort_by_key(|(r, t)| (*r, t.id()));
    let head = format!("{{\"t\":\"hello\",\"v\":{FORMAT},\"seq\":\"{}\"}}", seq(store));
    Ok(match c.first() {
        Some((r, t)) => format!(
            "{head}\n{{\"t\":\"next\",\"id\":{},\"parent\":{},\"title\":{},\"status\":{},\"why\":{}}}",
            t.id(),
            t.parent().map(|p| p.to_string()).unwrap_or("null".into()),
            json_str(t.title()),
            json_str(t.get("status").unwrap_or("")),
            json_str(["already doing: continue it", "marked next", "first open leaf with no predecessor"][*r as usize])
        ),
        None => format!("{head}\n{{\"t\":\"none\",\"why\":\"no open ai leaf without an open predecessor\"}}"),
    })
}

/// `search WORDS [--status S] [--who W] [--tags T] [--parent ID] [--limit N] [--after ID] [--all]`: paged hits in task-number order as JSON Lines.
/// Done and removed tasks are left out unless `--all` or `--status` is given. The last row says where the next page starts.
pub fn search(store: &Store, o: &SearchOpts) -> Result<String, String> {
    let all = store.load_all()?;
    let limit = o.limit.clamp(1, 200);
    let words: Vec<String> = o.words.iter().map(|w| w.to_lowercase()).collect();
    let hit = |t: &&Task, show_closed: bool| {
        let st = t.status().ok();
        if !o.rank && t.id() <= o.after {
            return false;
        }
        if o.status.is_none() && !show_closed && matches!(st, Some(Status::Done) | Some(Status::Cancelled)) {
            return false;
        }
        if let Some(s) = &o.status {
            let want = if s == "removed" { "cancelled" } else { s.as_str() };
            if !st.is_some_and(|x| x.as_str() == want) {
                return false;
            }
        }
        if o.who.is_some_and(|w| t.who() != Some(w)) || o.tag.as_deref().is_some_and(|g| !t.tags().contains(&g)) {
            return false;
        }
        if o.parent.is_some_and(|p| t.id() == p || !crate::tree::is_descendant(&all, t.id(), p)) {
            return false;
        }
        if let Some(d) = &o.dir {
            let own = std::iter::once(*t).chain(crate::tree::ancestors(&all, t.id())).find_map(|x| x.get("dir").filter(|v| !v.is_empty()));
            if !own.is_some_and(|v| v.trim_end_matches('/') == d.trim_end_matches('/') || v.starts_with(&format!("{}/", d.trim_end_matches('/')))) {
                return false;
            }
        }
        let hay = format!("{} {} {}", t.title(), t.description(), t.log_lines().join(" ")).to_lowercase();
        words.iter().all(|w| hay.contains(w.as_str()))
    };
    let mut found: Vec<&Task> = all.iter().filter(|t| hit(t, o.all)).collect();
    // closed tasks that match but are left out: the page row says so, so a caller knows to ask again with --all
    let hidden = if o.status.is_none() && !o.all { all.iter().filter(|t| matches!(t.status(), Ok(Status::Done) | Ok(Status::Cancelled)) && hit(t, true)).count() } else { 0 };
    found.sort_by_key(|t| t.id());
    let skip = if o.rank { o.after as usize } else { 0 };
    if o.rank {
        let score = |t: &Task| -> usize { words.iter().map(|w| 3 * t.title().to_lowercase().matches(w.as_str()).count() + 2 * t.description().to_lowercase().matches(w.as_str()).count() + t.log_lines().join(" ").to_lowercase().matches(w.as_str()).count()).sum() };
        found.sort_by_key(|t| (std::cmp::Reverse(score(t)), t.id()));
        found.drain(..skip.min(found.len()));
    }
    let more = found.len() > limit;
    found.truncate(limit);
    let mut out = vec![format!("{{\"t\":\"hello\",\"v\":{FORMAT},\"seq\":\"{}\"}}", seq(store))];
    for t in &found {
        out.push(format!(
            "{{\"t\":\"hit\",\"id\":{},\"parent\":{},\"title\":{},\"status\":{},\"who\":{},\"snippet\":{}}}",
            t.id(), t.parent().map(|p| p.to_string()).unwrap_or("null".into()), json_str(t.title()), json_str(t.get("status").unwrap_or("")), opt(t.get("who")), json_str(&snippet(t, &words))
        ));
    }
    let next = match (more, o.rank) {
        (false, _) => "null".to_string(),
        (true, true) => (skip + found.len()).to_string(),
        (true, false) => found.last().map(|t| t.id().to_string()).unwrap_or("null".into()),
    };
    let hidden = if hidden > 0 { format!(",\"hidden\":{hidden},\"hint\":\"{hidden} closed (done or removed) matches left out; add --all to include them\"") } else { String::new() };
    out.push(format!("{{\"t\":\"page\",\"count\":{},\"after\":{next}{hidden}}}", found.len()));
    Ok(out.join("\n"))
}
