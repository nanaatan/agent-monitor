//! The pages of the design note (pages-design-2026-12-24): each page is a list of sections drawn as boxes in a responsive grid,
//! one column on a narrow screen, two on a medium one, three on a wide one. Links move between pages, Esc goes back, g plus a letter jumps.
use super::*;
use crate::health;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Indicator(String),
    SessionsList,
    HostsList,
    EventLog,
    Schedule,
    Proposed,
    Session(String),
    Task(u32),
    Chain(u32),
    /// Every open chain of work, whoever does it: consecutive ai leaves packed into one run, human steps between them.
    Chains,
    /// The chain objects: the list, and one chain drawn as a DAG.
    ChainIndex,
    ChainMap(u32),
    Harness(String),
    Host(String),
    Deliverable(u32),
    Config,
    /// Every store the config lists, side by side: counts, what waits for the owner, and a way to open one.
    Stores,
    ContextPack(u32),
    Provenance,
    TaskHistory(u32),
    AskAct(u32),
    TaskEditor(u32),
}

/// What the Stores page shows of one store.
#[derive(Debug, Clone)]
pub struct StoreSummary {
    pub name: String,
    pub root: std::path::PathBuf,
    pub current: bool,
    pub total: usize,
    pub counts: Vec<(Status, usize)>,
    /// The first tasks that wait for the owner (review or handover), as (id, title).
    pub waiting: Vec<(u32, String)>,
    pub error: Option<String>,
}

