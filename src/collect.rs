//! Collector side of the monitor: stale hosts, agents found by process match, session to task links.
use crate::config::Config;
use crate::event::Event;
use crate::queue::{Item, Session, WARN};
use crate::status::Status;
use crate::task::Task;
use crate::util::minutes;
use std::collections::BTreeMap;

pub const STALE_SEC: i64 = 60;

/// Age in minutes of the last event of each host.
/// shortcut: event times have minute resolution, so a host is stale from two minutes, not from sixty seconds.
pub fn host_ages(events: &[Event], now: i64) -> BTreeMap<String, i64> {
    let mut last: BTreeMap<String, i64> = BTreeMap::new();
    for e in events {
        if let Some(m) = minutes(&e.time) {
            last.entry(e.host.clone()).and_modify(|x| *x = (*x).max(m)).or_insert(m);
        }
    }
    last.into_iter().map(|(h, m)| (h, (now - m).max(0))).collect()
}

pub fn is_stale(age_min: i64) -> bool {
    age_min * 60 > STALE_SEC
}

/// The monitor-health SLI counts: (hosts seen, hosts stale).
pub fn freshness(events: &[Event], now: i64) -> (u32, u32) {
    let ages = host_ages(events, now);
    (ages.len() as u32, ages.values().filter(|a| is_stale(**a)).count() as u32)
}

pub fn blind_items(events: &[Event], now: i64) -> Vec<Item> {
    host_ages(events, now)
        .into_iter()
        .filter(|(_, a)| is_stale(*a))
        .map(|(h, a)| Item {
            kind: "BLIND",
            sev: WARN,
            cost: 2,
            age_min: a,
            title: format!("host {h} is silent"),
            evidence: format!("last event {a} min ago"),
            trigger: "host or collector silent for more than the stale limit",
            action: "show diagnosis",
            task: None,
            session: None,
        })
        .collect()
}

/// Process-tier agents: `process.NAME = text` in the config matches any command line containing the text.
pub fn scan(patterns: &[(String, String)], procs: &[(u32, String)]) -> Vec<(String, u32)> {
    let me = std::process::id();
    procs.iter().filter(|p| p.0 != me).flat_map(|(pid, cmd)| patterns.iter().filter(|(_, pat)| cmd.contains(pat.as_str())).map(|(n, _)| (n.clone(), *pid))).collect()
}

pub fn read_procs() -> Vec<(u32, String)> {
    let Ok(rd) = std::fs::read_dir("/proc") else { return vec![] };
    rd.flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_str()?.parse().ok()?;
            let raw = std::fs::read(e.path().join("cmdline")).ok()?;
            Some((pid, String::from_utf8_lossy(&raw).replace('\0', " ").trim().to_string()))
        })
        .collect()
}

/// One session row per matched process; it has no state events, so its context stays unknown.
pub fn process_sessions(cfg: &Config, host: &str, now: &str) -> Vec<Session> {
    scan(&cfg.process, &read_procs())
        .into_iter()
        .map(|(agent, pid)| Session {
            id: format!("pid{pid}"),
            agent,
            host: host.into(),
            task: None,
            state: crate::event::State::Working, // a session found by its process only: it is running, nothing says more (was the word "running", which no screen matched)
            since: now.into(),
            last: now.into(),
            detail: "process tier: found by command line match".into(),
            pending: String::new(),
            ctx: None,
            ended: false,
            name: String::new(),
            tools: vec![],
            calls: vec![],
        })
        .collect()
}

pub fn tier(s: &Session) -> &'static str {
    if s.id.starts_with("pid") { "process" } else { "emit" }
}

/// Shown where a number would go: a missing value is a question mark, never 0.
pub fn pct_or_unknown(p: Option<u32>) -> String {
    p.map_or("?".into(), |p| format!("{p}%"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// The log named the task.
    Event(u32),
    /// Exactly one open task has the deepest working directory that contains the session's.
    Cwd(u32),
    Unlinked(Vec<u32>),
}

impl Link {
    pub fn how(&self) -> String {
        match self {
            Link::Event(_) => "named in the log".into(),
            Link::Cwd(_) => "found by working directory".into(),
            Link::Unlinked(c) if c.is_empty() => "no task has this working directory".into(),
            Link::Unlinked(c) => format!("unlinked, candidates {}", c.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" and ")),
        }
    }
}

/// Never attaches by guess: two equally deep matches stay unlinked and are listed.
pub fn link(named: Option<u32>, cwd: &str, tasks: &[Task]) -> Link {
    if let Some(t) = named {
        return Link::Event(t);
    }
    let dirs: Vec<(usize, u32)> = tasks
        .iter()
        .filter(|t| !matches!(t.status(), Ok(Status::Done) | Ok(Status::Cancelled)))
        .filter_map(|t| t.get("dir").filter(|d| !d.is_empty() && (cwd == *d || cwd.starts_with(&format!("{}/", d.trim_end_matches('/'))))).map(|d| (d.len(), t.id())))
        .collect();
    let deepest = dirs.iter().map(|d| d.0).max().unwrap_or(0);
    let c: Vec<u32> = dirs.iter().filter(|d| d.0 == deepest).map(|d| d.1).collect();
    match c.as_slice() {
        [one] => Link::Cwd(*one),
        _ => Link::Unlinked(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(time: &str, host: &str) -> Event {
        Event::new(time, host, "claude", "s", None, crate::event::Payload::parse("turn", ["", "", ""]).unwrap())
    }

    fn task(id: u32, dir: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: doing\nparent: \nafter: \nwho: ai\ndir: {dir}\ncreated: 2026-12-24 08:00\n---\nb\n\n## Log\n")).unwrap()
    }

    #[test]
    fn stale_host_counts() {
        let now = minutes("2026-12-24 10:10").unwrap();
        let log = [event("2026-12-24 10:09", "a"), event("2026-12-24 10:00", "b"), event("2026-12-24 10:10", "c")];
        assert_eq!(host_ages(&log, now)["b"], 10);
        assert_eq!(freshness(&log, now), (3, 1), "only the host silent for ten minutes is stale");
        let q = blind_items(&log, now);
        assert_eq!((q.len(), q[0].kind, q[0].sev, q[0].title.as_str()), (1, "BLIND", WARN, "host b is silent"));
    }

    #[test]
    fn process_tier_agent_from_config() {
        let cfg = Config::parse("process.nightly = backup.sh --nightly\nagent.x = echo");
        assert_eq!(cfg.process, vec![("nightly".to_string(), "backup.sh --nightly".to_string())]);
        let hit = scan(&cfg.process, &[(11, "/bin/sh backup.sh --nightly /data".into()), (12, "vim notes".into())]);
        assert_eq!(hit, vec![("nightly".to_string(), 11)]);
        let s = process_sessions(&cfg, "h", "2026-12-24 10:00");
        assert!(s.iter().all(|s| tier(s) == "process" && s.ctx.is_none()));
    }

    #[test]
    fn unknown_is_not_zero() {
        assert_eq!(pct_or_unknown(None), "?");
        assert_eq!(pct_or_unknown(Some(0)), "0%");
    }

    #[test]
    fn ambiguous_cwd_is_unlinked_with_candidates() {
        let tasks = [task(1, "/p/a"), task(2, "/p/a"), task(3, "/p")];
        let l = link(None, "/p/a/src", &tasks);
        assert_eq!(l, Link::Unlinked(vec![1, 2]));
        assert_eq!(l.how(), "unlinked, candidates 1 and 2");
        assert_eq!(link(None, "/p/b", &tasks), Link::Cwd(3), "the one task whose folder contains it");
        assert_eq!(link(None, "/q", &tasks), Link::Unlinked(vec![]));
        assert_eq!(link(Some(2), "/q", &tasks), Link::Event(2));
        assert_eq!(link(None, "/pa", &[task(4, "/p")]), Link::Unlinked(vec![]), "a folder name prefix is not a parent folder");
    }
}