impl Page {
    pub fn name(&self) -> String {
        match self {
            Page::Indicator(n) => format!("Indicator: {n}"),
            Page::SessionsList => "Sessions".into(),
            Page::HostsList => "Hosts".into(),
            Page::EventLog => "Event log".into(),
            Page::Schedule => "Schedule".into(),
            Page::Proposed => "Proposed tasks".into(),
            Page::Session(s) => format!("Session {}", s.chars().take(10).collect::<String>()),
            Page::Task(i) => format!("Task {i}"),
            Page::Chain(i) => format!("Chain of task {i}"),
            Page::Harness(h) => format!("Harness {h}"),
            Page::Host(h) => format!("Host {h}"),
            Page::Deliverable(i) => format!("Deliverables of task {i}"),
            Page::Config => "Config".into(),
            Page::Stores => "Stores".into(),
            Page::ContextPack(i) => format!("Context pack of task {i}"),
            Page::Provenance => "Provenance".into(),
            Page::Chains => "Chains".into(),
            Page::ChainIndex => "Chain list".into(),
            Page::ChainMap(i) => format!("Chain {i}"),
            Page::TaskHistory(i) => format!("History of task {i}"),
            Page::AskAct(i) => format!("Ask or act on task {i}"),
            Page::TaskEditor(i) => format!("Edit task {i}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Go(Page),
    View(View),
    Search,
    Cmd,
    Help,
    Ask(u32),
    /// Discuss any node: the prompt opens prefilled in discuss mode.
    Discuss(u32),
    CopyContext(u32),
    /// Build one version of the selected document and open it; true opens the changes view.
    Build(u32, usize, bool),
    Focus(u32),
    /// Deliverables page: unfold or fold one deliverable block of a task, and pick it.
    Fold(u32, usize),
    /// Open or approve one named deliverable of a task, from its own block on the deliverables page.
    OpenAt(u32, usize),
    ApproveAt(u32, usize),
    /// The whole log of a task in a scrollable view.
    Log(u32),
    Renew(u32),
    /// Open one of the edit menus on top of the page.
    Menu(Menu),
    Arm(u32),
    Disarm(u32),
    /// Accept a proposed task: its proposed mark is removed through the task command.
    Accept(u32),
    /// Open another store on this screen.
    Store(std::path::PathBuf),
    Back,
}

pub struct PRow {
    pub col: Col,
    pub text: String,
    pub link: Option<Target>,
}

pub struct Section {
    pub title: String,
    pub rows: Vec<PRow>,
}

fn primary_row(s: impl Into<String>) -> PRow {
    PRow { col: Col::Primary, text: s.into(), link: None }
}
fn dim_row(s: impl Into<String>) -> PRow {
    PRow { col: Col::Dim, text: s.into(), link: None }
}
fn colored_row(col: Col, s: impl Into<String>) -> PRow {
    PRow { col, text: s.into(), link: None }
}
fn link_row(s: impl Into<String>, to: Target) -> PRow {
    PRow { col: Col::Accent, text: s.into(), link: Some(to) }
}

/// The most deliverables the flat review list shows; the page scrolls through them.
const DEL_LIST_MAX: usize = 200;

/// The most lines the conversation tile shows; the rest is one click away.
const CONVO_MAX: usize = 12;

fn one_line(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>())
    }
}

/// Markdown without its marks: headings in colour, bullets as •, quotes with a bar, fenced code dim and indented, blank lines kept once.
/// Inline **bold**, __bold__ and `code` lose their marks; a row carries one colour, so they are not drawn differently.
/// shortcut: no tables, links or nested emphasis; add them when a brief needs them.
fn md_rows(text: &str, max: usize) -> Vec<PRow> {
    let plain = |s: &str| s.replace("**", "").replace("__", "").replace('`', "");
    let (mut out, mut code) = (vec![], false);
    for raw in text.lines() {
        if out.len() >= max {
            out.push(dim_row("…"));
            break;
        }
        let tr = raw.trim_start();
        if tr.starts_with("```") {
            code = !code;
            continue;
        }
        let indent = " ".repeat(raw.len() - tr.len());
        out.push(if code {
            dim_row(format!("  {raw}"))
        } else if tr.starts_with('#') {
            colored_row(Col::Accent, plain(tr.trim_start_matches('#').trim()))
        } else if let Some(rest) = tr.strip_prefix("- ").or_else(|| tr.strip_prefix("* ")) {
            primary_row(format!("{indent}• {}", plain(rest)))
        } else if let Some(rest) = tr.strip_prefix("> ") {
            dim_row(format!("│ {}", plain(rest)))
        } else if tr.is_empty() {
            if out.last().is_some_and(|r: &PRow| r.text.is_empty()) {
                continue;
            }
            primary_row("")
        } else {
            primary_row(format!("{indent}{}", plain(tr)))
        });
    }
    out
}
/// The conversation in a task's log: what you asked and what the agent answered, as (is_reply, "YYYY-MM-DD HH:MM", mode or speaker, text), oldest first.
/// A log line is `- [time] who: head: text`; the head is `owner asked [mode] (session ...)` or `reply (session ...)`.
/// For a reply the third part is the agent that wrote it.
fn convo_entries(log: &[&str]) -> Vec<(bool, String, String, String)> {
    log.iter().filter_map(|l| {
        let l = l.trim_start_matches("- ").strip_prefix('[')?;
        let (ts, rest) = l.split_once("] ")?;
        let (who, after) = rest.split_once(": ")?;
        let (head, text) = after.split_once(": ")?;
        let mode = head.split_once('[').and_then(|(_, m)| m.split_once(']')).map(|(m, _)| m.to_string()).unwrap_or_default();
        match (head.starts_with("owner asked ["), head.starts_with("reply")) {
            (true, _) => Some((false, ts.to_string(), mode, text.to_string())),
            (_, true) => Some((true, ts.to_string(), speaker(who), text.to_string())),
            _ => None,
        }
    }).collect()
}

/// The name an agent is shown under in a conversation: the log actor with a capital first letter.
fn speaker(who: &str) -> String {
    let mut chars = who.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_else(|| "Agent".to_string())
}

/// Text broken at spaces to at most `room` characters a line; a word longer than a line is cut.
fn wrap_words(s: &str, room: usize) -> Vec<String> {
    let (mut out, mut cur) = (vec![], String::new());
    for word in s.split(' ') {
        let wl = word.chars().count();
        if wl > room {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            let cs: Vec<char> = word.chars().collect();
            let mut parts: Vec<String> = cs.chunks(room).map(|c| c.iter().collect::<String>()).collect();
            cur = parts.pop().unwrap_or_default(); // the rest of the cut word stays open for the next word
            out.extend(parts);
            continue;
        }
        if !cur.is_empty() && cur.chars().count() + 1 + wl > room {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

/// Page columns: one, two or three by width. Rows put their numbers first, so a clipped title never hides them.
pub(super) fn page_cols(w: usize, p: Option<&Page>) -> usize {
    match p {
        // the chain graph needs the whole width; the schedule table needs at least 100 characters a column
        Some(Page::Chain(_)) | Some(Page::ChainMap(_)) | Some(Page::Deliverable(_)) => 1,
        Some(Page::Schedule) => 1,
        Some(Page::Chains) => (w / 100).clamp(1, 2),
        _ => (w / 40).clamp(1, 3),
    }
}

fn sec(title: &str, rows: Vec<PRow>) -> Section {
    Section { title: title.into(), rows }
}

/// The links every page has: back, the two tabs, the queue, search, the command line and help.
fn nav() -> Section {
    sec("GO TO ANYWHERE", vec![
        link_row("◂ Back (Esc)", Target::Back), link_row("Health (1)", Target::View(View::Health)), link_row("Tasks (2)", Target::View(View::Tasks)), link_row("Needs you (n)", Target::View(View::Now)),
        link_row("Search (/)", Target::Search), link_row("Command line (;)", Target::Cmd), link_row("Help (?)", Target::Help),
    ])
}

/// The keys that work on this page and nowhere else, for the help screen. The go-to-anywhere keys stay in the page's own links.
pub fn page_keys(p: &Page) -> Vec<(&'static str, &'static str)> {
    // every key page_key handles; the go-to-anywhere links on the page show their own keys
    let mut v = vec![
        ("j k Tab", "move between the links"),
        ("wheel PageUp PageDown Ctrl-D Ctrl-U", "scroll the page without moving the pick; a link key brings the view back"),
        ("Enter", "follow the highlighted link"),
        ("Esc", "go back one page"),
        ("g then a letter", "s sessions, h hosts, e events, d schedule, r chains, m chain map, c config, p provenance, a proposed, o other stores, w switch store, i indicator, k task"),
        ("( and )", "switch to the previous or next store, like tmux sessions"),
        ("1  2  n", "Health, Tasks, Needs you"),
        ("/  ;  ?", "search, command line, help"),
        ("q", "quit"),
    ];
    match p {
        Page::Deliverable(_) | Page::Task(_) => v.extend([("click on the BRIEF tile", "open the whole brief, wrapped, in a scrollable view; folded it is one cut row per line"), ("click on the LOG tile", "open the whole log, wrapped, in a scrollable view; the tile is one cut row per entry"),("o", "open the picked deliverable"), ("a", "approve the picked deliverable, shows the hash first"), ("click", "pick a deliverable; a second click follows it")]),
        Page::ChainMap(_) => v.extend([("h j k l", "move between the boxes, arrows work too"), ("o", "open the detail page of this chain's own task (the parent of the boxes)"), ("O", "open the detail page of the focused box's task, even when that box is a chain"), ("u", "up to the chain of the parent")]),
        _ => {}
    }
    v
}

fn runbook(name: &str) -> [&'static str; 3] {
    match name {
        "Quota" => ["see which sessions spent the window", "open the harness and hand off to a freer one", "stop arming chains until the window resets"],
        "Loop" => ["see the repeated calls", "open the looping session", "renew it from its context pack"],
        "Progress" => ["see the sessions with no progress", "open the task of the worst one", "ask the owner or split the leaf"],
        "Human wait" => ["see the longest waits", "open the needs-you queue", "answer, or flip the leaf to human"],
        "Tool calls" => ["see the failing tool and session", "open the session", "fix the cause, then renew it"],
        "Outcome" => ["see the sessions that ended in error", "open the oldest one", "review its deliverables before reuse"],
        "Context" => ["see the sessions over the limit", "open the biggest one", "renew it from its context pack"],
        "Ownership" => ["see the tasks nobody picked up", "open the oldest", "assign it, or mark it human"],
        "Schedule" => ["see the leaves with negative slack", "open the schedule page for the critical path", "cut scope, add workers or move the deadline"],
        _ => ["see the leaves that started late", "open the predecessor", "close it or re-plan the chain"],
    }
}

impl App {
    /// How the session reaches a task: named in the log, by working directory, or unlinked with its candidates.
    fn session_link(&self, x: &crate::queue::Session) -> crate::collect::Link {
        let cwd = self.events.iter().filter(|e| e.session == x.id).find_map(|e| match &e.payload { crate::event::Payload::Start { cwd } => Some(cwd.as_str()), _ => None }).unwrap_or("");
        crate::collect::link(x.task, cwd, &self.tasks)
    }

    fn host_age(&self, host: &str) -> String {
        let last = self.events.iter().rev().find(|e| e.host == host).and_then(|e| minutes(&e.time));
        match (last, minutes(&self.now)) {
            (Some(l), Some(n)) => format!("{} min ago", (n - l).max(0)),
            _ => "never".into(),
        }
    }

    /// The title and the `label, value` pairs of the task tile. One place feeds both the plain rows and the page header.
    fn task_cells(&self, id: u32) -> Option<(String, Vec<(&'static str, String)>)> {
        let tk = tree::find(&self.tasks, id)?;
        let field = |k: &str| tk.get(k).filter(|x| !x.is_empty()).unwrap_or("-").to_string();
        let named = |n: u32| tree::find(&self.tasks, n).map_or(n.to_string(), |x| format!("{n}  {}", x.title()));
        let after: Vec<String> = tk.after().into_iter().map(named).collect();
        let forecast = crate::schedule::plan(&self.tasks, &self.now).ok().and_then(|p| p.into_iter().find(|n| n.id == id)).and_then(|n| crate::schedule::forecast_finish(&n, &self.now));
        let baseline = match (tk.get("baseline").filter(|b| !b.is_empty()), forecast) {
            (Some(b), Some(f)) => format!("{b}, forecast {f}, {:+.1} working hours", crate::schedule::variance_h(b, &f).unwrap_or(0.0)),
            (Some(b), None) => format!("{b}, no forecast"),
            (None, _) => "none yet (`mon baseline` stamps the forecast once)".into(),
        };
        let mut cells = vec![
            ("status", tk.status().map(|s| s.as_str()).unwrap_or("?").to_string()),
            ("who", field("who")),
            ("priority", field("priority")),
            ("effort", field("effort")),
            ("deadline", field("deadline")),
            ("tags", field("tags")),
            ("created", field("created")),
            ("by", field("by")),
            ("parent", tk.parent().map_or("-".to_string(), named)),
            ("after", if after.is_empty() { "-".into() } else { after.join("; ") }),
            ("baseline", baseline),
        ];
        // pic is optional: the row exists only when somebody is written down
        if let Some(pic) = tk.get(Field::Pic.as_str()).filter(|p| !p.is_empty()) {
            cells.insert(2, ("pic", pic.to_string()));
        }
        Some((tk.title().to_string(), cells))
    }

    /// The task tile as plain rows, one `label  value` pair per row (the narrow-screen and fallback form).
    pub(super) fn task_rows(&self, id: u32) -> Vec<PRow> {
        let Some((title, cells)) = self.task_cells(id) else { return vec![colored_row(Col::Bad, format!("task {id} does not exist: {}", panels::empty("focus")))] };
        let mut rows = vec![primary_row(title), dim_row("")];
        rows.extend(cells.into_iter().map(|(k, v)| primary_row(format!("{k:<9} {v}"))));
        rows
    }

    /// The task tile as a full-width header drawn above the page's columns: the title, then the fields in up to three columns, each
    /// value wrapped inside its own column so nothing is cut off and nothing is one long line.
    fn task_header(&self, id: u32, w: usize) -> Vec<Vec<Seg>> {
        let Some((title, cells)) = self.task_cells(id) else { return vec![] };
        let inner = w.saturating_sub(4);
        let k = (inner / 44).clamp(1, 3);
        let cw = inner / k;
        let room = cw.saturating_sub(12).max(8);
        let mut columns: Vec<Vec<String>> = vec![];
        for chunk in cells.chunks(cells.len().div_ceil(k)) {
            let mut lines = vec![];
            for (label, value) in chunk {
                for (i, part) in wrap_words(value, room).iter().enumerate() {
                    lines.push(format!("{:<10}{part}", if i == 0 { *label } else { "" }));
                }
            }
            columns.push(lines);
        }
        let mut lines: Vec<Vec<Seg>> = wrap_words(&title, inner.max(8)).into_iter().map(|l| vec![bold(Col::Primary, format!(" {l}"))]).collect();
        lines.push(vec![seg(Col::Primary, " ")]);
        for r in 0..columns.iter().map(Vec::len).max().unwrap_or(0) {
            let line = columns.iter().map(|col| seg(Col::Primary, format!(" {:<width$}", col.get(r).map_or("", |s| s.as_str()), width = cw - 1))).collect();
            lines.push(line);
        }
        let ph = lines.len() + 2;
        App::panel("TASK", Col::Dim, lines, w, ph)
    }

    /// The five task health tiles side by side, like the Health page's: name, step, bar where something is counted, the count line and the state.
    fn health_tiles(&self, id: u32, w: usize) -> Vec<Vec<Seg>> {
        let ts = crate::taskhealth::tiles(&self.tasks, &self.root, &self.events, id, &self.now);
        if ts.is_empty() || w < ts.len() * 20 {
            return vec![];
        }
        let tw = w / ts.len();
        let inner = tw - 2;
        let boxes: Vec<Vec<Vec<Seg>>> = ts.iter().map(|x| {
            let (glyph, word, col) = match x.verdict {
                health::Verdict::Act => ("■", "ACT", Col::Bad),
                health::Verdict::Warn => ("▲", "WARN", Col::Warn),
                health::Verdict::Ok => ("●", "OK", Col::Ok),
                health::Verdict::Unknown => ("?", "unknown", Col::Dim),
            };
            let bar = x.bar.map_or(String::new(), |(n, m)| {
                let f = (n * 10 / m.max(1)) as usize;
                format!("{}{} {n}/{m}", "█".repeat(f), "░".repeat(10 - f))
            });
            let mut text = wrap_words(&x.line, inner.saturating_sub(2).max(8));
            text.resize(2, String::new());
            let lines = vec![
                vec![seg(Col::Dim, format!(" {}", x.mode))],
                vec![seg(col, format!(" {bar}"))],
                vec![seg(Col::Primary, format!(" {}", text[0]))],
                vec![seg(Col::Primary, format!(" {}", text[1]))],
                vec![bold(col, format!(" {glyph} {word}"))],
            ];
            App::panel(x.name, col, lines, tw, 7)
        }).collect();
        (0..7).map(|r| {
            let mut row: Vec<Seg> = boxes.iter().flat_map(|b| b[r].iter().map(|s| Seg(s.0, s.1, s.2.clone()))).collect();
            let used: usize = row.iter().map(|s| s.2.chars().count()).sum();
            row.push(seg(Col::Primary, " ".repeat(w.saturating_sub(used))));
            row
        }).collect()
    }

    /// The sections of a page, built from the event log, the usage feeds and the task store.
    pub(super) fn doc(&self, p: &Page) -> Vec<Section> {
        let mut s: Vec<Section> = vec![];
        match p {
            Page::ChainMap(cid) => return self.chain_map_doc(*cid),
            Page::ChainIndex => {
                s = self.chain_index_doc();
                s.push(nav());
            }
            Page::Indicator(name) => {
                let ts = health::tiles(&self.events, &self.tasks, &health::quota_windows(&self.cfg.usage), &self.now);
                let Some(tl) = ts.iter().find(|x| x.name == name) else { return vec![sec("MISSING", vec![colored_row(Col::Bad, "no such indicator")]), nav()] };
                let mut rows = vec![primary_row(format!("target {} over {} days", tl.target.replace(">=", "≥"), health::WINDOW_DAYS))];
                if tl.verdict == health::Verdict::Unknown {
                    rows.push(dim_row(format!("unknown: needs {} valid events, has {}", tl.needed, tl.valid)));
                } else {
                    rows.push(primary_row(format!("budget left {} of {} valid events", tl.left, tl.budget)));
                    rows.push(primary_row(format!("burn {:.1}x  bad {} of {}", tl.burn.unwrap_or(0.0), tl.bad, tl.valid)));
                    if let Some(h) = tl.empty_hours {
                        rows.push(colored_row(Col::Warn, format!("empty in {:.0} h at this pace", h)));
                    }
                }
                s.push(sec("TARGET AND BUDGET", rows));
                let sym: Vec<PRow> = tl.bads.iter().rev().take(8).map(|b| colored_row(Col::Warn, format!("▲ {}  {}", b.time, b.line))).collect();
                s.push(sec("SYMPTOMS", if sym.is_empty() { vec![colored_row(Col::Ok, "● no bad events in the window")] } else { sym }));
                let cs = health::causes(&tl.bads);
                let top = cs.first().map(|x| x.1).unwrap_or(1).max(1);
                let mut rows: Vec<PRow> = cs.iter().take(8).map(|(tag, n)| {
                    let to = if let Some(x) = tag.strip_prefix("session ") {
                        Target::Go(Page::Session(x.into()))
                    } else if let Some(x) = tag.strip_prefix("task ") {
                        Target::Go(Page::Task(x.parse().unwrap_or(0)))
                    } else if let Some(x) = tag.strip_prefix("agent ").or(tag.strip_prefix("harness ")) {
                        Target::Go(Page::Harness(x.into()))
                    } else if tag.starts_with("tool ") {
                        Target::Go(Page::Harness(self.cfg.agent(None).0))
                    } else {
                        Target::View(View::Now)
                    };
                    link_row(format!("{tag} {} {n}", "█".repeat((10 * n / top).max(1) as usize)), to)
                }).collect();
                rows.push(dim_row("bars overlap: one bad event has several tags"));
                s.push(sec("CAUSES", rows));
                let rb = runbook(name);
                s.push(sec("RUNBOOK", rb.iter().enumerate().map(|(i, x)| primary_row(format!("{}. {x}", i + 1))).collect()));
                s.push(sec("ACTIONS", vec![link_row("Sessions", Target::Go(Page::SessionsList)), link_row("Event log", Target::Go(Page::EventLog)), link_row("Needs-you queue", Target::View(View::Now)), link_row("Schedule", Target::Go(Page::Schedule))]));
            }
            Page::SessionsList => {
                let rows: Vec<PRow> = self.sessions.iter().map(|x| link_row(format!("{:<9} {:<8} {:<6} {}", x.id.chars().take(9).collect::<String>(), x.state, x.agent, match self.session_link(x) { crate::collect::Link::Event(i) | crate::collect::Link::Cwd(i) => format!("task {i}"), l => l.how() }), Target::Go(Page::Session(x.id.clone())))).collect();
                s.push(sec("SESSIONS", if rows.is_empty() { vec![dim_row(panels::empty("sessions"))] } else { rows }));
                s.push(sec("RELATED", vec![link_row("Hosts", Target::Go(Page::HostsList)), link_row("Provenance", Target::Go(Page::Provenance)), link_row("Event log", Target::Go(Page::EventLog))]));
            }
            Page::HostsList => {
                let mut hosts: Vec<&str> = self.events.iter().map(|e| e.host.as_str()).collect();
                hosts.sort();
                hosts.dedup();
                let ages = crate::collect::host_ages(&self.events, minutes(&self.now).unwrap_or(0));
                let rows: Vec<PRow> = hosts.iter().map(|h| link_row(format!("{h}  last event {}{}", self.host_age(h), if ages.get(*h).is_some_and(|a| crate::collect::is_stale(*a)) { "  STALE" } else { "" }), Target::Go(Page::Host((*h).into())))).collect();
                s.push(sec("HOSTS", if rows.is_empty() { vec![dim_row("no host has sent an event yet")] } else { rows }));
                s.push(sec("RELATED", vec![link_row("Sessions", Target::Go(Page::SessionsList)), link_row("Config", Target::Go(Page::Config))]));
            }
            Page::Host(h) => {
                let n = self.events.iter().filter(|e| &e.host == h).count();
                s.push(sec("HOST", vec![primary_row(h.clone()), dim_row(format!("last event {}", self.host_age(h))), dim_row(format!("{n} events recorded"))]));
                let rows: Vec<PRow> = self.sessions.iter().filter(|x| &x.host == h).map(|x| link_row(format!("{} {} {}", x.id.chars().take(9).collect::<String>(), x.agent, x.state), Target::Go(Page::Session(x.id.clone())))).collect();
                s.push(sec("SESSIONS ON THIS HOST", if rows.is_empty() { vec![dim_row("none")] } else { rows }));
                s.push(sec("RELATED", vec![link_row("Hosts", Target::Go(Page::HostsList)), link_row("Event log", Target::Go(Page::EventLog)), link_row("Config", Target::Go(Page::Config))]));
            }
            Page::EventLog => {
                let rows: Vec<PRow> = self.events.iter().rev().take(60).map(|e| {
                    let to = e.task.map(|i| Target::Go(Page::Task(i))).unwrap_or(Target::Go(Page::Session(e.session.clone())));
                    PRow { col: Col::Primary, text: format!("{} {} {} {} {}", e.time, e.agent, e.session.chars().take(8).collect::<String>(), e.kind(), e.payload.args()[0]), link: Some(to) }
                }).collect();
                s.push(sec("LAST EVENTS", if rows.is_empty() { vec![dim_row("no events yet")] } else { rows }));
                s.push(sec("RELATED", vec![link_row("Sessions", Target::Go(Page::SessionsList)), link_row("Hosts", Target::Go(Page::HostsList))]));
            }
            Page::Session(id) => {
                let Some(x) = self.sessions.iter().find(|x| &x.id == id) else { return vec![sec("MISSING", vec![colored_row(Col::Bad, "this session is not in the log")]), nav()] };
                let mut info = vec![primary_row(format!("{} on {}", x.agent, x.host)), dim_row(format!("state {} since {}", x.state, x.since)), dim_row(match x.ctx { Some(p) => format!("context {p}%{}", if p >= CTX_LIMIT { "  renew advised" } else { "" }), None => "context unknown".into() })];
                if x.ended {
                    info.push(dim_row("ended"));
                }
                if !x.pending.is_empty() {
                    info.push(colored_row(Col::Warn, format!("waiting on: {}", x.pending)));
                }
                s.push(sec("SESSION", info));
                let calls: Vec<PRow> = x.tools.iter().rev().take(8).map(|(ok, n)| colored_row(if *ok { Col::Ok } else { Col::Bad }, format!("{} {n}", if *ok { "●" } else { "■" }))).collect();
                s.push(sec("LAST TOOL CALLS", if calls.is_empty() { vec![dim_row("none finished yet")] } else { calls }));
                let mut go = vec![link_row(format!("Harness {}", x.agent), Target::Go(Page::Harness(x.agent.clone()))), link_row(format!("Host {}", x.host), Target::Go(Page::Host(x.host.clone())))];
                let link = self.session_link(x);
                let info_link = link.how();
                if let crate::collect::Link::Event(tid) | crate::collect::Link::Cwd(tid) = link {
                    go.insert(0, link_row(format!("Task {tid} ({info_link})"), Target::Go(Page::Task(tid))));
                    go.push(link_row("Context pack", Target::Go(Page::ContextPack(tid))));
                    go.push(link_row("Chain", Target::Go(Page::Chain(tid))));
                    go.push(link_row("Renew from a fresh pack", Target::Renew(tid)));
                } else {
                    go.push(dim_row(info_link));
                }
                go.push(link_row("Provenance", Target::Go(Page::Provenance)));
                s.push(sec("GO TO AND ACT", go));
            }
            Page::Task(id) => {
                s.push(sec("TASK", self.task_rows(*id)));
                // the panel's actions: one linked row per tile that is not ok, then the single next step (the tiles themselves are drawn by `health_tiles`)
                let ht = crate::taskhealth::tiles(&self.tasks, &self.root, &self.events, *id, &self.now);
                let mut hr: Vec<PRow> = ht.iter().filter(|x| !x.todo.is_empty() && matches!(x.verdict, health::Verdict::Act | health::Verdict::Warn)).map(|x| {
                    let text = format!("{}: {}", x.name, x.todo);
                    let col = if x.verdict == health::Verdict::Act { Col::Bad } else { Col::Warn };
                    match &x.act {
                        crate::taskhealth::Act::Deliverables => PRow { col, text, link: Some(Target::Go(Page::Deliverable(*id))) },
                        crate::taskhealth::Act::Task(n) => PRow { col, text, link: Some(Target::Go(Page::Task(*n))) },
                        crate::taskhealth::Act::Deadline => PRow { col, text, link: Some(Target::Menu(Menu::Fields(*id))) },
                        crate::taskhealth::Act::None => PRow { col, text, link: None },
                    }
                }).collect();
                match crate::taskhealth::next(&ht) {
                    Some(n) => hr.insert(0, colored_row(Col::Accent, format!("Next: {}", n.todo))),
                    None => hr.push(dim_row("nothing to do: every tile is ok or unknown")),
                }
                s.push(sec("TASK HEALTH", hr));
                if let Some(tk) = tree::find(&self.tasks, *id) {
                    let state = pace::state(&self.tasks, tk, &self.now);
                    if state != pace::TaskState::Unknown {
                        s[0].rows.push(colored_row(Col::Warn, format!("pace {}", state.word())));
                    }
                    let blockers: Vec<PRow> = tree::blockers(&self.tasks, tk).iter().map(|b| link_row(format!("▲ blocked by {} {}", b.id(), b.title()), Target::Go(Page::Task(b.id())))).collect();
                    if !blockers.is_empty() {
                        s.push(sec("BLOCKED BY", blockers));
                    }
                    let room = (self.size.0 / page_cols(self.size.0, Some(&Page::Task(*id)))).saturating_sub(5).max(8);
                    // folded: one row per line, cut at the tile edge, no wrapping; a click anywhere on the tile opens the whole brief wrapped
                    let all = md_rows(tk.description(), usize::MAX);
                    let mut brief: Vec<PRow> = all.iter().take(12).map(|r| PRow { col: r.col, text: one_line(&r.text, room), link: None }).collect();
                    if all.len() > 12 {
                        brief.push(dim_row(format!("… {} more lines", all.len() - 12)));
                    }
                    s.push(sec("BRIEF", if brief.is_empty() { vec![dim_row("no brief")] } else { brief }));
                    let log = tk.log_lines();
                    // one row per entry, cut at the tile edge; a click anywhere on the tile opens the whole log in its own view
                    let mut rows: Vec<PRow> = log[log.len().saturating_sub(8)..].iter().map(|e| dim_row(one_line(e.trim_start_matches("- "), room))).collect();
                    if log.len() > 8 {
                        rows.insert(0, link_row(format!("all {} lines", log.len()), Target::Log(*id)));
                    }
                    s.push(sec("LOG", rows));
                    // what the owner asked the active session and what it answered, newest last
                    let convo = convo_entries(&log);
                    if !convo.is_empty() {
                        // wrapped to the tile, capped at CONVO_MAX lines: the oldest lines drop off the top, the newest stay at the bottom
                        let mut rows: Vec<PRow> = convo.iter().flat_map(|(reply, ts, name, text)| {
                            let who = if *reply { name.as_str() } else { "You" };
                            wrap_words(&format!("{who} {}: {text}", &ts[ts.len().saturating_sub(5)..]), room).into_iter().map(|s| colored_row(if *reply { Col::Ok } else { Col::Accent }, s)).collect::<Vec<_>>()
                        }).collect();
                        if rows.len() > CONVO_MAX {
                            let cut = rows.len() - (CONVO_MAX - 1);
                            rows.drain(..cut);
                            rows.insert(0, dim_row(format!("↑ {cut} earlier lines: click to read all")));
                        }
                        s.push(sec("CONVERSATION WITH THE ACTIVE SESSION", rows));
                    }
                    if !self.out.is_empty() {
                        let n = self.out.len();
                        s.push(sec(if self.running() { "AGENT REPLY (running)" } else { "AGENT REPLY" }, self.out[n.saturating_sub(14)..].iter().map(|o| primary_row(o.clone())).collect()));
                    }
                    s.push(sec("ASK OR ACT", vec![dim_row(format!("mode {}: Ask never writes, Act is scoped to this leaf", self.mode.word())), link_row("Write a question", Target::Ask(*id))]));
                    let ds = Store::deliverables(tk).unwrap_or_default();
                    // this tile only reports; open and approve live on the deliverables page
                    let rows: Vec<PRow> = ds.iter().map(|x| {
                        let (txt, col) = match x.check(&self.root) {
                            Err(e) => (format!("invalid: {e}"), Col::Bad),
                            Ok(()) if x.is_approved() => ("approved".to_string(), Col::Ok),
                            Ok(()) => ("valid, not approved".to_string(), Col::Warn),
                        };
                        PRow { col, text: format!("{} {txt}", x.label()), link: None }
                    }).collect();
                    let mut rows = rows;
                    if rows.is_empty() {
                        rows.push(dim_row("none of its own"));
                    }
                    // a parent owns few deliverables and its descendants hold them: say so, and link the page that lists them
                    if let Ok(v) = Store::review_list(&self.tasks, *id, 0, usize::MAX) {
                        let below: Vec<&crate::store::ReviewEntry> = v.entries.iter().filter(|e| e.task != *id).collect();
                        if !below.is_empty() {
                            let tasks: HashSet<u32> = below.iter().map(|e| e.task).collect();
                            let approved = below.iter().filter(|e| e.d.is_approved()).count();
                            let unexplained = below.iter().filter(|e| e.d.explanation.is_empty()).count();
                            rows.push(colored_row(Col::Warn, format!("below this task: {} deliverables in {} tasks, {approved} approved, {unexplained} not explained", below.len(), tasks.len())));
                        }
                    }
                    rows.push(link_row("Open the deliverables page", Target::Go(Page::Deliverable(*id))));
                    s.push(sec("DELIVERABLES", rows));
                    s.push(sec("DISCUSS", vec![link_row("Discuss this node", Target::Discuss(*id)), link_row("Copy the context text", Target::CopyContext(*id))]));
                        let deps: Vec<PRow> = self.tasks.iter().filter(|x| x.after().contains(id)).map(|x| link_row(format!("{} {}", x.id(), x.title()), Target::Go(Page::Task(x.id())))).collect();
                    if !deps.is_empty() {
                        s.push(sec("LEAVES THAT DEPEND ON THIS", deps));
                    }
                    let kids: Vec<PRow> = self.tasks.iter().filter(|x| x.parent() == Some(*id)).map(|x| link_row(format!("{} {}", x.id(), x.title()), Target::Go(Page::Task(x.id())))).collect();
                    s.push(sec("CHILDREN", if kids.is_empty() { vec![dim_row("a leaf")] } else { kids }));
                }
                let ss: Vec<PRow> = self.sessions.iter().filter(|x| x.task == Some(*id)).map(|x| link_row(format!("{} {}", x.id.chars().take(9).collect::<String>(), x.state), Target::Go(Page::Session(x.id.clone())))).collect();
                s.push(sec("SESSIONS", if ss.is_empty() { vec![dim_row(panels::empty("sessions-by-task"))] } else { ss }));
                s.push(sec("GO TO AND ACT", vec![
                    link_row("Edit a field", Target::Menu(Menu::Fields(*id))), link_row("Change the status", Target::Menu(Menu::Statuses(*id))), link_row("Ask or act", Target::Go(Page::AskAct(*id))), link_row("Show in the tree", Target::Focus(*id)),
                    link_row("Context pack", Target::Go(Page::ContextPack(*id))), link_row("History", Target::Go(Page::TaskHistory(*id))), link_row("Chain", Target::Go(Page::Chain(*id))),
                    link_row("Schedule", Target::Go(Page::Schedule)), link_row("Provenance", Target::Go(Page::Provenance)),
                ]));
            }
            Page::Chains => {
                match crate::schedule::plan(&self.tasks, &self.now) {
                    Err(e) => s.push(sec("CHAINS", vec![colored_row(Col::Bad, e)])),
                    Ok(nodes) => {
                        let p = crate::chain::pack(&self.tasks, &nodes);
                        if p.current.is_empty() {
                            s.push(sec("CHAINS", vec![dim_row("no open leaves")]));
                        } else {
                            let (before, after) = (crate::chain::ai_runs(&self.tasks, &p.current), crate::chain::ai_runs(&self.tasks, &p.packed));
                            s.push(sec("FRAGMENTATION", vec![primary_row(format!("ai runs as planned: {before}; packed: {after}")), dim_row("packed keeps every after link and keeps ai leaves together")]));
                            let crit: Vec<PRow> = p.packed.iter().filter(|id| nodes.iter().any(|n| n.id == **id && n.critical)).filter_map(|id| tree::find(&self.tasks, *id)).map(|x| PRow { col: Col::Bad, text: format!("{} {}", x.id(), x.title()), link: Some(Target::Go(Page::Task(x.id()))) }).collect();
                            s.push(sec("CRITICAL PATH", if crit.is_empty() { vec![dim_row("none known: give leaves an effort and after links")] } else { crit }));
                            let ls: Vec<&Task> = p.packed.iter().filter_map(|id| tree::find(&self.tasks, *id)).collect();
                            let mut rows = vec![];
                            let mut i = 0;
                            while i < ls.len() {
                                let human = ls[i].is_human();
                                let j = i + ls[i..].iter().take_while(|x| x.is_human() == human).count();
                                let doing = ls[i..j].iter().filter(|x| x.status() == Ok(Status::Doing)).count();
                                let head = if human { format!("HUMAN, {} step{}", j - i, if j - i == 1 { "" } else { "s" }) } else { format!("AI RUN, {} leaves, {doing} running", j - i) };
                                rows.push(colored_row(if human { Col::Warn } else { Col::Accent }, head));
                                for x in &ls[i..j] {
                                    let st = x.status().map(|s| s.display()).unwrap_or("?");
                                    let slack = nodes.iter().find(|n| n.id == x.id()).and_then(|n| n.slack).map(|v| format!(" slack {v:.0}h")).unwrap_or_default();
                                    rows.push(PRow { col: if x.status() == Ok(Status::Doing) { Col::Active } else { Col::Primary }, text: format!("  {} {} [{st}]{slack}", x.id(), x.title()), link: Some(Target::Go(Page::Task(x.id()))) });
                                }
                                i = j;
                            }
                            s.push(sec("PACKED ORDER", rows));
                        }
                    }
                }
                s.push(sec("GO TO", vec![link_row("Schedule", Target::Go(Page::Schedule)), link_row("Sessions", Target::Go(Page::SessionsList))]));
            }
            Page::Chain(id) => {
                let mut leaves: Vec<&Task> = self.tasks.iter().filter(|x| x.id() == *id || x.parent() == Some(*id)).collect();
                leaves.sort_by_key(|x| x.id());
                let mut stopped = false;
                let rows: Vec<PRow> = leaves.iter().map(|x| {
                    let human = x.is_human();
                    let txt = format!("{} {} {}{}", x.id(), x.title(), if human { crate::task::Who::Human } else { crate::task::Who::Ai }, if stopped { "  (after the gate)" } else { "" });
                    stopped |= human;
                    PRow { col: if human { Col::Warn } else { Col::Primary }, text: txt, link: Some(Target::Go(Page::Task(x.id()))) }
                }).collect();
                s.extend(self.chain_sections(*id));
                s.push(sec("LEAVES IN ORDER; THE RUN STOPS AT THE FIRST HUMAN LEAF", rows));
                let st = self.chain_state(*id);
                let armed = st[0] == "ARMED";
                let mut arming = vec![colored_row(if armed { Col::Ok } else { Col::Dim }, st[0].clone()), primary_row(st[1].clone()), primary_row(st[2].clone())];
                arming.push(if armed { link_row("Disarm: no new session will start", Target::Disarm(*id)) } else { link_row("Arm: launch ai leaves one by one, stop at the first human leaf", Target::Arm(*id)) });
                s.push(sec("ARMING", arming));
                s.push(sec("GO TO", vec![link_row("Task", Target::Go(Page::Task(*id))), link_row("Schedule", Target::Go(Page::Schedule)), link_row("Sessions", Target::Go(Page::SessionsList))]));
            }
            Page::Harness(name) => {
                let ss: Vec<&crate::queue::Session> = self.sessions.iter().filter(|x| &x.agent == name).collect();
                let mut info = vec![primary_row(name.clone()), dim_row(format!("{} sessions, {} running", ss.len(), ss.iter().filter(|x| !x.ended).count())), dim_row("model: not recorded in the log")];
                let w = health::quota_windows(&self.cfg.usage);
                if !w.is_empty() {
                    info.push(dim_row(format!("{} usage windows read from {} feeds, {} reached the limit", w.len(), self.cfg.usage.len(), w.iter().filter(|x| x.2).count())));
                }
                let qs = crate::quota::read(&self.cfg, minutes(&self.now).unwrap_or(0));
                if let Some(q) = qs.iter().find(|q| &q.name == name) {
                    let b = |x: Option<f64>| x.map_or("unknown".to_string(), |v| format!("{v:.1}"));
                    info.push(dim_row(format!("quota {:?}: {:.0}% used, burn {} over the short window and {} over the long one", q.state, q.used, b(q.burn_short), b(q.burn_long))));
                    if q.state != crate::quota::QState::Ok {
                        info.push(colored_row(Col::Warn, crate::quota::handoff(&qs, &self.cfg, name).unwrap_or("no other harness has a usage feed".into())));
                    }
                }
                s.push(sec("HARNESS", info));
                let rows: Vec<PRow> = ss.iter().map(|x| link_row(format!("{} {} {}", x.id.chars().take(9).collect::<String>(), x.state, x.ctx.map(|p| format!("{p}%")).unwrap_or("?".into())), Target::Go(Page::Session(x.id.clone())))).collect();
                s.push(sec("SESSIONS", if rows.is_empty() { vec![dim_row("none")] } else { rows }));
                s.push(sec("GO TO", vec![link_row("Config", Target::Go(Page::Config)), link_row("Provenance", Target::Go(Page::Provenance)), link_row("Indicator: Quota", Target::Go(Page::Indicator("Quota".into()))), link_row("Event log", Target::Go(Page::EventLog))]));
            }
            Page::Deliverable(id) => {
                // the whole page is one column, so the text can be wide
                let room = self.size.0.saturating_sub(10).max(24);
                let tk = tree::find(&self.tasks, *id);
                // the task summary: always shown, never folded
                let sum = tk.map(Store::summary).unwrap_or_default();
                let rows: Vec<PRow> = if sum.len() == crate::deliverable::SUMMARY_PARTS.len() {
                    crate::deliverable::SUMMARY_PARTS.iter().zip(&sum).flat_map(|(n, v)| wrap_words(&format!("{n}: {v}"), room).into_iter().map(primary_row)).collect()
                } else {
                    vec![dim_row("no summary yet: mon summary ID GOAL DID RESULT CAVEAT SURPRISE DECIDE")]
                };
                s.push(sec(&format!("SUMMARY OF TASK {id}"), rows));
                // ONE flat list of the deliverables to review: this task's own and every descendant's, each with its
                // task. Not grouped and not a page to descend into. Those still to review come first. One block open at a time.
                let needs = |x: &crate::deliverable::Deliverable| x.check(&self.root).is_err() || !x.is_approved();
                if let Ok(mut list) = Store::review_list(&self.tasks, *id, 0, usize::MAX) {
                    list.entries.sort_by_key(|e| !needs(&e.d)); // stable: tree order inside each half
                    let to_review = list.entries.iter().filter(|e| needs(&e.d)).count();
                    let mut rows: Vec<PRow> = vec![];
                    // no next/previous rows: the whole list is on the page and the page scrolls (wheel, PageUp and
                    // PageDown, j and k follow the pick); a hard cap keeps a huge subtree from flooding it
                    for e in list.entries.iter().take(DEL_LIST_MAX) {
                        let open = self.del_open == Some((e.task, e.index));
                        let (col, state) = match e.d.check(&self.root) {
                            Err(err) => (Col::Bad, format!("invalid: {err}")),
                            Ok(()) if e.d.is_approved() => (Col::Ok, format!("approved {}", e.d.hash)),
                            Ok(()) => (Col::Warn, "valid, not approved".to_string()),
                        };
                        rows.push(PRow { col, text: format!("{} {} {} [{}] {}  {state}", if open { "-" } else { "+" }, e.task, one_line(&e.title, 26), e.index, e.d.label()), link: Some(Target::Fold(e.task, e.index)) });
                        if open {
                            if e.d.explanation.is_empty() {
                                rows.push(dim_row("      not explained yet: mon deliverable explain ID N WHAT WHY LOOK NOT STATUS"));
                            }
                            for (n, v) in crate::deliverable::EXPLAIN_PARTS.iter().zip(&e.d.explanation) {
                                rows.extend(wrap_words(&format!("{n}: {v}"), room.saturating_sub(6)).into_iter().map(|line| primary_row(format!("      {line}"))));
                            }
                            rows.push(link_row("      Open it", Target::OpenAt(e.task, e.index)));
                            rows.push(link_row("      Approve it", Target::ApproveAt(e.task, e.index)));
                        }
                    }
                    if list.total > DEL_LIST_MAX {
                        rows.push(dim_row(format!("only the first {DEL_LIST_MAX} of {} are listed: open the deliverables page of a child task to see the rest", list.total)));
                    }
                    s.push(sec(&format!("DELIVERABLES TO REVIEW: {to_review} not approved of {}", list.total), if rows.is_empty() { vec![dim_row("none")] } else { rows }));
                    if let Some(e) = list.entries.iter().find(|e| Some((e.task, e.index)) == self.del_open).filter(|e| e.d.kind == crate::deliverable::Kind::Document) {
                        let vs = crate::changes::versions(&self.root, &e.d.value).unwrap_or_default();
                        let mut v: Vec<PRow> = vec![];
                        for n in (0..vs.len()).rev().take(12) {
                            v.push(link_row(format!("version {n} ({}), as built", vs[n]), Target::Build(e.task, n, false)));
                            if n > 0 {
                                v.push(link_row(format!("version {n} marked against version {}", n - 1), Target::Build(e.task, n, true)));
                            }
                        }
                        s.push(sec("VERSIONS OF THE OPEN DOCUMENT", if v.is_empty() { vec![dim_row("no commits of this file yet")] } else { v }));
                    }
                }
                s.push(sec("GO TO", vec![link_row("Task", Target::Go(Page::Task(*id))), link_row("Provenance", Target::Go(Page::Provenance)), link_row("Edit fields", Target::Go(Page::TaskEditor(*id)))]));
            }
            Page::Config => {
                let mut rows = vec![dim_row(format!("{}/agent-monitor.conf", self.root.display())), primary_row(format!("label {}", self.cfg.label.clone().unwrap_or("-".into())))];
                rows.push(primary_row(format!("default agent {}", self.cfg.default_agent.clone().unwrap_or("first listed".into()))));
                s.push(sec("CONFIG FILE", rows));
                let ag: Vec<PRow> = self.cfg.agents.iter().map(|(n, cmd)| link_row(format!("{n}: {}", cmd.chars().take(40).collect::<String>()), Target::Go(Page::Harness(n.clone())))).collect();
                s.push(sec("AGENTS", if ag.is_empty() { vec![dim_row("none: only the demo agent prints the prompt")] } else { ag }));
                let mut other: Vec<PRow> = self.cfg.openers.iter().map(|(e, cmd)| dim_row(format!("open.{e} = {cmd}"))).collect();
                other.extend(self.cfg.keys.iter().map(|(k, cmd)| dim_row(format!("key.{k} = {cmd}"))));
                other.extend(self.cfg.usage.iter().map(|(n, pth)| dim_row(format!("usage.{n} = {pth}"))));
                s.push(sec("OPENERS, KEYS, USAGE FEEDS", if other.is_empty() { vec![dim_row("none set")] } else { other }));
                s.push(sec("GO TO", vec![link_row("Hosts", Target::Go(Page::HostsList)), link_row("Command line", Target::Cmd), link_row("Help", Target::Help)]));
            }
            Page::Stores => {
                let all = self.store_summaries();
                if all.len() < 2 {
                    s.push(sec("ONE STORE", vec![dim_row("add `store.NAME = path` to agent-monitor.conf to list another store here")]));
                }
                for st in &all {
                    let mut rows = vec![dim_row(st.root.display().to_string())];
                    if let Some(e) = &st.error {
                        rows.push(colored_row(Col::Bad, e.clone()));
                    } else {
                        let counts: Vec<String> = st.counts.iter().map(|(status, n)| format!("{} {n}", status.display())).collect();
                        rows.push(primary_row(format!("{} tasks: {}", st.total, counts.join("  "))));
                        rows.extend(st.waiting.iter().map(|(id, title)| colored_row(Col::Review, format!("{}:{id} {title}", st.name))));
                    }
                    rows.push(if st.current { dim_row("open now") } else { link_row("Open this store", Target::Store(st.root.clone())) });
                    s.push(sec(&st.name, rows));
                }
                s.push(nav());
            }
            Page::ContextPack(id) => {
                let text =crate::context::context(&self.tasks, *id, crate::context::DEPTH, &self.now, crate::context::BUDGET_TOKENS).map(|b| crate::context::with_signatures(b, &self.tasks, *id, &self.root, crate::context::BUDGET_TOKENS)).unwrap_or_else(|e| e);
                let mut rows: Vec<PRow> = text.lines().take(40).map(|x| primary_row(x.to_string())).collect();
                rows.push(dim_row(format!("about {} tokens of {} allowed", text.len() / 4, crate::context::BUDGET_TOKENS)));
                s.push(sec("WHAT A FRESH SESSION GETS", rows));
                s.push(sec("GO TO", vec![link_row("Task", Target::Go(Page::Task(*id))), link_row("Ask or act", Target::Go(Page::AskAct(*id))), link_row("Renew from this pack", Target::Renew(*id))]));
            }
            Page::Provenance => {
                let mut rows: Vec<PRow> = self.sessions.iter().map(|x| link_row(format!("{} {} {} {}", x.since, x.agent, x.id.chars().take(8).collect::<String>(), x.task.map(|i| format!("task {i}")).unwrap_or("unlinked".into())), Target::Go(Page::Session(x.id.clone())))).collect();
                rows.push(dim_row("model and provider: not recorded in the log, never guessed"));
                s.push(sec("WHO MADE WHAT", if rows.len() == 1 { vec![dim_row("no sessions yet")] } else { rows }));
                let launches: Vec<PRow> = self.events.iter().rev().filter(|e| e.is(EventKind::Launch)).take(10).map(|e| primary_row(format!("{} launch {}", e.time, e.payload.args().join(" ")))).collect();
                s.push(sec("LAUNCHES FROM THIS SCREEN", if launches.is_empty() { vec![dim_row("none")] } else { launches }));
                s.push(sec("GO TO", vec![link_row("Sessions", Target::Go(Page::SessionsList)), link_row("Event log", Target::Go(Page::EventLog))]));
            }
            Page::TaskHistory(id) => {
                let h = Store::open(&self.root).history(*id).unwrap_or_else(|e| e);
                let rows: Vec<PRow> = h.lines().take(30).map(|x| primary_row(x.to_string())).collect();
                s.push(sec("COMMITS THAT CHANGED THIS TASK", if rows.is_empty() { vec![dim_row("no history yet")] } else { rows }));
                s.push(sec("GO TO", vec![link_row("Task", Target::Go(Page::Task(*id))), link_row("Show it in the tree", Target::Focus(*id)), link_row("Provenance", Target::Go(Page::Provenance))]));
            }
            Page::AskAct(id) => {
                s.push(sec("THE TASK", self.task_rows(*id)));
                s.push(sec("MODES", vec![primary_row("ask: the agent answers and writes nothing"), primary_row("act: the agent may change this task's leaf only"), dim_row("both start a fresh session from the context pack")]));
                s.push(sec("ACT", vec![link_row("Write the question", Target::Ask(*id)), link_row("Context pack", Target::Go(Page::ContextPack(*id))), link_row("Task", Target::Go(Page::Task(*id)))]));
            }
            Page::TaskEditor(id) => {
                s.push(sec("FIELDS", self.task_rows(*id)));
                s.push(sec("EDIT", vec![link_row("Edit a field", Target::Menu(Menu::Fields(*id))), link_row("Change the status", Target::Menu(Menu::Statuses(*id))), link_row("Move or other changes: command line", Target::Cmd), dim_row("every change is one commit and can be undone")]));
                s.push(sec("GO TO", vec![link_row("Task", Target::Go(Page::Task(*id))), link_row("History", Target::Go(Page::TaskHistory(*id))), link_row("Context pack", Target::Go(Page::ContextPack(*id)))]));
            }
            Page::Schedule => return self.schedule_doc(),
            Page::Proposed => {
                let prop: Vec<&Task> = self.tasks.iter().filter(|x| x.tags().contains(&"proposed")).collect();
                let rows: Vec<PRow> = prop.iter().map(|x| link_row(format!("{} {}  by {}", x.id(), x.title(), x.get("by").unwrap_or("")), Target::Go(Page::Task(x.id())))).collect();
                s.push(sec("PROPOSED BY AN AGENT, NOT YET ACCEPTED", if rows.is_empty() { vec![dim_row("none: nothing is waiting for your accept")] } else { rows }));
                let accept: Vec<PRow> = prop.iter().map(|x| link_row(format!("Accept {} {}", x.id(), x.title()), Target::Accept(x.id()))).collect();
                if !accept.is_empty() {
                    s.push(sec("ACCEPT", accept));
                }
                s.push(sec("GO TO", vec![link_row("Schedule", Target::Go(Page::Schedule)), link_row("Provenance", Target::Go(Page::Provenance)), link_row("Tasks tab", Target::View(View::Tasks))]));
            }
        }
        s.push(nav());
        s
    }

    /// Every link of a page in drawing order, for the selection.
    pub(super) fn page_links(&self, p: &Page) -> Vec<Target> {
        self.doc(p).into_iter().flat_map(|s| s.rows).filter_map(|r| r.link).collect()
    }

    /// The AON network around a task: its ancestors for context, then the open leaves linked to it by `after`, split into chains
    /// (longest path first), each drawn top to bottom with arrows. A node that waits for something outside its chain says so.
    fn chain_sections(&self, id: u32) -> Vec<Section> {
        use std::collections::{HashMap, HashSet, VecDeque};
        let mut out = vec![];
        let mut ctx: Vec<PRow> = tree::ancestors(&self.tasks, id).into_iter().rev().map(|a| PRow { col: Col::Dim, text: format!("{} {}", a.id(), a.title()), link: Some(Target::Go(Page::Task(a.id()))) }).collect();
        if let Some(t) = tree::find(&self.tasks, id) {
            ctx.push(colored_row(Col::Primary, format!("▸ {} {}", t.id(), t.title())));
        }
        out.push(sec("CONTEXT: WHERE THIS TASK SITS", ctx));
        let nodes = match crate::schedule::plan(&self.tasks, &self.now) {
            Ok(n) => n,
            Err(e) => {
                out.push(sec("THE SCHEDULE IS REFUSED", vec![colored_row(Col::Bad, e)]));
                return out;
            }
        };
        let parents: HashSet<u32> = self.tasks.iter().filter_map(|t| t.parent()).collect();
        let open: HashSet<u32> = self.tasks.iter().filter(|t| !parents.contains(&t.id()) && !matches!(t.status(), Ok(Status::Done) | Ok(Status::Cancelled))).map(|t| t.id()).collect();
        let mut preds: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut succs: HashMap<u32, Vec<u32>> = HashMap::new();
        for n in nodes.iter().filter(|n| open.contains(&n.id)) {
            for p in n.preds.iter().filter(|p| open.contains(p)) {
                preds.entry(n.id).or_default().push(*p);
                succs.entry(*p).or_default().push(n.id);
            }
        }
        let own: Vec<u32> = if open.contains(&id) { vec![id] } else { tree::leaves_of(&self.tasks, id).iter().map(|t| t.id()).filter(|i| open.contains(i)).collect() };
        let (mut comp, mut queue): (HashSet<u32>, VecDeque<u32>) = (own.iter().copied().collect(), own.iter().copied().collect());
        while let Some(v) = queue.pop_front() {
            for w in preds.get(&v).into_iter().chain(succs.get(&v)).flatten() {
                if comp.insert(*w) {
                    queue.push_back(*w);
                }
            }
        }
        if comp.is_empty() {
            out.push(sec("CHAINS", vec![dim_row("no open leaf under this task, so it is in no chain")]));
            return out;
        }
        // topological order of the component (Kahn), ties by task number
        let mut order: Vec<u32> = vec![];
        let mut indeg: HashMap<u32, usize> = comp.iter().map(|v| (*v, preds.get(v).map_or(0, |p| p.iter().filter(|x| comp.contains(x)).count()))).collect();
        let mut ready: Vec<u32> = indeg.iter().filter(|(_, n)| **n == 0).map(|(v, _)| *v).collect();
        while !ready.is_empty() {
            ready.sort_unstable_by(|a, b| b.cmp(a));
            let v = ready.pop().unwrap_or_default();
            order.push(v);
            for w in succs.get(&v).into_iter().flatten().filter(|w| comp.contains(w)) {
                if let Some(n) = indeg.get_mut(w) {
                    *n -= 1;
                    if *n == 0 {
                        ready.push(*w);
                    }
                }
            }
        }
        let by_id: HashMap<u32, &crate::schedule::Node> = nodes.iter().map(|n| (n.id, n)).collect();
        // the graph itself: boxes left to right in dependency order, an arrow for every `after` link
        let dag_nodes: Vec<crate::dag::DagNode> = order
            .iter()
            .filter_map(|v| tree::find(&self.tasks, *v).map(|tk| crate::dag::DagNode {
                compact: false,
                id: *v,
                label: tk.title().to_string(),
                sub: format!("{} {}", tk.who_or_ai(), tk.status().map(|s| s.display()).unwrap_or("?")),
                mark: *v == id || own.contains(v),
                critical: by_id.get(v).is_some_and(|n| n.critical),
            }))
            .collect();
        let dag_edges: Vec<(u32, u32)> = order.iter().flat_map(|v| preds.get(v).into_iter().flatten().filter(|p| comp.contains(p)).map(|p| (*p, *v))).collect();
        if dag_edges.is_empty() {
            out.push(sec("AON GRAPH", vec![dim_row("no after links to or from this task, so it stands alone: set after on a task (key e, field after) to chain tasks")]));
        } else {
            let lines = crate::dag::draw(&dag_nodes, &dag_edges, self.size.0.saturating_sub(8).max(40));
            out.push(sec("AON GRAPH: LEFT TO RIGHT IS THE ORDER, ARROWS ARE after LINKS, ◆ CRITICAL, DOUBLE BORDER IS THIS TASK", lines.into_iter().map(|l| PRow { col: if l.contains('║') || l.contains('╔') || l.contains('╚') { Col::Accent } else { Col::Primary }, text: l, link: None }).collect()));
        }
        let mut covered: HashSet<u32> = HashSet::new();
        let mut chains: Vec<Vec<u32>> = vec![];
        loop {
            let free: Vec<u32> = order.iter().copied().filter(|v| !covered.contains(v)).collect();
            if free.is_empty() {
                break;
            }
            let (mut dp, mut prev): (HashMap<u32, usize>, HashMap<u32, u32>) = (HashMap::new(), HashMap::new());
            for v in &free {
                let best = preds.get(v).into_iter().flatten().filter(|p| dp.contains_key(p)).max_by_key(|p| dp[*p]);
                dp.insert(*v, 1 + best.map_or(0, |p| dp[p]));
                if let Some(p) = best {
                    prev.insert(*v, *p);
                }
            }
            let end = free.iter().copied().max_by_key(|v| (dp[v], std::cmp::Reverse(*v))).unwrap_or_default();
            let mut chain = vec![end];
            while let Some(p) = prev.get(chain.last().unwrap_or(&end)) {
                chain.push(*p);
            }
            chain.reverse();
            covered.extend(chain.iter().copied());
            chains.push(chain);
        }
        let ai = comp.iter().filter(|v| tree::find(&self.tasks, **v).is_some_and(|t| !t.is_human())).count();
        out.push(sec("ORDER", vec![primary_row(format!("{} open leaves in {} chain{}; {ai} ai, {} human", comp.len(), chains.len(), if chains.len() == 1 { "" } else { "s" }, comp.len() - ai)), dim_row("read each chain top to bottom; a leaf starts after the one above it")]));
        for (k, chain) in chains.iter().enumerate() {
            let critical = chain.iter().all(|v| by_id.get(v).is_some_and(|n| n.critical));
            let mut rows = vec![];
            for (i, v) in chain.iter().enumerate() {
                if i > 0 {
                    rows.push(dim_row("      ↓"));
                }
                let Some(task) = tree::find(&self.tasks, *v) else { continue };
                let here = *v == id || own.contains(v);
                let others: Vec<String> = preds.get(v).into_iter().flatten().filter(|p| i == 0 || chain[i - 1] != **p).map(|p| p.to_string()).collect();
                let extra = if others.is_empty() { String::new() } else { format!("  (also after {})", others.join(", ")) };
                let slack = by_id.get(v).and_then(|n| n.slack).map(|s| format!("  slack {s:.0}h")).unwrap_or_default();
                rows.push(PRow {
                    col: if here { Col::Accent } else if task.is_human() { Col::Warn } else { Col::Primary },
                    text: format!("{}{:<3} {} [{} {}]{slack}{extra}", if here { "▸ " } else { "  " }, v, task.title(), task.who_or_ai(), task.status().map(|s| s.display()).unwrap_or("?")),
                    link: Some(Target::Go(Page::Task(*v))),
                });
            }
            out.push(sec(&format!("CHAIN {}{}", k + 1, if critical { " (critical path)" } else { "" }), rows));
        }
        out
    }

    /// The page drawn as a grid of boxes: one, two or three columns by width, sections placed in the shortest column.
    pub(super) fn page_view(&self, w: usize, h: usize) -> Vec<String> {
        self.page_compose(w, h).0
    }

    /// The page lines and where its links are on the screen: (screen row, column index, link index), for mouse clicks.
    pub(super) fn page_compose(&self, w: usize, h: usize) -> (Vec<String>, Vec<(usize, usize, usize)>) {
        let Some(p) = self.pages.last() else { return (vec![], vec![]) };
        let mut hits: Vec<(usize, usize, usize)> = vec![];
        let crumbs = format!(" {}", std::iter::once("Health".to_string()).chain(self.pages.iter().map(|x| x.name())).collect::<Vec<_>>().join(" › "));
        let mut out = vec![self.line(vec![bold(Col::Accent, crumbs)], w, false)];
        if let Page::ChainMap(cid) = p {
            out.extend(self.chain_compose(*cid, w, h));
            return (out, vec![]);
        }
        if matches!(p, Page::Schedule) {
            let (lines, hits) = self.schedule_compose(w, h);
            out.extend(lines);
            return (out, hits);
        }
        let cols = page_cols(w, Some(p));
        let tw = w / cols;
        let mut doc = self.doc(p);
        // the task tile is a fixed header across the top of the task page, when the screen is tall enough to keep room for the rest
        let mut head: Vec<Vec<Seg>> = vec![];
        if let Page::Task(id) = p {
            if h >= 30 {
                head = self.task_header(*id, w);
                if h >= 40 {
                    head.extend(self.health_tiles(*id, w)); // below 40 rows the linked TASK HEALTH rows carry it, so the page body keeps its room
                }
                doc.retain(|s| s.title != "TASK");
            }
        }
        let head_h = head.len();
        out.extend(head.into_iter().map(|l| self.line(l, w, false)));
        let links = doc.iter().flat_map(|s| s.rows.iter()).filter(|r| r.link.is_some()).count();
        let sel = self.psel.min(links.saturating_sub(1));
        let mut columns: Vec<Vec<Vec<Seg>>> = (0..cols).map(|_| vec![]).collect();
        let (mut seen, mut sel_line) = (0usize, 0usize);
        let mut tiles_raw: Vec<(String, usize, usize, usize)> = vec![];
        for sct in &doc {
            let ci = (0..cols).min_by_key(|i| columns[*i].len()).unwrap_or(0);
            let start = columns[ci].len();
            let mut lines = vec![];
            let mut my = None;
            for r in sct.rows.iter() {
                if r.link.is_some() {
                    let on = seen == sel;
                    if on {
                        my = Some(lines.len());
                    }
                    hits.push((start + 1 + lines.len(), ci, seen));
                    lines.push(vec![bold(if on { Col::Warn } else { Col::Accent }, if on { " ▸ " } else { " ↗ " }), if on { bold(Col::Warn, r.text.clone()) } else { seg(r.col, r.text.clone()) }]);
                    seen += 1;
                } else {
                    // text that is not a link wraps, so the end of a long title or reply is never cut off
                    let room = tw.saturating_sub(5).max(8);
                    if r.text.is_empty() {
                        lines.push(vec![seg(r.col, " ")]);
                    }
                    // a drawn row (boxes, arrows) keeps its leading spaces and spacing; wrapping would pull its boxes out of line
                    if r.text.chars().any(|c| ('\u{2500}'..='\u{257f}').contains(&c)) {
                        lines.push(vec![seg(r.col, format!(" {}", r.text.chars().take(room).collect::<String>()))]);
                        continue;
                    }
                    for (i, part) in wrap_words(&r.text, room).iter().enumerate().filter(|_| !r.text.is_empty()) {
                        lines.push(vec![seg(r.col, format!("{}{}", if i == 0 { " " } else { "   " }, part))]);
                    }
                }
            }
            let bc = if my.is_some() { Col::Warn } else { Col::Dim };
            let ph = lines.len() + 2;
            if let Some(li) = my {
                sel_line = start + 1 + li;
            }
            tiles_raw.push((sct.title.clone(), ci, start, start + ph - 1));
            columns[ci].extend(App::panel(&sct.title, bc, lines, tw, ph));
        }
        let n = columns.iter().map(|c| c.len()).max().unwrap_or(0);
        let body_h = h.saturating_sub(1 + head_h);
        // the page keeps its place and scrolls only when the picked link comes within 3 rows of an edge
        let scroll = if self.pfree.get() { self.ptop.get().min(n.saturating_sub(body_h)) } else { super::follow_view(self.ptop.get(), sel_line, body_h, n) };
        self.ptop.set(scroll);
        *self.tiles.borrow_mut() = tiles_raw.into_iter().map(|(t, ci, a, b)| (t, ci, a.saturating_sub(scroll) + 3 + head_h, b.saturating_sub(scroll) + 3 + head_h)).collect();
        for i in scroll..n.min(scroll + body_h) {
            let mut line = vec![];
            for (ci, col) in columns.iter().enumerate() {
                match col.get(i) {
                    Some(l) => line.extend(l.iter().map(|s| Seg(s.0, s.1, s.2.clone()))),
                    None => line.push(seg(Col::Primary, " ".repeat(if ci + 1 == cols { w - tw * ci } else { tw }))),
                }
            }
            out.push(self.line(line, w, false));
        }
        // a link at panel line L is drawn at screen row L - scroll + 3: the header row, the crumb row, then one-based rows
        let hits = hits.into_iter().filter(|(l, _, _)| *l >= scroll && *l < scroll + body_h).map(|(l, ci, i)| (l - scroll + 3 + head_h, ci, i)).collect();
        (out, hits)
    }

    /// Scroll the view by `rows` (negative is up) without moving the picked link; the next link key brings the view back to the pick.
    pub(super) fn page_scroll(&mut self, rows: isize) {
        self.pfree.set(true);
        self.ptop.set(self.ptop.get().saturating_add_signed(rows));
    }

    /// The wheel scrolls the page three rows at a time and leaves the pick where it is.
    pub(super) fn page_wheel(&mut self, down: bool) -> bool {
        match self.pages.last().cloned() {
            // the chain map draws its own view around the focused box, so the wheel moves the focus there
            Some(p @ Page::ChainMap(_)) => {
                let last = self.page_links(&p).len().saturating_sub(1);
                self.psel = if down { (self.psel + 3).min(last) } else { self.psel.saturating_sub(3) };
            }
            Some(_) => self.page_scroll(if down { 3 } else { -3 }),
            None => {}
        }
        true
    }

    /// A click on a name in the crumb row goes back to that page; the first name, Health, leaves the pages.
    pub(super) fn crumb_click(&mut self, x: usize) -> bool {
        let names: Vec<String> = std::iter::once("Health".to_string()).chain(self.pages.iter().map(|p| p.name())).collect();
        let mut start = 1; // the row starts with one space; x counts from one
        for (i, n) in names.iter().enumerate() {
            let end = start + n.chars().count();
            if (start..=end).contains(&x) {
                if i < self.pages.len() {
                    self.pages.truncate(i);
                    self.psel = 0;
                }
                return true;
            }
            start = end + 3; // the separator " › "
        }
        true
    }

    /// A click on a link selects it; a second click on the selected link follows it.
    pub(super) fn page_click(&mut self, x: usize, y: usize) -> bool {
        let (w, h) = self.size;
        if let Some(Page::ChainMap(cid)) = self.pages.last().cloned() {
            return self.chain_click(cid, x, y);
        }
        let cols = page_cols(w, self.pages.last());
        let tw = w / cols;
        let ci =((x.saturating_sub(1)) / tw).min(cols - 1);
        let hits = self.page_compose(w, h.saturating_sub(2)).1;
        // a click anywhere on the LOG tile folds or unfolds it
        if let Some(Page::Task(id)) = self.pages.last().cloned() {
            let on = |name: &str| self.tiles.borrow().iter().any(|(t, c, a, b)| t == name && *c == ci && y >= *a && y <= *b);
            if on("LOG") {
                return self.follow(Target::Log(id));
            }
            // a click anywhere on the CONVERSATION tile opens the whole conversation in the scrollable view, at its bottom like a chat
            if on("CONVERSATION WITH THE ACTIVE SESSION") {
                let room = self.size.0.saturating_sub(6).max(20);
                // each message: a header with who and when, the text indented under it, a blank line before the next
                let log = tree::find(&self.tasks, id).map(|t| t.log_lines()).unwrap_or_default();
                let lines: Vec<String> = convo_entries(&log).iter().flat_map(|(reply, ts, mode, text)| {
                    let head = if *reply { format!("{mode} · {ts}") } else { format!("You · {ts} · {mode}") };
                    let mut v = vec![head];
                    v.extend(wrap_words(text, room.saturating_sub(2)).into_iter().map(|s| format!("  {s}")));
                    v.push(String::new());
                    v
                }).collect();
                let top = lines.len().saturating_sub(self.size.1.saturating_sub(3)); // the overlay shows size.1 - 3 lines
                self.overlay = Some(crate::edit::Overlay { title: format!("conversation of task {id}"), lines, top });
                return true;
            }
            // a click anywhere on the BRIEF tile opens the whole brief, wrapped, in the scrollable view the log uses
            if on("BRIEF") {
                let room = self.size.0.saturating_sub(6).max(20);
                let lines: Vec<String> = tree::find(&self.tasks, id).map(|t| md_rows(t.description(), usize::MAX)).unwrap_or_default().iter().flat_map(|r| wrap_words(&r.text, room)).collect();
                self.overlay = Some(crate::edit::Overlay { title: format!("brief of task {id}"), lines, top: 0 });
                return true;
            }
        }
        let hit = hits.into_iter().find(|(row, c, _)| *row == y && *c == ci).map(|x| x.2);
        let Some(idx) = hit else { return true };
        let Some(p) = self.pages.last().cloned() else { return true };
        let to = self.page_links(&p).get(idx).cloned();
        if self.psel == idx {
            if let Some(t) = &to {
                return self.follow(t.clone());
            }
        }
        self.psel = idx;
        true
    }

    /// Back one page. Coming back to a chain, the box you came from is focused, so the way up lands on where you were.
    pub(crate) fn leave_page(&mut self) {
        let left = self.pages.pop();
        self.psel = 0;
        if let (Some(Page::ChainMap(c) | Page::Task(c)), Some(Page::ChainMap(parent))) = (left, self.pages.last().cloned()) {
            if let Some(i) = self.chain_order(parent).iter().position(|x| *x == c) {
                self.psel = i;
            }
        }
    }

    pub(crate) fn open_page(&mut self, p: Page) {
        // the old chain pages (a task's chain built from after links, and the list of all of them) are not shown any more: their links open the chain map and the chain list
        let chain_of = if let Page::Chain(id) = &p { Some(*id) } else { None };
        let p = match p {
            Page::Chains => Page::ChainIndex,
            // the chain of a task is its subtasks; a task without subtasks shows its parent's chain, so you see where it sits
            Page::Chain(id) => match (tree::children(&self.tasks, id).is_empty(), tree::ancestors(&self.tasks, id).first().map(|a| a.id())) {
                (false, _) => Page::ChainMap(id),
                (true, Some(parent)) => Page::ChainMap(parent),
                (true, None) => return self.flash(false, format!("task {id} has no subtasks and no parent: give a task parent {id} to make a chain")),
            },
            p => p,
        };
        // the Schedule opened from a task starts on that task, so its bar is the one in view
        let from = match (&p, self.pages.last()) {
            (Page::Schedule, Some(Page::Task(id))) => Some(*id),
            _ => None,
        };
        self.pages.push(p);
        self.psel = from.and_then(|id| crate::planner::plan_dates(&self.tasks, &self.now).ok()?.iter().position(|s| s.id == id)).unwrap_or(0);
        // a task without subtasks opened its parent's chain: start on its own box
        if let (Some(id), Some(Page::ChainMap(c))) = (chain_of, self.pages.last().cloned()) {
            if let Some(i) = self.chain_order(c).iter().position(|x| *x == id) {
                self.psel = i;
            }
        }
        self.ptop.set(0);
        self.pfree.set(false);
    }

    /// D on any node (container or leaf): a discuss prompt, prefilled, that only proposes child tasks.
    pub(crate) fn discuss(&mut self, id: u32) {
        self.focus_item(id);
        self.mode = crate::launch::Mode::Discuss;
        self.open_editor(crate::launch::DISCUSS_QUESTION);
    }

    /// Build version `n` of the selected document with its kind's command, then open the built file with the config's pdf opener.
    pub(crate) fn build_view(&mut self, id: u32, n: usize, changes: bool) {
        let Some(file) = tree::find(&self.tasks, id).and_then(|t| Store::deliverables(t).ok()).and_then(|ds| ds.get(self.dsel).map(|d| d.value.clone())) else { return self.flash(false, "no deliverable selected") };
        match crate::changes::build(&self.root, &file, n, &self.cfg.kinds) {
            Ok(built) => {
                let pdf = built[usize::from(changes && built.len() > 1)].to_string_lossy().to_string();
                match self.cfg.opener(&pdf).map(String::from) {
                    Some(cmd) => {
                        let ok = std::process::Command::new("sh").arg("-c").arg(format!("{cmd} \"$AGENT_MONITOR_OPEN\"")).env("AGENT_MONITOR_OPEN", &pdf).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok();
                        self.flash(ok, if ok { format!("built and opened {pdf}") } else { "built, but the opener did not start".into() });
                    }
                    None => self.flash(true, format!("built {pdf}; add `open.pdf = command` to open it from here")),
                }
            }
            Err(e) => self.flash(false, e),
        }
    }

    /// For pasting into a session that already runs: agentmon never types into one.
    pub(crate) fn copy_context(&mut self, id: u32) {
        match self.context_text(id) {
            Some(t) if Self::copy(&t) => self.flash(true, format!("copied {} characters of context to the clipboard", t.chars().count())),
            Some(_) => self.flash(false, "no clipboard tool (wl-copy or xclip); hold Shift and drag to select text instead"),
            None => self.flash(false, "no context for this node"),
        }
    }

    pub(super) fn follow(&mut self, to: Target) -> bool {
        match to {
            Target::Go(p) => self.open_page(p),
            Target::Back => self.leave_page(),
            Target::View(v) => {
                self.pages.clear();
                self.view = v;
            }
            Target::Search => {
                self.pages.clear();
                self.view = View::Tasks;
                self.input = Input::Search(String::new());
            }
            Target::Cmd => {
                self.pages.clear();
                self.input = Input::Text(TextIn::new(TextKind::Cmd));
            }
            Target::Help => self.input = Input::Help,
            Target::Ask(id) => {
                self.focus_item(id);
                self.open_editor("");
            }
            Target::Discuss(id) => self.discuss(id),
            Target::CopyContext(id) => self.copy_context(id),
            Target::Build(id, n, changes) => self.build_view(id, n, changes),
            Target::Menu(m) => self.input = Input::Menu(m),
            Target::Store(root) => {
                self.flash(true, format!("opening {}", root.display()));
                self.switch_to = Some(root);
            }
            Target::Accept(id) => {
                let tags: Vec<&str> = tree::find(&self.tasks, id).map(|x| x.tags().into_iter().filter(|g| *g != "proposed").collect()).unwrap_or_default();
                self.exec(&["update", &id.to_string(), "tags", &tags.join(",")]);
            }
            Target::Arm(id) => self.arm_request(id),
            Target::Disarm(id) => self.disarm(id),
            Target::Focus(id) => {
                self.pages.clear();
                self.view = View::Tasks;
                self.focus_item(id);
            }
            // one block open at a time: opening another closes the first, opening the open one closes it
            Target::Fold(id, i) => {
                self.dsel = i;
                self.del_open = if self.del_open == Some((id, i)) { None } else { Some((id, i)) };
            }
            Target::OpenAt(id, i) => {
                self.dsel = i;
                self.open(id);
            }
            Target::ApproveAt(id, i) => {
                self.dsel = i;
                self.approve_request(id);
            }
            Target::Log(id) => {
                let room = self.size.0.saturating_sub(6).max(20);
                let lines: Vec<String> = tree::find(&self.tasks, id).map(|t| t.log_lines()).unwrap_or_default().iter().flat_map(|l| wrap_words(l.trim_start_matches("- "), room)).collect();
                self.overlay = Some(crate::edit::Overlay { title: format!("log of task {id}"), lines, top: 0 });
            }
            Target::Renew(id) => self.renew_request(id),
        }
        true
    }

    /// Keys while a page is open: j and k move between links, Enter follows one, Esc goes back, g plus a letter jumps.
    pub(super) fn page_key(&mut self, k: Key) -> bool {
        let Some(p) = self.pages.last().cloned() else { return true };
        if let (Page::ChainMap(cid), Key::Left | Key::Right | Key::Up | Key::Down | Key::Char('h' | 'j' | 'k' | 'l')) = (&p, &k) {
            self.chain_move(*cid, k); // before page_links: a held arrow must not pay for a second layout
            return true;
        }
        let links = self.page_links(&p);
        let page = self.size.1.saturating_sub(4).max(2) as isize;
        // a link key hands the view back to the pick; the scroll keys leave the pick alone
        if !matches!(k, Key::PageDown | Key::PageUp | Key::Char('\u{6}' | '\u{2}' | '\u{4}' | '\u{15}')) {
            self.pfree.set(false);
        }
        match k {
            Key::PageDown | Key::Char('\u{6}') => self.page_scroll(page),
            Key::PageUp | Key::Char('\u{2}') => self.page_scroll(-page),
            Key::Char('\u{4}') => self.page_scroll(page / 2),
            Key::Char('\u{15}') => self.page_scroll(-(page / 2)),
            Key::Esc => self.leave_page(),
            // u on a chain: up to the chain of its parent, with this task's box focused
            Key::Char('u') if matches!(p, Page::ChainMap(_)) => {
                if let Page::ChainMap(cid) = p {
                    match tree::ancestors(&self.tasks, cid).first().map(|a| a.id()) {
                        None => self.flash(false, "this is the top of the tree: no parent chain"),
                        Some(par) => {
                            if self.pages.len() >= 2 && self.pages[self.pages.len() - 2] == Page::ChainMap(par) {
                                self.leave_page();
                            } else {
                                self.pages.pop();
                                self.pages.push(Page::ChainMap(par));
                                self.psel = self.chain_order(par).iter().position(|x| *x == cid).unwrap_or(0);
                            }
                        }
                    }
                }
            }
            // o on a chain: the detail page of the chain's own task (the parent of every box); O: the focused box's task, even when it is a chain itself
            Key::Char('o') | Key::Char('O') if matches!(p, Page::ChainMap(_)) => {
                if let Page::ChainMap(cid) = p {
                    let id = if k == Key::Char('o') { Some(cid) } else { self.chain_order(cid).get(self.psel).copied() };
                    if let Some(id) = id {
                        return self.follow(Target::Go(Page::Task(id)));
                    }
                }
            }
            Key::Char('j') | Key::Down | Key::Tab => self.psel = (self.psel + 1).min(links.len().saturating_sub(1)),
            Key::Char('k') | Key::Up | Key::BackTab => self.psel = self.psel.saturating_sub(1),
            Key::Enter => {
                if let Some(to) = links.get(self.psel.min(links.len().saturating_sub(1))).cloned() {
                    return self.follow(to);
                }
            }
            Key::Char('q') => return false,
            Key::Char('?') => self.input = Input::Help,
            Key::Char('/') => return self.follow(Target::Search),
            Key::Char(';') => return self.follow(Target::Cmd),
            Key::Char('1') => return self.follow(Target::View(View::Health)),
            Key::Char('2') | Key::Char('t') => return self.follow(Target::View(View::Tasks)),
            Key::Char('n') => return self.follow(Target::View(View::Now)),
            Key::Char('g') => self.chord = true,
            _ => {}
        }
        true
    }

    /// Every store the config lists, read again at most every two seconds; the open one comes from the loaded tasks.
    pub(super) fn store_summaries(&self) -> Vec<StoreSummary> {
        if let Some((at, cached)) = &*self.stores_cache.borrow() {
            if at.elapsed() < std::time::Duration::from_secs(2) {
                return cached.clone();
            }
        }
        let known = crate::stores::list(&crate::stores::home(&self.root));
        let summaries: Vec<StoreSummary> = known
            .iter()
            .map(|s| {
                let current = s.root == self.root;
                let loaded = if current { Ok(self.tasks.clone()) } else { Store::open(&s.root).load_all() };
                let mut sum = StoreSummary { name: s.name.clone(), root: s.root.clone(), current, total: 0, counts: vec![], waiting: vec![], error: None };
                match loaded {
                    Ok(tasks) => {
                        sum.total = tasks.len();
                        sum.counts = crate::status::ALL.iter().map(|st| (*st, tasks.iter().filter(|t| t.status().ok() == Some(*st)).count())).filter(|c| c.1 > 0).collect();
                        let waits = |t: &&Task| matches!(t.status(), Ok(Status::Review | Status::Handover));
                        sum.waiting = tasks.iter().filter(waits).take(3).map(|t| (t.id(), t.title().to_string())).collect();
                    }
                    Err(e) => sum.error = Some(e),
                }
                sum
            })
            .collect();
        *self.stores_cache.borrow_mut() = Some((std::time::Instant::now(), summaries.clone()));
        summaries
    }

    /// g plus a letter: s sessions, h hosts, e event log, d schedule, c config, p provenance, a proposed, o other stores, w a menu to switch store, i the selected indicator, k the selected task. Outside the chord, `(` and `)` switch to the previous or next store.
    pub(super) fn chord_key(&mut self, k: Key) -> bool {
        if k == Key::Char('w') {
            self.input = Input::Menu(Menu::Stores);
            return true;
        }
        let page = match k {
            Key::Char('s') => Some(Page::SessionsList),
            Key::Char('h') => Some(Page::HostsList),
            Key::Char('e') => Some(Page::EventLog),
            Key::Char('d') => Some(Page::Schedule),
            Key::Char('c') => Some(Page::Config),
            Key::Char('p') => Some(Page::Provenance),
            Key::Char('r') => Some(Page::Chains),
            Key::Char('m') => Some(Page::ChainIndex),
            Key::Char('a') => Some(Page::Proposed),
            Key::Char('o') => Some(Page::Stores),
            Key::Char('i') => health::tiles(&self.events, &self.tasks, &health::quota_windows(&self.cfg.usage), &self.now).get(self.hsel).map(|t| Page::Indicator(t.name.into())),
            Key::Char('k') => self.current_task().map(Page::Task),
            _ => None,
        };
        match page {
            Some(p) => self.open_page(p),
            None => self.flash(false, "g then s sessions, h hosts, e events, d schedule, r chains, m chain map, c config, p provenance, a proposed, o other stores, w switch store, i indicator, k task"),
        }
        true
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_words;

    #[test]
    fn lines_break_at_spaces_and_only_a_too_long_word_is_cut() {
        assert_eq!(wrap_words("alpha beta gamma delta", 11), vec!["alpha beta", "gamma delta"]);
        assert_eq!(wrap_words("abcdefghijkl x", 5), vec!["abcde", "fghij", "kl x"]);
        assert_eq!(wrap_words("", 5), vec![""]);
        assert!(wrap_words("the help line says so", 9).iter().all(|l| l.chars().count() <= 9 && !l.starts_with(' ')));
    }
}
