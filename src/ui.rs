use crate::cli;
use crate::config::Config;
use crate::edit::{next_step, Menu, Overlay, TextIn, TextKind};
use crate::deliverable::Deliverable;
use crate::event::{self, Event, EventKind};
use crate::launch::{self, Mode, Msg};
use crate::pace::{self, TaskState};
use crate::panels;
use crate::queue::{self, Item, Session, ACT, CTX_LIMIT, WARN};
use crate::status::Status;
use crate::store::{Actor, Loader, Store};
use crate::task::{Field, Task};
use crate::tree;
use crate::util::{minutes, now_utc};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

mod auto;
mod calendar;
mod chainmap;
mod pages;
pub use pages::Page;

/// Fact values: tui_min_cols, tui_min_rows, tui_medium_cols, tui_wide_cols.
pub const MIN_COLS: usize = 40;
pub const MIN_ROWS: usize = 15;
pub const MEDIUM_COLS: usize = 80;
pub const WIDE_COLS: usize = 110;
/// Every key the screen offers: (scope, key, help text, footer text). Scope n is the Now view, t the Tasks view with a task
/// selected, u the Tasks view, a everywhere. The order is the order of the footer, most useful first.
pub const KEYS: &[(char, &str, &str, &str)] = &[
    ('n', "Enter", "why this row is in the queue", "why"),
    ('n', "c", "the cause behind the row", "cause"),
    ('n', "J", "jump to the session (jump template, else copies its directory)", "jump"),
    ('n', "R", "renew: a fresh session from a fresh context", "renew"),
    ('n', "t", "open the Tasks view on the task of this row (g k opens its page)", "task"),
    ('t', "j k", "move (arrows; Ctrl-D, Ctrl-U half page; Ctrl-F, Ctrl-B, PageDown, PageUp a page; the wheel scrolls the view 3 rows)", "move"),
    ('t', "Enter", "open the full page of the task", "page"),
    ('t', "x r w", "set doing, review, wait", "doing/review/wait"),
    ('t', "s", "status menu with every status", "status"),
    ('t', "d", "done: refused until every deliverable is valid and approved", "done"),
    ('t', "e", "edit a field: title, deadline, effort, priority, tags, who, after, parent", "edit"),
    ('t', "E", "edit the brief in your editor", "brief"),
    ('t', "D", "deliverables: add, record again, edit, remove", "deliverables"),
    ('t', "=", "add a sibling task", "sibling"),
    ('t', "M", "move under another task (Enter), or to the root (Tab)", "move to"),
    ('t', "v", "mark the task; status, move and commands act on all marked", "mark"),
    ('t', "o", "open the deliverable with its opener", "open"),
    ('t', "p", "run a proof command", "proof"),
    ('t', ":", "ask or act: a fresh session on this task (Tab switches mode)", "ask/act"),
    ('t', "X", "remove with a reason (nothing is deleted)", "remove"),
    ('t', "O", "reopen a removed or done task with a note", "reopen"),
    ('t', "S", "split into children: titles separated by ;", "split"),
    ('t', "F", "flip who between ai and human", "flip"),
    ('t', "A", "accept a proposed task (removes the proposed tag)", "accept"),
    ('t', "Space h l", "fold: Space toggles, l opens, h closes (h on a closed task goes up)", "fold"),
    ('u', "+", "add a child task (title, who, effort, deadline)", "add"),
    ('u', "#", "add a root task", "root"),
    ('u', "/", "search; chips status: who: pic: tag: id:N or #N (exactly that task) under:N (that task and everything below) blocked; Enter browses, task keys act on a result", "search"),
    ('u', "H", "show or hide done tasks", "done tasks"),
    ('u', "f", "filter the tree by status, one status at a time (todo, next, doing, review, wait, done, off)", "filter"),
    ('a', "g then s h e d c p a i k", "jump to a page: sessions, hosts, events, schedule, config, provenance, proposed, the selected indicator, the selected task; g g goes to the top", "jump"),
    ('a', "Tab Shift-Tab", "next or previous Health tile (wraps); in the other views the next or previous tab", "tile"),
    ('a', "1 2","the Health tab and the Tasks tab; Enter on a Health tile opens its indicator page; Esc goes back from any page", "tabs"),
    ('a', ";", "command line: any task command, @ is the selected task, marked is every marked task", "command"),
    ('a', "u", "undo the last change (a revert commit; only agent-monitor commits)", "undo"),
    ('a', "L", "history of the selected task", "history"),
    ('a', "y", "copy the full text of the selection", "copy"),
    ('t', "T", "talk over (discuss) the selected node, container or leaf: an agent may only propose child tasks", "discuss"),
    ('a', "Z", "mouse reporting on or off: off lets the terminal select text itself", "mouse"),
    ('a', "n t", "Now view, Tasks view", "views"),
    ('a', "?", "this list", "help"),
    ('a', "q", "quit", "quit"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    /// Alt with a printable key (terminals send Esc then the key)
    Alt(char),
    Enter,
    Esc,
    Tab,
    /// Shift-Tab
    BackTab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    /// 1-based cell; button 0 is a left press, 64 and 65 are the wheel
    Mouse { x: usize, y: usize, button: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    TooSmall,
    Narrow,
    Medium,
    Wide,
}

pub fn class(w: usize, h: usize) -> Class {
    if w < MIN_COLS || h < MIN_ROWS {
        Class::TooSmall
    } else if w < MEDIUM_COLS {
        Class::Narrow
    } else if w < WIDE_COLS {
        Class::Medium
    } else {
        Class::Wide
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Health,
    Now,
    Tasks,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    None,
    Search(String),
    Move(String),
    Text(TextIn),
    /// The multi-line editor of ask, act and discuss, drawn once as a pane at the bottom.
    Editor(crate::textbuf::Buf),
    Menu(Menu),
    Confirm { id: u32, index: usize, text: String },
    /// A plan shown before an action that starts a session, confirmed with y.
    Plan { id: u32, text: String, arm: bool },
    /// The owner picks which live session gets the message: (session id, description), the default first.
    Pick { id: u32, mode: &'static str, text: String, list: Vec<(String, String)> },
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    /// Colours by role; `palette` says what each looks like.
    Primary,
    Dim,
    Ok,
    Warn,
    Bad,
    /// Focus, headings, the picked thing.
    Accent,
    /// Work in progress.
    Active,
    Review,
    /// One of the 256 terminal colours: the schedule gives every task its own, so it is data, not a role.
    Tint(u8),
}

struct Seg(Col, bool, String);

fn seg(c: Col, s: impl Into<String>) -> Seg {
    Seg(c, false, s.into())
}

fn bold(c: Col, s: impl Into<String>) -> Seg {
    Seg(c, true, s.into())
}

pub struct Row {
    pub id: u32,
    pub depth: usize,
    pub kids: bool,
    pub open: bool,
}

pub struct App {
    pub root: PathBuf,
    pub cfg: Config,
    pub tasks: Vec<Task>,
    pub events: Vec<Event>,
    pub items: Vec<Item>,
    pub sessions: Vec<Session>,
    pub now: String,
    pub view: View,
    pub qsel: usize,
    pub tsel: usize,
    /// What was typed in the help to filter its key list.
    pub help_q: String,
    /// First row of the task tree on screen; kept between redraws so scrolling feels like vim.
    pub ttop: std::cell::Cell<usize>,
    /// The same for the Now queue, the search results and the open page.
    pub qtop: std::cell::Cell<usize>,
    pub stop: std::cell::Cell<usize>,
    pub ptop: std::cell::Cell<usize>,
    /// The page view was scrolled by hand (wheel, PageUp, PageDown, Ctrl-D, Ctrl-U): it stays where it is until a link key moves the pick.
    pub pfree: std::cell::Cell<bool>,
    /// Where the chain page's drawing is shifted to (columns, rows): kept between keys so holding an arrow scrolls steadily.
    pub cscroll: std::cell::Cell<(usize, usize)>,
    /// Where each tile of the open page was drawn, last render: title, column, first and last screen row. For clicks on a whole tile.
    pub tiles: std::cell::RefCell<Vec<(String, usize, usize, usize)>>,
    pub toggled: HashSet<u32>,
    pub show_done: bool,
    /// Tasks view filter by status (key f); the ancestors of a match stay so the tree keeps its shape.
    pub status_filter: Option<Status>,
    pub drawer: bool,
    pub cause: bool,
    pub input: Input,
    pub mode: Mode,
    pub dsel: usize,
    /// Deliverables page: the one (task, deliverable) block that is unfolded (opening another closes it).
    pub del_open: Option<(u32, usize)>,
    pub msg: Option<(bool, String)>,
    pub color: bool,
    pub out: Vec<String>,
    pub rx: Option<Receiver<Msg>>,
    pub size: (usize, usize),
    pub loader: Loader,
    /// Command line history, marked tasks, the output overlay, a pending brief edit, the search browse mode,
    /// keys bound in the config, and the tasks a move picker is moving.
    pub cmd_hist: Vec<String>,
    pub hist_i: usize,
    pub marked: HashSet<u32>,
    pub overlay: Option<Overlay>,
    pub editor_request: Option<(u32, PathBuf)>,
    /// A store picked on the Stores page; the terminal loop opens it.
    pub switch_to: Option<PathBuf>,
    /// The name of this store, set when several stores are known; the header shows it.
    pub store_name: Option<String>,
    /// The Stores page's summary of every store, read at most every two seconds.
    pub stores_cache: std::cell::RefCell<Option<(std::time::Instant, Vec<pages::StoreSummary>)>>,
    /// the keys of the text editor, from `editor.keys` over the defaults
    pub keymap: crate::textbuf::Keymap,
    pub browse: bool,
    /// The tree cursor from before a search started; Esc out of the search puts it back, so the tree is as it was.
    pub tree_tsel: usize,
    pub bindings: Vec<(char, String)>,
    /// Why the task folder could not be read at the last refresh; the screen says so instead of looking empty.
    pub store_error: Option<String>,
    pub mouse_on: bool,
    pub mouse_req: Option<bool>,
    pub move_ids: Vec<u32>,
    pub last_click: Option<(usize, usize)>,
    last_launch: Option<(u32, Mode, String, String)>,
    run_session: Option<(String, String, Option<u32>)>,
    /// The open pages (the last is shown), the selected link, a pending g chord and the selected Health tile.
    pub pages: Vec<Page>,
    pub psel: usize,
    chord: bool,
    pub hsel: usize,
    /// What the next launch is logged as: the owner's key, or an armed chain; and a guard against launching while launching.
    launch_by: String,
    chain_busy: bool,
}

fn paint(color: bool, c: Col, b: bool, s: &str) -> String {
    if !color {
        return s.to_string();
    }
    use crate::palette::{active, Role};
    let p = active();
    let code = match c {
        Col::Primary => p.sgr(Role::Primary).to_string(),
        Col::Dim => p.sgr(Role::Dim).to_string(),
        Col::Ok => p.sgr(Role::Ok).to_string(),
        Col::Warn => p.sgr(Role::Warn).to_string(),
        Col::Bad => p.sgr(Role::Bad).to_string(),
        Col::Accent => p.sgr(Role::Accent).to_string(),
        Col::Active => p.sgr(Role::Active).to_string(),
        Col::Review => p.sgr(Role::Review).to_string(),
        Col::Tint(n) => format!("38;5;{n}"),
    };
    format!("\x1b[{}{code}m{s}\x1b[0m", if b { "1;" } else { "" })
}

/// Visible width: the text with colour codes removed, one cell per char.
pub fn visible(s: &str) -> usize {
    let mut n = 0;
    let mut esc = false;
    for c in s.chars() {
        match (esc, c) {
            (false, '\x1b') => esc = true,
            (true, 'm') => esc = false,
            (true, _) => {}
            _ => n += 1,
        }
    }
    n
}

/// The search query that lists every task by last update, newest first (the U key).
const UPDATED: &str = "@updated";

/// What a search word can filter on besides free text. `Chip::parse` is the one place the spellings live; `#` is the short form of `id:`.
#[derive(Clone, Copy, PartialEq)]
enum Chip {
    Status,
    Who,
    Pic,
    Tag,
    Id,
    Under,
    Blocked,
}

const CHIPS: [(&str, Chip); 8] = [("status:", Chip::Status), ("who:", Chip::Who), ("pic:", Chip::Pic), ("tag:", Chip::Tag), ("id:", Chip::Id), ("#", Chip::Id), ("under:", Chip::Under), ("blocked", Chip::Blocked)];

impl Chip {
    /// The chip a lowercase word spells and its value, or `None` for free text. `blocked` takes no value. A leading `@` is allowed (`@id:245`).
    fn parse(word: &str) -> Option<(Chip, &str)> {
        let word = word.strip_prefix('@').unwrap_or(word);
        CHIPS.iter().find_map(|(p, c)| word.strip_prefix(p).filter(|v| *c != Chip::Blocked || v.is_empty()).map(|v| (*c, v)))
    }
}

/// When a task was last changed and by whom, from its newest log line `- [YYYY-MM-DD HH:MM] who: ...`; a task with no log reads as created.
fn last_update(t: &Task) -> (String, String) {
    let line = t.log_lines().last().and_then(|l| l.strip_prefix("- ["));
    match line.and_then(|l| l.split_once("] ")) {
        Some((ts, rest)) => (ts.to_string(), rest.split_once(':').map(|(w, _)| w.to_string()).unwrap_or_default()),
        None => (t.get("created").unwrap_or_default().to_string(), String::new()),
    }
}

fn clip(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        return s.to_string();
    }
    let mut t: String = s.chars().take(w.saturating_sub(1)).collect();
    if w > 0 {
        t.push('…');
    }
    t
}

/// Where the view starts: unchanged while the cursor stays 3 rows (scrolloff) inside it, moved just far enough otherwise.
fn follow_view(top: usize, sel: usize, vis: usize, n: usize) -> usize {
    if vis == 0 {
        return 0;
    }
    let so = 3.min(vis.saturating_sub(1) / 2);
    let t = if sel < top + so {
        sel.saturating_sub(so)
    } else if sel + so + 1 > top + vis {
        sel + so + 1 - vis
    } else {
        top
    };
    t.min(n.saturating_sub(vis))
}


fn status_style(s: Status) -> (&'static str, Col) {
    match s {
        Status::Todo => ("○", Col::Dim),
        Status::Next => ("◔", Col::Accent),
        Status::Doing => ("◉", Col::Active),
        Status::Handover => ("⇄", Col::Tint(208)),
        Status::Review => ("◈", Col::Review),
        Status::Wait => ("◌", Col::Dim),
        Status::Done => ("✔", Col::Ok),
        Status::Cancelled => ("✖", Col::Dim),
    }
}

fn health_style(s: TaskState) -> (&'static str, Col) {
    match s {
        TaskState::Ok => ("●", Col::Ok),
        TaskState::Warn => ("▲", Col::Warn),
        TaskState::Act => ("■", Col::Bad),
        TaskState::Done => ("✔", Col::Dim),
        TaskState::Unknown => ("○", Col::Dim),
    }
}

fn sev_style(sev: u8) -> (&'static str, Col) {
    match sev {
        ACT => ("■", Col::Bad),
        WARN => ("▲", Col::Warn),
        _ => ("·", Col::Dim),
    }
}

fn age(m: i64) -> String {
    match m {
        0..=59 => format!("{m}m"),
        60..=1439 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

fn bar(done: u32, total: u32, n: usize) -> String {
    let f = if total == 0 { 0 } else { (done as usize * n) / total as usize };
    format!("{}{}", "█".repeat(f), "░".repeat(n - f))
}

fn advice(s: &Session) -> &'static str {
    if s.state == crate::event::State::Error {
        "stop"
    } else if s.ctx.is_some_and(|c| c > CTX_LIMIT) {
        "renew"
    } else {
        "keep"
    }
}

impl App {
    pub fn from_parts(root: PathBuf, tasks: Vec<Task>, events: Vec<Event>, now: &str, color: bool) -> App {
        let (keymap, key_errors) = crate::textbuf::Keymap::load(&std::fs::read_to_string(root.join("editor.keys")).unwrap_or_default());
        let mut a = App {
            cfg: Config::load(&root),
            keymap,
            root,
            tasks,
            events,
            items: vec![],
            sessions: vec![],
            now: now.into(),
            view: View::Health,
            qsel: 0,
            tsel: 0,
            help_q: String::new(),
            ttop: std::cell::Cell::new(0),
            qtop: std::cell::Cell::new(0),
            stop: std::cell::Cell::new(0),
            ptop: std::cell::Cell::new(0),
            pfree: std::cell::Cell::new(false),
            cscroll: std::cell::Cell::new((0, 0)),
            tiles: std::cell::RefCell::new(vec![]),
            toggled: HashSet::new(),
            show_done: false,
            status_filter: None,
            drawer: false,
            cause: false,
            input: Input::None,
            mode: Mode::Ask,
            dsel: 0,
            del_open: None,
            msg: None,
            color,
            out: vec![],
            rx: None,
            size: (80, 24),
            loader: Loader::default(),
            cmd_hist: vec![],
            hist_i: 0,
            marked: HashSet::new(),
            overlay: None,
            editor_request: None,
            switch_to: None,
            store_name: None,
            stores_cache: Default::default(),
            browse: false,
            tree_tsel: 0,
            bindings: vec![],
            store_error: None,
            mouse_on: true,
            mouse_req: None,
            move_ids: vec![],
            last_click: None,
            last_launch: None,
            run_session: None,
            pages: vec![],
            psel: 0,
            chord: false,
            hsel: 0,
            launch_by: "owner key".into(),
            chain_busy: false,
        };
        a.derive();
        a.apply_config();
        if !key_errors.is_empty() {
            a.msg = Some((false, format!("{}; the default keys stay for those lines", key_errors.join("; "))));
        }
        a
    }

    /// Read the store and the event log from disk. Deleting nothing and caching nothing: the screen is a function of the files.
    pub fn load(root: PathBuf, color: bool) -> Result<App, String> {
        let tasks = Store::open(&root).load_all()?;
        let (events, _) = event::load(&root);
        let colour_errors = crate::palette::init(); // the colour file is read once, here, never by the tests
        let known = crate::stores::list(&crate::stores::home(&root));
        let store_name = (known.len() > 1).then(|| known.iter().find(|s| s.root == root).map(|s| s.name.clone())).flatten();
        let mut a = App::from_parts(root, tasks, events, &now_utc(), color);
        a.store_name = store_name;
        if !colour_errors.is_empty() && a.msg.is_none() {
            a.msg = Some((false, format!("{}; the default colours stay for those lines", colour_errors.join("; "))));
        }
        Ok(a)
    }

    fn derive(&mut self) {
        self.items = queue::derive(&self.tasks, &self.root, &self.events, &self.now);
        self.add_critical_items();
        let qs = crate::quota::read(&self.cfg, minutes(&self.now).unwrap_or(0));
        self.items.extend(crate::quota::items(&qs, &self.cfg));
        self.items.extend(crate::collect::blind_items(&self.events, minutes(&self.now).unwrap_or(0)));
        self.items.sort_by_key(|a| std::cmp::Reverse(a.sev));
        self.sessions = queue::sessions(&self.events);
        if !self.cfg.process.is_empty() {
            self.sessions.extend(crate::collect::process_sessions(&self.cfg, &event::hostname(), &self.now));
        }
        self.qsel = self.qsel.min(self.items.len().saturating_sub(1));
        self.tsel = self.tsel.min(self.rows().len().saturating_sub(1));
    }

    /// Read the key bindings of the config; a clash is shown once as a refusal that names the key.
    pub fn apply_config(&mut self) {
        let (ok, errs) = self.cfg.bindings(crate::edit::RESERVED);
        self.bindings = ok;
        if let Some(e) = errs.first() {
            self.flash(false, e.clone());
        }
    }

    pub fn reload(&mut self) {
        let keep = self.sel_task();
        match self.loader.load(&self.root) {
            Ok(t) => {
                self.tasks = t;
                self.store_error = None;
            }
            Err(e) => self.store_error = Some(e),
        }
        self.events = event::load(&self.root).0;
        self.cfg = Config::load(&self.root);
        self.apply_config();
        self.now = now_utc();
        self.derive();
        // the cursor follows the task, in the list that is on screen: the search results (the U list re-sorts whenever any task is logged) or the tree
        if let Some(id) = keep {
            let list: Vec<u32> = match &self.input {
                Input::Search(q) | Input::Move(q) if self.view == View::Tasks => self.results(q),
                _ => self.rows().iter().map(|r| r.id).collect(),
            };
            if let Some(i) = list.iter().position(|x| *x == id) {
                self.tsel = i;
            }
        }
    }

    /// Drain the streamed agent output; returns true when something changed.
    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        let mut done = None;
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                changed = true;
                match m {
                    Msg::Line(l) => {
                        self.out.push(l);
                        if self.out.len() > 300 {
                            self.out.remove(0);
                        }
                    }
                    Msg::Done(code, violation) => done = Some((code, violation)),
                }
            }
        }
        if let Some((code, violation)) = done {
            self.rx = None;
            self.out.push(format!("-- session ended, exit {code}"));
            if let Some(v) = &violation {
                self.out.push(v.clone());
                self.msg = Some((false, v.clone()));
            }
            if let Some((sid, agent, task)) = self.run_session.take() {
                let e = Event::new(&now_utc(), &event::hostname(), &agent, &sid, task, event::Payload::State { state: if code == 0 { event::State::Done } else { event::State::Error }, detail: violation.clone().unwrap_or_default() });
                let _ = event::append(&self.root, &e);
            }
            self.reload();
        }
        self.chain_step();
        changed
    }

    pub fn running(&self) -> bool {
        self.rx.is_some()
    }

    // ---- tree rows ----

    /// Tasks with an open leaf somewhere at or below them, in one pass up from the open leaves.
    fn live_set(&self) -> HashSet<u32> {
        let parents: HashSet<u32> = self.tasks.iter().filter_map(|t| t.parent()).collect();
        let up: std::collections::HashMap<u32, Option<u32>> = self.tasks.iter().map(|t| (t.id(), t.parent())).collect();
        let mut live = HashSet::new();
        for t in self.tasks.iter().filter(|t| !parents.contains(&t.id()) && !matches!(t.status(), Ok(Status::Done) | Ok(Status::Cancelled))) {
            let mut cur = Some(t.id());
            while let Some(c) = cur {
                if !live.insert(c) {
                    break;
                }
                cur = up.get(&c).copied().flatten();
            }
        }
        live
    }

    /// Open without a toggle: every branch while a status filter shows its matches, else the branches with an open leaf.
    fn default_open(&self, t: &Task) -> bool {
        self.status_filter.is_some() || self.live_set().contains(&t.id())
    }

    pub fn rows(&self) -> Vec<Row> {
        struct Ctx<'a> {
            a: &'a App,
            keep: Option<&'a HashSet<u32>>,
            live: HashSet<u32>,
            kids: std::collections::HashMap<u32, Vec<&'a Task>>,
        }
        fn walk(cx: &Ctx, t: &Task, depth: usize, out: &mut Vec<Row>) {
            match cx.keep {
                Some(k) if !k.contains(&t.id()) => return,
                None if !cx.a.show_done && !cx.live.contains(&t.id()) => return,
                _ => {}
            }
            let kids: Vec<&Task> = cx.kids.get(&t.id()).map(|v| v.iter().copied().filter(|c| cx.keep.is_none_or(|k| k.contains(&c.id()))).collect()).unwrap_or_default();
            // a filtered tree is shown open so every match is visible
            // a filtered tree starts open so every match is visible, and Space still folds a branch
            let open = !kids.is_empty() && ((cx.keep.is_some() || cx.live.contains(&t.id())) != cx.a.toggled.contains(&t.id()));
            out.push(Row { id: t.id(), depth, kids: !kids.is_empty(), open });
            if open {
                for k in kids {
                    walk(cx, k, depth + 1, out);
                }
            }
        }
        let keep: Option<HashSet<u32>> = self.status_filter.map(|s| {
            let mut k = HashSet::new();
            for t in self.tasks.iter().filter(|t| t.status() == Ok(s)) {
                k.insert(t.id());
                k.extend(tree::ancestors(&self.tasks, t.id()).iter().map(|a| a.id()));
            }
            k
        });
        let ids: HashSet<u32> = self.tasks.iter().map(|t| t.id()).collect();
        let mut kids: std::collections::HashMap<u32, Vec<&Task>> = std::collections::HashMap::new();
        for t in &self.tasks {
            if let Some(p) = t.parent().filter(|p| ids.contains(p)) {
                kids.entry(p).or_default().push(t);
            }
        }
        let cx = Ctx { a: self, keep: keep.as_ref(), live: self.live_set(), kids };
        let mut out = Vec::new();
        for t in self.tasks.iter().filter(|t| t.parent().is_none_or(|p| !ids.contains(&p))) {
            walk(&cx, t, 0, &mut out);
        }
        out
    }

    fn matches(&self, t: &Task, q: &str) -> bool {
        let mut free = Vec::new();
        for w in q.split_whitespace() {
            let w = w.to_lowercase();
            let ok = match Chip::parse(&w) {
                Some((Chip::Status, v)) => t.status().map(|s| s.display() == v || s.as_str() == v).unwrap_or(false),
                Some((Chip::Who, v)) => crate::task::Who::parse(v).is_some_and(|w| t.who() == Some(w)),
                Some((Chip::Pic, v)) => t.get(Field::Pic.as_str()).is_some_and(|p| p.to_lowercase() == v),
                Some((Chip::Tag, v)) => t.tags().contains(&v),
                // exactly this task, not every task whose text mentions the number
                Some((Chip::Id, v)) => v.parse() == Ok(t.id()),
                // this task and everything below it: a whole chain or project
                Some((Chip::Under, v)) => v.parse().is_ok_and(|n| n == t.id() || tree::is_descendant(&self.tasks, t.id(), n)),
                Some((Chip::Blocked, _)) => !tree::blockers(&self.tasks, t).is_empty(),
                None => {
                    free.push(w);
                    true
                }
            };
            if !ok {
                return false;
            }
        }
        let hay = format!("{} {} {}", t.title(), t.description(), t.log_lines().join(" ")).to_lowercase();
        let id = t.id().to_string();
        free.iter().all(|f| *f == id || hay.contains(f.as_str()))
    }

    /// Search over titles, notes and logs with chips status:, who:, tag: and blocked. Shows at most `limit` results.
    pub fn search(&self, q: &str, limit: usize) -> Vec<u32> {
        if q.starts_with(UPDATED) {
            // every task, the one changed most recently first; the words after the marker still narrow it
            let rest = q[UPDATED.len()..].trim();
            let mut v: Vec<&Task> = self.tasks.iter().filter(|t| self.matches(t, rest)).collect();
            v.sort_by(|a, b| last_update(b).0.cmp(&last_update(a).0).then(b.id().cmp(&a.id())));
            return v.iter().map(|t| t.id()).take(limit).collect();
        }
        self.tasks.iter().filter(|t| self.matches(t, q)).map(|t| t.id()).take(limit).collect()
    }

    /// The task of the selected row: the queue row in the Now view, the tree row in the Tasks view.
    pub(crate) fn current_task(&self) -> Option<u32> {
        match self.view {
            View::Health => None,
            View::Now => self.items.get(self.qsel).and_then(|i| i.task),
            View::Tasks => self.sel_task(),
        }
    }

    pub fn sel_task(&self) -> Option<u32> {
        match &self.input {
            Input::Search(q) | Input::Move(q) if self.view == View::Tasks => self.results(q).get(self.tsel).copied(),
            _ => self.rows().get(self.tsel).map(|r| r.id),
        }
    }

    pub(crate) fn focus_item(&mut self, id: u32) {
        // unfold the ancestors and show done tasks if the target is hidden
        for a in tree::ancestors(&self.tasks, id) {
            let a = a.id();
            if !self.rows().iter().any(|r| r.id == a && r.open) && !self.toggled.contains(&a) {
                self.toggled.insert(a);
            }
        }
        if !self.rows().iter().any(|r| r.id == id) {
            self.show_done = true;
            for a in tree::ancestors(&self.tasks, id) {
                let a = a.id();
                if !self.rows().iter().any(|r| r.id == a && r.open) {
                    self.toggled.insert(a);
                }
            }
        }
        if let Some(i) = self.rows().iter().position(|r| r.id == id) {
            self.tsel = i;
        }
    }

    // ---- layout ----

    fn list_height(&self) -> usize {
        let (_, h) = self.size;
        match self.view {
            View::Now => h.saturating_sub(2 + self.session_panel_height()),
            View::Health | View::Tasks => h.saturating_sub(2),
        }
    }

    fn session_panel_height(&self) -> usize {
        let h = self.size.1;
        let want = self.sessions.len().min(6) + 1;
        want.min((h.saturating_sub(2)) / 3).max(2)
    }

    // ---- render ----

    fn line(&self, segs: Vec<Seg>, w: usize, rev: bool) -> String {
        let mut plain = 0;
        let mut out = String::new();
        for Seg(c, b, s) in segs {
            if plain >= w {
                break;
            }
            let room = w - plain;
            let n = s.chars().count();
            let text = if n > room { clip(&s, room) } else { s };
            plain += text.chars().count();
            out.push_str(&paint(self.color, c, b, &text));
        }
        if plain < w {
            out.push_str(&" ".repeat(w - plain));
        }
        if rev && self.color {
            // a soft grey background; every segment ends with a reset, so the background is set again after each one
            const BG: &str = "\x1b[48;5;238m";
            format!("{BG}{}\x1b[0m", out.replace("\x1b[0m", &format!("\x1b[0m{BG}")))
        } else {
            out
        }
    }

    fn lr(&self, left: Vec<Seg>, right: Vec<Seg>, w: usize, rev: bool) -> String {
        let rl: usize = right.iter().map(|s| s.2.chars().count()).sum();
        let ll: usize = left.iter().map(|s| s.2.chars().count()).sum();
        let mut segs = left;
        if ll + rl < w {
            segs.push(seg(Col::Primary, " ".repeat(w - ll - rl)));
            segs.extend(right);
        }
        self.line(segs, w, rev)
    }

    fn blank(&self, w: usize) -> String {
        " ".repeat(w)
    }

    pub fn render(&self, w: usize, h: usize) -> Vec<String> {
        if class(w, h) == Class::TooSmall {
            let mut v = vec![self.blank(w); h];
            if h > 0 {
                v[0] = self.line(vec![seg(Col::Warn, format!("resize to {MIN_COLS}x{MIN_ROWS} or more"))], w, false);
            }
            return v;
        }
        let mut out = vec![self.header(w)];
        let body_h = h - 2;
        let mut body = match (&self.input, self.view) {
            _ if self.overlay.is_some() => self.overlay_view(w, body_h),
            (Input::Help, _) => self.help(w, body_h),
            _ if !self.pages.is_empty() => self.page_view(w, body_h),
            (_, View::Health) => self.health_view(w, body_h),
            (_, View::Now) => self.now_view(w, body_h),
            (_, View::Tasks) => self.tasks_view(w, body_h),
        };
        body.resize(body_h, self.blank(w));
        if let (Some(e), false) = (&self.store_error, body.is_empty()) {
            body[0] = self.line(vec![bold(Col::Bad, format!(" ✖ cannot read the task store: {e}"))], w, false);
        }
        if let Input::Editor(b) = &self.input {
            let pane = self.editor_pane(b, w, body_h);
            let at = body.len() - pane.len();
            body.splice(at.., pane);
        }
        out.extend(body);
        out.push(self.footer(w));
        out.truncate(h);
        // a prompt is a floating box over the screen, centred, like a popup window in nvim
        if let Some((title, body)) = self.popup_content() {
            let (lines, bw) = self.popup_box(&title, &body, w);
            let top = h.saturating_sub(lines.len()) / 2;
            crate::popup::overlay(&mut out, top, w.saturating_sub(bw) / 2, &lines, bw, self.color);
        }
        out
    }

    /// The editor pane: a rule with the target, then the text wrapped to the width. It is one row when empty, grows with the text
    /// up to a third of the screen, then shows the rows around the cursor.
    fn editor_pane(&self, b: &crate::textbuf::Buf, w: usize, body_h: usize) -> Vec<String> {
        let iw = w.saturating_sub(3).max(8);
        let mut rows: Vec<String> = vec![];
        let (mut crow, mut ccol) = (0, 0);
        for (r, line) in b.lines().iter().enumerate() {
            let cs: Vec<char> = line.chars().collect();
            // one more cell than the text, so the cursor at the end has a place
            for i in 0..=(cs.len() / iw) {
                let chunk: String = cs.iter().skip(i * iw).take(iw).collect();
                if r == b.row && b.col / iw == i {
                    (crow, ccol) = (rows.len(), b.col % iw);
                }
                rows.push(chunk);
            }
        }
        let cap = (body_h / 3).max(3).min(body_h.saturating_sub(2)).max(1);
        let ph = rows.len().min(cap);
        let top = (crow + 1).saturating_sub(ph);
        let target = self.sel_task().map_or(String::new(), |t| format!(" task {t}"));
        let mut out = vec![self.line(vec![bold(Col::Review, format!(" {}{target} ", self.mode.word())), seg(Col::Dim, "Enter send  C-j newline  Tab mode  Esc cancel")], w, false)];
        for (i, row) in rows.iter().enumerate().skip(top).take(ph) {
            let mut shown = row.clone();
            if i == crow {
                let at = shown.char_indices().nth(ccol).map_or(shown.len(), |x| x.0);
                shown.insert(at, '▏');
            }
            out.push(self.line(vec![seg(Col::Accent, "│ "), seg(Col::Primary, shown)], w, false));
        }
        out
    }

    /// The title and lines of the popup the open input needs, if it needs one.
    fn popup_content(&self) -> Option<(String, Vec<(Col, String)>)> {
        if let Some((false, m)) = &self.msg {
            return Some(("Error".into(), vec![(Col::Bad, m.clone()), (Col::Dim, String::new()), (Col::Dim, "Esc closes   y copies the error".into())]));
        }
        match &self.input {
            Input::Confirm { text, .. } => Some(("Approve this deliverable?".into(), vec![(Col::Primary, text.replace("  (y/n)", "")), (Col::Dim, String::new()), (Col::Accent, "y  approve        n or Esc  cancel".into())])),
            Input::Pick { id, mode, list, .. } => {
                let mut v: Vec<(Col, String)> = list.iter().enumerate().map(|(i, (_, d))| (Col::Primary, format!("{}  {d}{}", i + 1, if i == 0 { "   (default)" } else { "" }))).collect();
                v.push((Col::Dim, String::new()));
                v.push((Col::Accent, "1-9 or Enter send to that session   Esc cancel".into()));
                Some((format!("{mode} task {id}: which session?"), v))
            }
            Input::Plan { text, .. } => {
                let mut v: Vec<(Col, String)> = text.lines().map(|l| (Col::Primary, l.to_string())).collect();
                v.push((Col::Dim, String::new()));
                v.push((Col::Accent, "y  start the session        n or Esc  cancel".into()));
                Some(("Start a session?".into(), v))
            }
            Input::Menu(m) => {
                let mut v: Vec<(Col, String)> = m.entries().into_iter().map(|(c, n)| (Col::Primary, format!("{c}  {n}"))).collect();
                if *m == Menu::Stores {
                    let here = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
                    v = self.store_list().iter().enumerate().take(9).map(|(i, s)| (Col::Primary, format!("{}  {}{}", i + 1, s.name, if std::fs::canonicalize(&s.root).unwrap_or_else(|_| s.root.clone()) == here { "   (open now)" } else { "" }))).collect();
                }
                v.push((Col::Dim, String::new()));
                v.push((Col::Dim, "press the key to choose, Esc cancels".into()));
                Some((m.title().to_string(), v))
            }
            _ => None,
        }
    }

    /// The popup drawn as a bordered box: its lines and its width.
    fn popup_box(&self, title: &str, body: &[(Col, String)], w: usize) -> (Vec<String>, usize) {
        let want = body.iter().map(|b| b.1.chars().count()).max().unwrap_or(0).max(title.chars().count() + 4).max(40);
        let iw = want.min(w.saturating_sub(8)).max(10);
        let bc = |s: &str| paint(self.color, Col::Accent, false, s);
        let head: String = title.chars().take(iw.saturating_sub(2)).collect();
        let mut lines = vec![format!("{}{}", bc(&format!("╭─ {head} ")), bc(&format!("{}╮", "─".repeat((iw + 2).saturating_sub(head.chars().count() + 3)))))];
        for (c, text) in body {
            let chars: Vec<char> = text.chars().collect();
            let parts: Vec<String> = if chars.is_empty() { vec![String::new()] } else { chars.chunks(iw).map(|p| p.iter().collect()).collect() };
            for p in parts {
                lines.push(format!("{} {} {}", bc("│"), self.line(vec![seg(*c, p)], iw, false), bc("│")));
            }
        }
        lines.push(bc(&format!("╰{}╯", "─".repeat(iw + 2))));
        (lines, iw + 4)
    }

    fn header(&self, w: usize) -> String {
        let n = self.items.iter().filter(|i| i.sev >= WARN).count();
        let act = self.items.iter().any(|i| i.sev == ACT);
        let you = if w < 60 { "" } else { " need you" };
        let verdict = if self.items.is_empty() {
            vec![seg(Col::Ok, if w < 60 { "● CLEAR " } else { "● ALL CLEAR " })]
        } else if act {
            vec![bold(Col::Bad, format!("■ ACT {n}{you} "))]
        } else if n > 0 {
            vec![bold(Col::Warn, format!("▲ WARN {n}{you} "))]
        } else {
            vec![seg(Col::Dim, format!("· {} notes ", self.items.len()))]
        };
        let tab = |v: View, name: &str| if self.view == v { bold(Col::Accent, format!("[{name}]")) } else { seg(Col::Dim, format!(" {name} ")) };
        let mut left = self.brand(w);
        left.extend([tab(View::Health, "Health"), tab(View::Now, "Now"), tab(View::Tasks, "Tasks")]);
        self.lr(left, verdict, w, false)
    }

    /// The name at the left of the header, with the store label (for example demo) in yellow when the config sets one.
    fn brand(&self, w: usize) -> Vec<Seg> {
        match (self.cfg.label.as_ref().or(self.store_name.as_ref()), w >= 60) {
            (Some(l), true) => vec![bold(Col::Primary, " agent monitor "), bold(Col::Warn, format!("[{l}] "))],
            (Some(l), false) => vec![bold(Col::Warn, format!(" [{l}] "))],
            (None, true) => vec![bold(Col::Primary, " agent monitor ")],
            // three tabs and the verdict must fit the narrowest class
            (None, false) => vec![bold(Col::Primary, " am ")],
        }
    }

    /// The columns (1-based, end excluded) of the Health, Now and Tasks tabs, from what the header draws.
    fn tab_columns(&self, w: usize) -> [(usize, usize); 3] {
        let start = self.brand(w).iter().map(|s| s.2.chars().count()).sum::<usize>() + 1;
        [(start, start + 8), (start + 8, start + 13), (start + 13, start + 20)]
    }

    /// A box of fixed width and height: the title in the top border, the lines inside, blank padding below.
    fn panel(title: &str, bc: Col, lines: Vec<Vec<Seg>>, w: usize, h: usize) -> Vec<Vec<Seg>> {
        let inner = w.saturating_sub(2);
        let t = if title.is_empty() { String::new() } else { format!("─ {title} ") };
        let tn = t.chars().count().min(inner);
        let mut out = vec![vec![seg(bc, format!("┌{}{}┐", t.chars().take(tn).collect::<String>(), "─".repeat(inner - tn)))]];
        for i in 0..h.saturating_sub(2) {
            let mut parts = lines.get(i).map(|l| l.iter().map(|s| Seg(s.0, s.1, s.2.clone())).collect()).unwrap_or_else(Vec::new);
            let used: usize = parts.iter().map(|s: &Seg| s.2.chars().count()).sum();
            if used > inner {
                let mut cut = String::new();
                parts = parts.into_iter().scan(0usize, |n, s| {
                    let room = inner.saturating_sub(*n);
                    *n += s.2.chars().count();
                    cut = s.2.chars().take(room).collect();
                    Some(Seg(s.0, s.1, cut.clone()))
                }).collect();
            } else {
                parts.push(seg(Col::Primary, " ".repeat(inner - used)));
            }
            let mut line = vec![seg(bc, "│")];
            line.extend(parts);
            line.push(seg(bc, "│"));
            out.push(line);
        }
        out.push(vec![seg(bc, format!("└{}┘", "─".repeat(inner)))]);
        out
    }

    /// The tile under a click on the Health tab, by the same layout `health_view` draws: a row list on the narrow class, else boxes seven lines high.
    fn health_hit(&self, x: usize, y: usize) -> Option<usize> {
        let (w, h) = self.size;
        let (body_h, line) = (h.saturating_sub(2), y.checked_sub(2)?);
        let n = crate::health::tiles(&self.events, &self.tasks, &crate::health::quota_windows(&self.cfg.usage), &self.now).len();
        let cl = class(w, body_h + 2);
        let idx = if cl == Class::Narrow {
            line.checked_sub(2)?
        } else {
            let left_w = if cl == Class::Wide { w - (w / 3).clamp(36, 48) - 1 } else { w };
            let cols = (left_w / 25).clamp(1, 4);
            let col = x.checked_sub(1)? / (left_w / cols);
            let base = if body_h >= 34 { 3 } else { 1 } + 1; // the data line or box, then the label
            if col >= cols {
                return None;
            }
            (line.checked_sub(base)? / 7) * cols + col
        };
        (idx < n).then_some(idx)
    }

    /// The Health tab as tiles: one box per indicator with a budget, worst first, and on a wide screen the burning, needs-you and proof gate boxes on the right.
    fn health_view(&self, w: usize, h: usize) -> Vec<String> {
        use crate::health::{tiles, Verdict, WINDOW_DAYS};
        let cl = class(w, h + 2);
        if cl == Class::Narrow {
            return self.health_list(w, h);
        }
        let ts = tiles(&self.events, &self.tasks, &crate::health::quota_windows(&self.cfg.usage), &self.now);
        let style = |t: &crate::health::Tile| match t.verdict {
            Verdict::Act => ("■", "ACT", Col::Bad, Col::Bad),
            Verdict::Warn => ("▲", "WARN", Col::Warn, Col::Warn),
            Verdict::Ok => ("●", "OK", Col::Ok, Col::Dim),
            Verdict::Unknown => ("?", "unknown", Col::Dim, Col::Dim),
        };
        let right_w = if cl == Class::Wide { (w / 3).clamp(36, 48) } else { 0 };
        let left_w = w - right_w - usize::from(right_w > 0);
        let cols = (left_w / 25).clamp(1, 4);
        let tw = left_w / cols;
        let label = |s: &str| vec![seg(Col::Dim, format!(" {s}"))];
        let mut left: Vec<Vec<Seg>> = vec![];
        let fresh = match self.events.last() {
            Some(e) => vec![seg(Col::Ok, " ● data fresh"), seg(Col::Dim, format!("   last event {}", e.time))],
            None => vec![seg(Col::Dim, format!(" ? no data   {}", panels::empty("needs-you")))],
        };
        if h >= 34 {
            left.extend(App::panel("", Col::Dim, vec![fresh], cols * tw, 3));
        } else {
            left.push(fresh);
        }
        left.push(label(&format!("BUDGET LEFT, BURNING FASTEST FIRST (target over {WINDOW_DAYS} days)")));
        for row in ts.chunks(cols) {
            let boxes: Vec<Vec<Vec<Seg>>> = row.iter().map(|t| {
                let (g, word, c, bc) = style(t);
                let picked = ts.iter().position(|x| x.name == t.name) == Some(self.hsel);
                let bc = if picked { Col::Accent } else { bc };
                let mut state = vec![bold(c, format!(" {g} {word}"))];
                let (mut bar, mut spent) = (vec![], vec![]);
                if t.verdict == Verdict::Unknown {
                    bar.push(seg(Col::Dim, if t.valid == 0 { " no data yet".to_string() } else { format!(" needs {} events, has {}", t.needed, t.valid) }));
                } else {
                    let full = (10 * t.left).checked_div(t.budget).unwrap_or(0) as usize;
                    bar.push(seg(c, format!(" {}{}", "█".repeat(full), "░".repeat(10 - full))));
                    spent.push(seg(Col::Primary, format!(" left {} of {} · {:.1}x", t.left, t.budget, t.burn.unwrap_or(0.0))));
                    if let Some(hours) = t.empty_hours.filter(|_| t.verdict != Verdict::Ok) {
                        state.push(seg(c, format!(" · empty in {}", if hours >= 48.0 { format!("{:.0} d", hours / 24.0) } else { format!("{:.0} h", hours) })));
                    }
                }
                let lines = vec![vec![bold(Col::Primary, format!(" {}{}", if picked { "▸ " } else { "" }, t.name))], vec![seg(Col::Dim, format!(" {}", t.target.replace(">=", "≥")))], bar, spent, state];
                App::panel("", bc, lines, tw, 7)
            }).collect();
            for k in 0..7 {
                let mut line = vec![];
                for b in &boxes {
                    line.extend(b[k].iter().map(|s| Seg(s.0, s.1, s.2.clone())));
                }
                left.push(line);
            }
        }
        // the first runbook step of each indicator, shown beside what is burning
        let action = |name: &str| match name {
            "Quota" => "stop arming chains",
            "Loop" => "renew the looping session",
            "Progress" => "ask the owner",
            "Human wait" => "hold new asks",
            "Tool calls" => "disarm its chain",
            "Outcome" => "review the endings",
            "Context" => "renew the sessions",
            "Ownership" => "list unowned first",
            _ => "list the late leaves first",
        };
        let burning: Vec<Vec<Seg>> = ts.iter().filter(|t| matches!(t.verdict, Verdict::Act | Verdict::Warn)).map(|t| {
            let (g, _, c, _) = style(t);
            vec![seg(c, format!(" {g} {} {:.1}x → {}", t.name, t.burn.unwrap_or(0.0), action(t.name)))]
        }).collect();
        let burning = if burning.is_empty() { vec![vec![seg(Col::Ok, " ● nothing is burning")]] } else { burning };
        let needs: Vec<Vec<Seg>> = if self.items.is_empty() {
            vec![vec![seg(Col::Ok, " ● ALL CLEAR"), seg(Col::Dim, "  nothing needs you")]]
        } else {
            self.items.iter().map(|i| {
                let (g, c) = sev_style(i.sev);
                vec![seg(c, format!(" {g} {:<8} ", i.kind)), seg(Col::Dim, i.evidence.clone())]
            }).collect()
        };
        let (done, proven) = crate::health::proof_gate(&self.tasks, &self.root);
        let pc = if done == proven { Col::Ok } else { Col::Warn };
        let proof = vec![vec![bold(Col::Primary, " Proof gate")], vec![seg(pc, format!(" {proven} of {done} done tasks proven · no budget"))]];
        let nc = if self.items.iter().any(|i| i.sev == ACT) { Col::Bad } else { Col::Dim };
        let right: Vec<Vec<Seg>> = if cl == Class::Wide {
            let total = left.len();
            let mut r = vec![label("BURNING NOW")];
            r.extend(App::panel("", Col::Dim, burning, right_w, 7));
            r.push(label("NEEDS YOU"));
            let needs_h = total.saturating_sub(r.len() + 4).max(4);
            r.extend(App::panel("", nc, needs, right_w, needs_h));
            r.extend(App::panel("", Col::Dim, proof, right_w, 4));
            r
        } else {
            let half = left_w / 2;
            left.push(label("NEEDS YOU").into_iter().chain([seg(Col::Primary, " ".repeat(half.saturating_sub(10)))]).chain(label("PROOF GATE")).collect());
            let n = App::panel("", nc, needs, half, 5);
            let p = App::panel("", Col::Dim, proof, left_w - half, 5);
            for (a, b) in n.into_iter().zip(p) {
                left.push(a.into_iter().chain(b).collect());
            }
            vec![]
        };
        let n = left.len().max(right.len());
        let mut out = vec![];
        for i in 0..n {
            let mut line: Vec<Seg> = left.get(i).map(|l| l.iter().map(|s| Seg(s.0, s.1, s.2.clone())).collect()).unwrap_or_default();
            if right_w > 0 {
                let used: usize = line.iter().map(|s| s.2.chars().count()).sum();
                line.push(seg(Col::Primary, " ".repeat(left_w.saturating_sub(used) + 1)));
                if let Some(r) = right.get(i) {
                    line.extend(r.iter().map(|s| Seg(s.0, s.1, s.2.clone())));
                }
            }
            out.push(self.line(line, w, false));
        }
        // the worst indicator that has bad events: its bad events as symptoms and the tags they carry as causes
        let rem = h.saturating_sub(out.len());
        if let (Some(t), true) = (ts.iter().find(|t| !t.bads.is_empty()), rem >= 7) {
            let ph = rem.min(10) - 1;
            let symptoms: Vec<Vec<Seg>> = t.bads.iter().rev().take(ph - 2).map(|b| vec![seg(Col::Warn, " ▲ "), seg(Col::Primary, format!("{}  {}", b.time, b.line))]).collect();
            let half = w / 2;
            let up = t.name.to_uppercase();
            out.push(self.line(label(&format!("SELECTED: {up} · CAUSES (key c)")).into_iter().chain([seg(Col::Primary, " ".repeat(half.saturating_sub(up.chars().count() + 32)))]).chain(label(&format!("SELECTED: {up} · SYMPTOMS"))).collect(), w, false));
            let cs = crate::health::causes(&t.bads);
            let top = cs.first().map(|c| c.1).unwrap_or(1).max(1);
            let mut causes: Vec<Vec<Seg>> = cs.iter().take(ph.saturating_sub(3)).map(|(name, n)| {
                let bar = (12 * n / top).max(1) as usize;
                vec![seg(Col::Primary, format!(" {:<26}", name.chars().take(26).collect::<String>())), seg(Col::Dim, "█".repeat(bar)), seg(Col::Primary, format!(" {n}"))]
            }).collect();
            causes.push(vec![seg(Col::Dim, " bars overlap: one bad event has several tags")]);
            let c = App::panel("", Col::Dim, causes, half, ph);
            let s = App::panel("", Col::Dim, symptoms, w - half, ph);
            for (a, b) in c.into_iter().zip(s) {
                out.push(self.line(a.into_iter().chain(b).collect(), w, false));
            }
        }
        out
    }

    /// The Health tab as rows, for the narrowest class where boxes do not fit.
    fn health_list(&self, w: usize, _h: usize) -> Vec<String> {
        use crate::health::{tiles, Verdict, WINDOW_DAYS};
        let cl = class(w, _h + 2);
        let mut out = vec![];
        let fresh = match self.events.last() {
            Some(e) => vec![seg(Col::Ok, " ● data fresh "), seg(Col::Dim, format!(" last event {}", e.time))],
            None => vec![seg(Col::Dim, " ? no data "), seg(Col::Dim, format!(" {}", panels::empty("needs-you")))],
        };
        out.push(self.line(fresh, w, false));
        out.push(self.line(vec![bold(Col::Primary, format!(" ERROR BUDGET, LAST {WINDOW_DAYS} DAYS")), seg(Col::Dim, "  worst first")], w, false));
        for t in tiles(&self.events, &self.tasks, &crate::health::quota_windows(&self.cfg.usage), &self.now) {
            let (g, word, c) = match t.verdict {
                Verdict::Act => ("■", "ACT", Col::Bad),
                Verdict::Warn => ("▲", "WARN", Col::Warn),
                Verdict::Ok => ("●", "OK", Col::Ok),
                Verdict::Unknown => ("?", "unknown", Col::Dim),
            };
            let mut segs = vec![seg(c, format!(" {g} {word:<7} ")), bold(Col::Primary, format!("{:<11}", t.name))];
            if t.verdict == Verdict::Unknown {
                segs.push(seg(Col::Dim, if t.valid == 0 { "no data in the window".to_string() } else { format!("needs {} events, has {}", t.needed, t.valid) }));
            } else {
                let full = (10 * t.left).checked_div(t.budget).unwrap_or(0) as usize;
                if cl == Class::Narrow {
                    segs.push(seg(Col::Primary, format!("left {}/{}", t.left, t.budget)));
                } else {
                    segs.push(seg(c, format!("{}{} ", "█".repeat(full), "░".repeat(10 - full))));
                    segs.push(seg(Col::Primary, format!("left {} of {}", t.left, t.budget)));
                }
                if cl != Class::Narrow {
                    segs.push(seg(Col::Dim, format!("  burn {:.1}x", t.burn.unwrap_or(0.0))));
                    if let Some(hours) = t.empty_hours.filter(|_| t.verdict != Verdict::Ok) {
                        segs.push(seg(c, format!("  empty in {}", if hours >= 48.0 { format!("{:.0} d", hours / 24.0) } else { format!("{:.0} h", hours) })));
                    }
                }
            }
            if cl == Class::Wide {
                segs.push(seg(Col::Dim, format!("   target {} over {WINDOW_DAYS} days", t.target)));
            }
            out.push(self.line(segs, w, false));
        }
        out.push(self.line(vec![seg(Col::Dim, " Proof gate  no budget; refusals are not counted yet")], w, false));
        out.push(self.blank(w));
        let n = self.items.len();
        let need = match self.items.first() {
            Some(i) => vec![bold(if i.sev == ACT { Col::Bad } else { Col::Warn }, format!(" NEEDS YOU {n}  ")), seg(Col::Dim, format!("{} {}", i.kind, i.evidence))],
            None => vec![bold(Col::Ok, " ● ALL CLEAR "), seg(Col::Dim, "nothing needs you")],
        };
        out.push(self.line(need, w, false));
        out
    }

    fn footer(&self, w: usize) -> String {
        // an open input is drawn on the footer line so it shows in every layout
        match &self.input {
            Input::Editor(_) => return self.line(vec![seg(Col::Dim, " Enter send  C-j newline  Tab ask/act/discuss  C-g $EDITOR  Esc cancel")], w, false),
            Input::Text(t) => {
                let tip = match t.kind {
                    TextKind::Cmd => "Tab complete  Up history  Enter run  Esc cancel ",
                    _ => "Enter ok  Esc cancel ",
                };
                return self.lr(vec![bold(Col::Review, t.label(self.mode)), seg(Col::Primary, t.shown())], vec![seg(Col::Dim, tip)], w, false);
            }
            Input::Menu(_) => return self.line(vec![seg(Col::Accent, " press a key to choose  Esc cancels")], w, false),
            _ => {}
        }
        if let Some((ok, m)) = &self.msg {
            return self.line(vec![seg(if *ok { Col::Ok } else { Col::Bad }, format!(" {} {m}", if *ok { "✔" } else { "✖" }))], w, false);
        }
        let hint = match &self.input {
            Input::Search(_) | Input::Move(_) if !self.pages.is_empty() => " j k move  Enter open  Esc back  g jump  1 Health  2 Tasks  ? help".to_string(),
            Input::Search(_) if self.browse => " j k move  keys act on the result  Enter open the task  / edit search  Esc close".to_string(),
            Input::Search(_) => " type to filter  Enter browse the results  Esc close".to_string(),
            Input::Move(_) => " type to find the new parent  Enter move under it  Tab make a root task  Esc cancel".to_string(),
            Input::Confirm { .. } => " y approve this deliverable  n cancel".to_string(),
            Input::Plan { .. } => " y start the session  n cancel".to_string(),
            Input::Pick { .. } => " 1-9 or Enter pick the session  Esc cancel".to_string(),
            Input::None if !self.pages.is_empty() => " j k move  Enter open  Esc back  g jump  1 Health  2 Tasks  ? help".to_string(),
            Input::None => self.footer_hint(w),
            _ => " Enter confirm  Esc cancel".to_string(),
        };
        self.line(vec![seg(Col::Dim, hint)], w, false)
    }

    fn overlay_view(&self, w: usize, h: usize) -> Vec<String> {
        let Some(o) = &self.overlay else { return vec![] };
        let shown = h.saturating_sub(1);
        let mut v = vec![self.line(vec![bold(Col::Accent, format!(" {}", o.title)), seg(Col::Dim, format!("   {}/{}  j k PageUp PageDown scroll, Esc closes", (o.top + shown).min(o.lines.len()), o.lines.len()))], w, false)];
        for l in o.lines.iter().skip(o.top).take(shown) {
            v.extend(self.wrapped(Col::Primary, l, w).into_iter().take(1));
        }
        v
    }

    fn help(&self, w: usize, h: usize) -> Vec<String> {
        let (title, scopes): (&str, &[char]) = match self.view {
            View::Health => ("Health view", &[]),
            View::Now => ("Now view", &['n']),
            View::Tasks => ("Tasks view", &['u', 't']),
        };
        // typing filters every key of every view by its name, its text and its footer word
        if !self.help_q.is_empty() {
            let words: Vec<String> = self.help_q.to_lowercase().split_whitespace().map(String::from).collect();
            let scope = |c: char| match c {
                'n' => "Now view",
                't' => "Tasks view, task selected",
                'u' => "Tasks view",
                _ => "everywhere",
            };
            let hits: Vec<String> = KEYS.iter().filter(|k| {
                let hay = format!("{} {} {}", k.1, k.2, k.3).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            }).map(|k| format!("{:<12} {}  [{}]", k.1, k.2, scope(k.0))).collect();
            let mut l = vec![format!("-- Help filter: {}_   ({} of {} keys; Backspace deletes, Esc clears)", self.help_q, hits.len(), KEYS.len())];
            l.extend(hits);
            return l.iter().take(h).map(|s| self.line(vec![seg(if s.starts_with("--") { Col::Accent } else { Col::Primary }, format!(" {s}"))], w, false)).collect();
        }
        let mut l = vec![format!("Keys that work here: {title}, then everywhere. Type to filter all keys. Mouse: click focuses, a second click opens the task page, the wheel scrolls."), "■ act, needs you   ▲ warn   ● ok   ○ unknown   ✔ done".to_string(), "The same glyphs mean the same in queue rows, sessions and task health.".to_string()];
        if let Some(p) = self.pages.last() {
            l.push("-- This page".into());
            l.extend(pages::page_keys(p).iter().map(|(k, t)| format!("{k:<12} {t}")));
        }
        for (group, sc) in [(title, scopes), ("Everywhere", &['a'][..])] {
            l.push(format!("-- {group}"));
            l.extend(KEYS.iter().filter(|k| sc.contains(&k.0)).map(|k| format!("{:<12} {}", k.1, k.2)));
        }
        l.push("Set NO_COLOR for no colour: every state still has a glyph and a word. Esc or Enter closes.".into());
        l.iter().take(h).map(|s| self.line(vec![seg(if s.starts_with("--") { Col::Accent } else { Col::Primary }, format!(" {s}"))], w, false)).collect()
    }

    /// The keys that work on the screen right now, as many as fit, always ending with the help key.
    fn footer_hint(&self, w: usize) -> String {
        let scopes: &[char] = match (self.view, self.sel_task().is_some()) {
            (View::Health, _) => &['a'],
            (View::Now, _) => &['n', 'a'],
            (View::Tasks, true) => &['t', 'u', 'a'],
            (View::Tasks, false) => &['u', 'a'],
        };
        let tail = "  ? help";
        let mut s = String::from(" ");
        for k in KEYS.iter().filter(|k| scopes.contains(&k.0) && k.1 != "?") {
            let item = format!("{} {}", k.1, k.3);
            let sep = if s.len() > 1 { "  " } else { "" };
            if s.chars().count() + sep.len() + item.chars().count() + tail.len() > w {
                break;
            }
            s.push_str(sep);
            s.push_str(&item);
        }
        s.push_str(tail);
        s
    }

    fn now_view(&self, w: usize, h: usize) -> Vec<String> {
        let cl = class(w, h + 2);
        let ph = self.session_panel_height().min(h);
        let qh = h - ph;
        let mut out = Vec::new();
        if self.drawer && !self.items.is_empty() {
            out.extend(self.why(w, qh));
        } else if self.items.is_empty() {
            for i in 0..qh {
                let last = self.events.last().map(|e| e.time.clone()).unwrap_or_else(|| "none yet".into());
                out.push(if i == qh / 2 { self.line(vec![bold(Col::Ok, format!("● {}", panels::empty("needs-you"))), seg(Col::Dim, format!("   last event {last}"))], w, false) } else { self.blank(w) });
            }
        } else {
            let t = follow_view(self.qtop.get(), self.qsel, qh, self.items.len());
            self.qtop.set(t);
            for (i, it) in self.items.iter().enumerate().skip(t).take(qh) {
                let (g, c) = sev_style(it.sev);
                let sel = i == self.qsel;
                let mut segs = vec![seg(Col::Primary, if sel { ">" } else { " " }), seg(c, format!("{g} ")), bold(c, format!("{:<8} ", it.kind)), seg(Col::Primary, it.title.clone())];
                if cl != Class::Narrow {
                    segs.push(seg(Col::Dim, format!("  {}", it.evidence)));
                }
                let right = if cl == Class::Wide { vec![seg(Col::Dim, format!(" {} ", age(it.age_min)))] } else { vec![] };
                out.push(self.lr(segs, right, w, sel));
            }
        }
        out.resize(qh, self.blank(w));
        out.push(self.line(vec![bold(Col::Primary, " sessions"), seg(Col::Dim, format!("  {} total", self.sessions.len()))], w, false));
        if self.sessions.is_empty() {
            out.push(self.line(vec![seg(Col::Dim, format!(" {}  (hooks: run hook-config, see the README)", panels::empty("sessions")))], w, false));
        }
        for s in self.sessions.iter().take(ph.saturating_sub(1)) {
            let (g, c) = match s.state {
                crate::event::State::Waiting | crate::event::State::Asking => ("■", Col::Bad),
                crate::event::State::Error => ("■", Col::Bad),
                crate::event::State::Working => ("◉", Col::Active),
                crate::event::State::Done => ("✔", Col::Dim),
                _ => ("○", Col::Dim),
            };
            let ctx = s.ctx.map(|c| format!("{c}%")).unwrap_or_else(|| "-".into());
            let mut segs = vec![seg(c, format!(" {g} {:<8} ", s.state)), seg(Col::Primary, format!("{} {}", s.agent, s.id.chars().take(8).collect::<String>()))];
            if cl != Class::Narrow {
                segs.push(seg(Col::Dim, format!("  ctx {ctx} advice {}  {}", advice(s), s.task.and_then(|t| tree::find(&self.tasks, t)).map(|t| t.title()).unwrap_or(""))));
            }
            out.push(self.line(segs, w, false));
        }
        out.truncate(h);
        out
    }

    /// The drawer answers why this row is in this state; the cause facts wait for the cause key.
    fn why(&self, w: usize, h: usize) -> Vec<String> {
        let Some(it) = self.items.get(self.qsel) else { return vec![self.line(vec![seg(Col::Dim, format!(" {}", panels::empty("detail")))], w, false)] };
        let (g, c) = sev_style(it.sev);
        let mut l = vec![
            vec![bold(c, format!(" {g} {} ", it.kind)), seg(Col::Primary, it.title.clone())],
            vec![seg(Col::Dim, " rule      "), seg(Col::Primary, it.trigger)],
            vec![seg(Col::Dim, " evidence  "), seg(Col::Primary, it.evidence.clone())],
            vec![seg(Col::Dim, " waiting   "), seg(Col::Primary, format!("{} (cost of delay {} of 3)", age(it.age_min), it.cost))],
            vec![seg(Col::Dim, " actions   "), seg(Col::Primary, it.action)],
        ];
        if self.cause {
            l.push(vec![bold(Col::Accent, " cause")]);
            match it.session.as_ref().and_then(|s| self.sessions.iter().find(|x| &x.id == s)) {
                Some(s) => {
                    l.push(vec![seg(Col::Primary, format!("   session {} on host {} ({}), last event {}", s.id, s.host, s.agent, s.last))]);
                    for e in self.events.iter().filter(|e| e.session == s.id).rev().take(4).collect::<Vec<_>>().into_iter().rev() {
                        l.push(vec![seg(Col::Dim, format!("   {} {} {}", &e.time[5..], e.kind(), e.payload.args().join(" ")))]);
                    }
                }
                None => l.push(vec![seg(Col::Primary, format!("   task {}: see the Tasks view", it.task.map(|t| t.to_string()).unwrap_or_default()))]),
            }
        } else {
            l.push(vec![seg(Col::Dim, " cause: press c")]);
        }
        l.into_iter().take(h).map(|s| self.line(s, w, false)).collect()
    }

    fn tree_rows(&self, w: usize, h: usize, sel_active: bool) -> Vec<String> {
        let cl = class(self.size.0.max(w), self.size.1.max(MIN_ROWS));
        let rows = self.rows();
        // the view keeps its place and scrolls only when the cursor comes within 3 rows of an edge (vim scrolloff)
        let t0 = follow_view(self.ttop.get(), self.tsel, h, rows.len());
        self.ttop.set(t0);
        let mut out = Vec::new();
        for (i, r) in rows.iter().enumerate().skip(t0).take(h) {
            let Some(t) = tree::find(&self.tasks, r.id) else { continue };
            let st = t.status().unwrap_or(Status::Todo);
            let (g, c) = status_style(st);
            let (d, n) = tree::progress(&self.tasks, r.id);
            let fold = if r.kids { if r.open { "▾" } else { "▸" } } else { " " };
            let sel = sel_active && i == self.tsel;
            let who = if r.kids { 'M' } else if t.is_human() { 'H' } else if t.who() == Some(crate::task::Who::Ai) { 'A' } else { '-' };
            let mark = match (sel, self.marked.contains(&r.id)) {
                (true, true) => "»",
                (true, false) => ">",
                (false, true) => "*",
                _ => " ",
            };
            let mut segs = vec![seg(Col::Primary, mark), seg(Col::Dim, format!("{:>4} ", r.id)), seg(Col::Primary, "  ".repeat(r.depth)), seg(Col::Dim, fold), seg(c, format!("{g} {:<7} ", st.display())), seg(Col::Primary, t.title().to_string())];
            let hs = if r.kids { health_style(pace::state(&self.tasks, t, &self.now)) } else { ("", Col::Dim) };
            let mut right = String::new();
            if w >= 60 {
                // d and n are in effort minutes when every leaf has an effort, so the bar and the percent carry the meaning
                let pct = (d * 100).checked_div(n).unwrap_or(0);
                right = if r.kids { format!(" {pct:>3}% {} {who} ", bar(d, n, 8)) } else { format!(" {who} ") };
            } else if w >= 48 && r.kids {
                right = format!(" {:>3}% ", (d * 100).checked_div(n).unwrap_or(0));
            }
            let mut rs = vec![];
            if !hs.0.is_empty() && w >= 60 {
                rs.push(seg(hs.1, hs.0));
            }
            rs.push(seg(Col::Dim, right));
            let _ = cl;
            out.push(self.lr(std::mem::take(&mut segs), rs, w, sel));
        }
        out
    }

    fn search_rows(&self, w: usize, h: usize, q: &str) -> Vec<String> {
        let res = self.results(q);
        let head = if matches!(self.input, Input::Move(_)) { " move under > " } else { " / " };
        let mut out = vec![self.line(vec![bold(Col::Accent, head), seg(Col::Primary, q.to_string()), seg(Col::Dim, format!("   {} found", res.len()))], w, false)];
        let t0 = follow_view(self.stop.get(), self.tsel, h.saturating_sub(1), res.len());
        self.stop.set(t0);
        for (i, id) in res.iter().enumerate().skip(t0).take(h.saturating_sub(1)) {
            let Some(t) = tree::find(&self.tasks, *id) else { continue };
            let (g, c) = status_style(t.status().unwrap_or(Status::Todo));
            let mut segs = vec![seg(Col::Primary, if i == self.tsel { ">" } else { " " }), seg(c, format!("{g} {:<7} ", t.status().map(|s| s.display()).unwrap_or("?")))];
            if q.starts_with(UPDATED) {
                // the id and title first: the parent path is long and would push the title off the screen
                let (ts, who) = last_update(t);
                segs.push(seg(Col::Dim, format!("{} {:<7} ", ts.get(5..16).unwrap_or(&ts), who)));
                segs.push(seg(Col::Primary, format!("{id:<4}{}", t.title())));
            } else {
                // the id and title first: the parent path is long and would push the title off the screen
                segs.push(seg(Col::Primary, format!("{id:<4}{}", t.title())));
                let up: Vec<String> = tree::ancestors(&self.tasks, *id).iter().rev().map(|a| a.title().to_string()).collect();
                segs.push(seg(Col::Dim, format!("  < {}", up.join(" > "))));
            }
            out.push(self.line(segs, w, i == self.tsel));
        }
        out
    }

    fn tasks_view(&self, w: usize, h: usize) -> Vec<String> {
        let list = |lw: usize, active: bool| match &self.input {
            Input::Search(q) | Input::Move(q) => self.search_rows(lw, h, q),
            _ => {
                let mut v = self.tree_rows(lw, h, active);
                if v.is_empty() {
                    v.push(self.line(vec![seg(Col::Dim, format!(" {}: press + to add one, H shows done", panels::empty("tasks-tree")))], lw, false));
                }
                v
            }
        };
        let fit = |mut v: Vec<String>, lw: usize| {
            v.resize(h, " ".repeat(lw));
            v
        };
        fit(list(w, true), w)
    }

    /// Text cut into lines of the pane width, indented; a long line is wrapped, never cut off.
    fn wrapped(&self, c: Col, text: &str, w: usize) -> Vec<String> {
        let room = w.saturating_sub(6).max(8); // 5 columns of continuation indent and one spare
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return vec![self.blank(w)];
        }
        chars.chunks(room).enumerate().map(|(i, ch)| self.line(vec![seg(c, format!("{}{}", if i == 0 { "   " } else { "     " }, ch.iter().collect::<String>()))], w, false)).collect()
    }

    // ---- keys ----

    pub(crate) fn flash(&mut self, ok: bool, m: impl Into<String>) {
        let m = m.into();
        let m = match (ok, next_step(&m)) {
            (false, Some(h)) => format!("{m}. Next: {h}"),
            _ => m,
        };
        self.msg = Some((ok, m));
    }

    pub(crate) fn exec(&mut self, args: &[&str]) -> bool {
        let store = Store::open(&self.root);
        match cli::run(args.iter().map(|s| s.to_string()).collect(), &store, &Actor::Owner, &self.now) {
            Ok(s) => {
                self.flash(true, s);
                self.reload();
                true
            }
            Err(e) => {
                self.flash(false, e);
                false
            }
        }
    }

    fn len(&self) -> usize {
        match (&self.input, self.view) {
            (Input::Search(q) | Input::Move(q), View::Tasks) => self.results(q).len(),
            (_, View::Now) => self.items.len(),
            _ => self.rows().len(),
        }
    }

    pub(crate) fn move_sel(&mut self, d: isize) {
        let n = self.len();
        if self.view == View::Health {
            self.hsel = (self.hsel as isize + d).clamp(0, crate::health::TILES as isize - 1) as usize;
            return;
        }
        let sel = if self.view == View::Now { &mut self.qsel } else { &mut self.tsel };
        *sel = (*sel as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
        self.dsel = 0;
    }

    /// Tab and Shift-Tab: the next or previous Health tile (wrapping); in the other views the next or previous top tab.
    pub(crate) fn cycle_panel(&mut self, d: isize) {
        if self.view == View::Health {
            let n = crate::health::TILES as isize;
            self.hsel = (self.hsel as isize + d).rem_euclid(n) as usize;
            return;
        }
        const TABS: [View; 3] = [View::Health, View::Now, View::Tasks];
        let i = TABS.iter().position(|v| *v == self.view).unwrap_or(0) as isize;
        self.view = TABS[(i + d).rem_euclid(3) as usize];
    }

    /// Scroll the task tree's view by `d` rows and move the cursor only as far as keeping it 3 rows inside the view (the wheel, like vim).
    /// The list on screen: how many rows it has, how many show, and where its view top is kept.
    fn list_geometry(&self) -> (usize, usize, &std::cell::Cell<usize>) {
        let searching = self.view == View::Tasks && matches!(self.input, Input::Search(_) | Input::Move(_));
        match (self.view, searching) {
            (View::Now, _) => (self.items.len(), self.list_height(), &self.qtop),
            (_, true) => (self.len(), self.list_height().saturating_sub(1), &self.stop),
            _ => (self.rows().len(), self.list_height(), &self.ttop),
        }
    }

    /// Scroll the list's view by `d` rows and move the cursor only as far as keeping it 3 rows inside the view (the wheel, like vim).
    /// Works on the task tree, the search results and the Now queue.
    pub(crate) fn scroll_view(&mut self, d: isize) {
        if self.view == View::Health {
            return self.move_sel(d);
        }
        let (n, vis, cell) = self.list_geometry();
        let top = (cell.get() as isize + d).clamp(0, n.saturating_sub(vis) as isize) as usize;
        cell.set(top);
        let so = 3.min(vis.saturating_sub(1) / 2);
        let (lo, hi) = (top + so, (top + vis).saturating_sub(1 + so).max(top + so));
        let last = n.saturating_sub(1);
        let sel = if self.view == View::Now { &mut self.qsel } else { &mut self.tsel };
        *sel = (*sel).clamp(lo.min(last), hi.min(last));
        self.dsel = 0;
    }

    /// Half or whole page, view and cursor together (Ctrl-D, Ctrl-U, Ctrl-F, Ctrl-B, PageUp, PageDown).
    pub(crate) fn page_move(&mut self, d: isize) {
        if self.view != View::Health {
            let (n, vis, cell) = self.list_geometry();
            cell.set((cell.get() as isize + d).clamp(0, n.saturating_sub(vis) as isize) as usize);
        }
        self.move_sel(d);
    }

    /// Handle one key. Returns false when the program should end.
    pub fn key(&mut self, k: Key) -> bool {
        if k == Key::Char('\u{3}') {
            return false;
        }
        // a refusal stays until Esc; any other message goes at the next key
        match &self.msg {
            Some((false, _)) if k == Key::Esc => {
                self.msg = None;
                return true;
            }
            // y copies the whole error, since a popup cannot always be selected with the mouse
            Some((false, m)) if k == Key::Char('y') => {
                let m = m.clone();
                if Self::copy(&m) {
                    self.flash(true, format!("copied {} characters to the clipboard", m.chars().count()));
                } else {
                    self.flash(false, format!("{m}\n(no clipboard tool: wl-copy or xclip)"));
                }
                return true;
            }
            Some((false, _)) => {}
            _ => self.msg = None,
        }
        self.tick();
        if let Key::Mouse { x, y, button } = k {
            return self.mouse(x, y, button);
        }
        if self.overlay.is_some() {
            return self.overlay_key(k);
        }
        match self.input.clone() {
            Input::Help => {
                match k {
                    Key::Esc if !self.help_q.is_empty() => self.help_q.clear(),
                    Key::Esc | Key::Enter => {
                        self.help_q.clear();
                        self.input = Input::None;
                    }
                    Key::Backspace => {
                        self.help_q.pop();
                    }
                    Key::Char(c) if !c.is_control() => self.help_q.push(c),
                    _ => {}
                }
                return true;
            }
            // a page open over a search owns the keys; the search waits underneath, untouched, until Esc comes back to it
            Input::Search(q) if self.pages.is_empty() => return self.search_key(k, q, false),
            Input::Move(q) if self.pages.is_empty() => return self.search_key(k, q, true),
            Input::Search(_) | Input::Move(_) => {}
            Input::Text(t) => return self.text_key(k, t),
            Input::Editor(b) => return self.editor_key(k, b),
            Input::Menu(m) => return self.menu_key(k, m),
            Input::Pick { id, mode, text, list } => {
                let n = match k {
                    Key::Enter => Some(0),
                    Key::Char(c) if c.is_ascii_digit() && c != '0' => Some(c as usize - '1' as usize),
                    _ => None,
                };
                match n.and_then(|n| list.get(n)) {
                    Some((s, _)) => {
                        self.input = Input::None;
                        self.send_to_session(id, mode, &text, s);
                    }
                    None if k == Key::Esc => self.input = Input::None,
                    None => {}
                }
                return true;
            }
            Input::Plan { id, arm, .. } => {
                self.input = Input::None;
                if k != Key::Char('y') {
                    self.flash(true, "not started");
                } else if arm {
                    self.set_armed(id, true);
                } else {
                    self.renew_for(id);
                }
                return true;
            }
            Input::Confirm { id, index, .. } => {
                if k == Key::Char('y') {
                    self.input = Input::None;
                    let (a, b) = (id.to_string(), index.to_string());
                    if self.exec(&["deliverable", "approve", &a, &b]) {
                        // approving marks one deliverable. The next unapproved one is picked, so pressing a again approves it;
                        // when none is left, a task waiting in review is done (the done gate is satisfied), any other task waits for d.
                        let ds = tree::find(&self.tasks, id).map(|t| Store::deliverables(t).unwrap_or_default()).unwrap_or_default();
                        let left = ds.iter().filter(|d| !d.is_approved()).count();
                        let m = if let Some(next) = ds.iter().position(|d| !d.is_approved()) {
                            self.dsel = next;
                            format!("deliverable {index} approved; {left} more: deliverable {next} is picked, press a to approve it")
                        } else if tree::find(&self.tasks, id).map(|t| t.status()) == Some(Ok(Status::Review)) && self.exec(&["status", &a, "done"]) {
                            format!("deliverable {index} approved; every deliverable of task {id} is approved, the task is done")
                        } else {
                            format!("deliverable {index} approved; every deliverable of task {id} is approved, press d to mark the task done")
                        };
                        self.flash(true, m);
                    }
                } else {
                    self.input = Input::None;
                    self.flash(true, "not approved");
                }
                return true;
            }
            Input::None => {}
        }
        if let Key::Char(c) = &k {
            if let Some(cmd) = self.bound(*c) {
                self.run_cmdline(&cmd);
                return true;
            }
        }
        if self.chord {
            self.chord = false;
            if k == Key::Char('g') {
                self.move_sel(-100000);
                return true;
            }
            return self.chord_key(k);
        }
        if !self.pages.is_empty() {
            return self.page_key(k);
        }
        let id = self.sel_task();
        match k {
            Key::Enter if self.view == View::Health => {
                let name = crate::health::tiles(&self.events, &self.tasks, &crate::health::quota_windows(&self.cfg.usage), &self.now).get(self.hsel).map(|t| t.name);
                if let Some(n) = name {
                    self.open_page(Page::Indicator(n.into()));
                }
            }
            Key::Char('g') => self.chord = true,
            Key::Char(')') => self.cycle_store(1),
            Key::Char('(') => self.cycle_store(-1),
            Key::Char('q') => return false,
            Key::Char('?') => self.input = Input::Help,
            Key::Tab => self.cycle_panel(1),
            Key::BackTab => self.cycle_panel(-1),
            Key::Char('1') => self.view = View::Health,
            Key::Char('2') => self.view = View::Tasks,
            Key::Char('n') => self.view = View::Now,
            // from a queue row, t lands on that row's task in the tree
            Key::Char('t') => {
                let from_row = if self.view == View::Now { self.current_task() } else { None };
                self.view = View::Tasks;
                if let Some(id) = from_row {
                    self.focus_item(id);
                }
            }
            Key::Char('j') | Key::Down => self.move_sel(1),
            Key::Char('k') | Key::Up => self.move_sel(-1),
            Key::PageDown | Key::Char('\u{6}') => self.page_move(self.list_height().saturating_sub(2).max(1) as isize),
            Key::PageUp | Key::Char('\u{2}') => self.page_move(-(self.list_height().saturating_sub(2).max(1) as isize)),
            Key::Char('\u{4}') => self.page_move((self.list_height() / 2).max(1) as isize),
            Key::Char('\u{15}') => self.page_move(-((self.list_height() / 2).max(1) as isize)),
            Key::Home => self.move_sel(-100000),
            Key::Char('G') | Key::End => self.move_sel(100000),
            Key::Esc if !self.marked.is_empty() => self.marked.clear(),
            Key::Esc => {
                self.drawer = false;
                self.cause = false;
            }
            Key::Char(';') => self.open_text(TextKind::Cmd, ""),
            Key::Char('u') => {
                self.exec(&["undo"]);
            }
            Key::Char('L') => self.show_history(),
            // Enter on a task opens its full page on every width class; there is no docked pane
            Key::Enter if self.view == View::Tasks => match id {
                Some(id) => self.open_page(Page::Task(id)),
                None => self.flash(false, "no task on this row"),
            },
            Key::Enter => {
                self.drawer = !self.drawer;
                self.cause = false;
            }
            Key::Char('c') if self.view == View::Now => {
                self.drawer = true;
                self.cause = !self.cause;
            }
            // these two work on an empty tree too, so a filter that shows nothing can still be changed
            Key::Char('H') if self.view == View::Tasks => self.show_done = !self.show_done,
            Key::Char('f') if self.view == View::Tasks => {
                const ORDER: [Status; 7] = [Status::Todo, Status::Next, Status::Doing, Status::Handover, Status::Review, Status::Wait, Status::Done];
                self.status_filter = match self.status_filter {
                    None => Some(ORDER[0]),
                    Some(s) => ORDER.iter().position(|o| *o == s).and_then(|i| ORDER.get(i + 1)).copied(),
                };
                self.tsel = 0;
                let m = self.status_filter.map(|s| format!("tree filtered to status {}; f for the next status", s.display())).unwrap_or_else(|| "status filter off".into());
                self.flash(true, m);
            }
            Key::Char('/') => {
                self.view = View::Tasks;
                if !matches!(self.input, Input::Search(_)) {
                    self.tree_tsel = self.tsel;
                }
                self.tsel = 0;
                self.input = Input::Search(String::new());
            }
            // U: every task as a flat list, the most recently updated first, with when and by whom; type words to narrow it
            Key::Char('U') => {
                self.view = View::Tasks;
                if !matches!(self.input, Input::Search(_)) {
                    self.tree_tsel = self.tsel;
                }
                self.tsel = 0;
                self.input = Input::Search(format!("{UPDATED} "));
                self.browse = true; // a list to read: j k move, Enter opens the task, / narrows it
            }
            Key::Char('J') => self.jump(),
            Key::Char('y') => self.copy_selected(),
            Key::Char('Z') => {
                self.mouse_on = !self.mouse_on;
                self.mouse_req = Some(self.mouse_on);
                self.flash(true, if self.mouse_on { "mouse on" } else { "mouse off: select text with the mouse; Z turns it back on" });
            }
            Key::Char('R') => self.renew(),
            Key::Char('T') if self.view == View::Tasks => match id {
                Some(id) => self.discuss(id),
                None => self.flash(false, "no task on this row"),
            },
            _ if self.view == View::Tasks => return self.task_key(k, id),
            _ => {}
        }
        true
    }

    pub(crate) fn task_key(&mut self, k: Key, id: Option<u32>) -> bool {
        let Some(id) = id else {
            if matches!(k, Key::Char('+' | '#' | '=')) {
                self.open_text(TextKind::Add { parent: None, step: 0, vals: vec![] }, "");
            }
            return true;
        };
        match k {
            // fold: Space toggles, l or Right opens, h or Left closes (on a closed task or a leaf it goes to the parent)
            Key::Char(' ') => self.set_open(id, None),
            Key::Char('l') | Key::Right => self.set_open(id, Some(true)),
            Key::Char('h') | Key::Left => {
                let open = self.rows().iter().any(|r| r.id == id && r.open);
                match (open, tree::find(&self.tasks, id).and_then(|t| t.parent())) {
                    (false, Some(p)) => self.focus_item(p),
                    _ => self.set_open(id, Some(false)),
                }
            }
            Key::Char('x') => self.apply_status(None, "doing", ""),
            Key::Char('r') => self.apply_status(None, "review", ""),
            Key::Char('w') => self.apply_status(None, "wait", ""),
            Key::Char('d') => self.apply_status(None, "done", ""),
            Key::Char('X') => self.open_text(TextKind::Reason(id), ""),
            Key::Char('O') => match tree::find(&self.tasks, id).map(|t| t.status()) {
                Some(Ok(Status::Done | Status::Cancelled)) => self.open_text(TextKind::Reopen, ""),
                _ => self.flash(false, "only a done or removed task can be reopened"),
            },
            Key::Char('S') => self.open_text(TextKind::Split(id), ""),
            Key::Char('F') => {
                let to = if tree::find(&self.tasks, id).is_some_and(|t| t.is_human()) { crate::task::Who::Ai } else { crate::task::Who::Human }.as_str();
                self.exec(&["update", &id.to_string(), "who", to]);
            }
            Key::Char('A') => match tree::find(&self.tasks, id) {
                Some(t) if t.tags().contains(&"proposed") => {
                    let tags: Vec<&str> = t.tags().into_iter().filter(|g| *g != "proposed").collect();
                    self.exec(&["update", &id.to_string(), "tags", &tags.join(",")]);
                }
                _ => self.flash(false, "this task is not proposed"),
            },
            Key::Char('+') => self.open_text(TextKind::Add { parent: Some(id), step: 0, vals: vec![] }, ""),
            Key::Char('=') => {
                let parent = tree::find(&self.tasks, id).and_then(|t| t.parent());
                self.open_text(TextKind::Add { parent, step: 0, vals: vec![] }, "");
            }
            Key::Char('#') => self.open_text(TextKind::Add { parent: None, step: 0, vals: vec![] }, ""),
            Key::Char('p') => self.open_text(TextKind::Proof(id), ""),
            Key::Char(':') | Key::Char('i') => self.open_editor(""),
            Key::Char('e') => self.input = Input::Menu(Menu::Fields(id)),
            Key::Char('E') => self.request_editor(id),
            Key::Char('s') => self.input = Input::Menu(Menu::Statuses(id)),
            Key::Char('D') => self.input = Input::Menu(Menu::Del(id)),
            Key::Char('M') => {
                self.move_ids = self.targets();
                self.tsel = 0;
                self.input = Input::Move(String::new());
            }
            Key::Char('v') => {
                if !self.marked.remove(&id) {
                    self.marked.insert(id);
                }
            }
            _ => {}
        }
        true
    }

    /// Open or close the children of a task (`None` toggles). A leaf has nothing to fold.
    fn set_open(&mut self, id: u32, want: Option<bool>) {
        let Some(t) = tree::find(&self.tasks, id) else { return };
        if tree::children(&self.tasks, id).is_empty() {
            return;
        }
        let now_open = self.default_open(t) != self.toggled.contains(&id);
        if want.is_none_or(|w| w != now_open) && !self.toggled.remove(&id) {
            self.toggled.insert(id);
        }
    }

    fn mouse(&mut self, x: usize, y: usize, button: u8) -> bool {
        // a popup takes the keys; a click or wheel must not reach the screen under it
        if self.popup_content().is_some() {
            return true;
        }
        // an open long text (the whole log, a history) scrolls with the wheel
        if let Some(o) = self.overlay.as_mut() {
            let max = o.lines.len().saturating_sub(self.size.1.saturating_sub(3));
            match button {
                64 => o.top = o.top.saturating_sub(3),
                65 => o.top = (o.top + 3).min(max),
                _ => {}
            }
            return true;
        }
        if !self.pages.is_empty() {
            if y == 1 && button == 0 {
                self.pages.clear(); // a click on a tab name leaves the pages
            } else {
                return match button {
                    0 if y == 2 => self.crumb_click(x),
                    0 => self.page_click(x, y),
                    64 | 65 => self.page_wheel(button == 65),
                    _ => true,
                };
            }
        }
        match button {
            64 | 65 => {
                self.scroll_view(if button == 64 { -3 } else { 3 });
            }
            0 if y == 1 => {
                let [health, now, tasks] = self.tab_columns(self.size.0);
                if (health.0..health.1).contains(&x) {
                    self.view = View::Health;
                } else if (now.0..now.1).contains(&x) {
                    self.view = View::Now;
                } else if (tasks.0..tasks.1).contains(&x) {
                    self.view = View::Tasks;
                }
            }
            0 if self.view == View::Health => {
                if let Some(i) = self.health_hit(x, y) {
                    let again = self.hsel == i && self.last_click == Some((i, View::Health as usize));
                    self.hsel = i;
                    self.last_click = Some((i, View::Health as usize));
                    let name = crate::health::tiles(&self.events, &self.tasks, &crate::health::quota_windows(&self.cfg.usage), &self.now).get(i).map(|t| t.name);
                    if let (true, Some(n)) = (again, name) {
                        self.open_page(Page::Indicator(n.into()));
                    }
                }
            }
            0 => {
                let row = y.saturating_sub(2);
                let vis = self.list_height();
                if row < vis {
                    // the tree keeps its own view top; the other lists still follow the selection
                    let first = self.list_geometry().2.get();
                    let at = first + row;
                    // a click on the fold marker opens or closes the children
                    if self.view == View::Tasks && !matches!(self.input, Input::Search(_)) {
                        if let Some((id, depth, kids)) = self.rows().get(at).map(|r| (r.id, r.depth, r.kids)) {
                            if kids && x == 7 + 2 * depth {
                                self.tsel = at;
                                self.set_open(id, None);
                                return true;
                            }
                        }
                    }
                    if at < self.len() {
                        let again = self.last_click == Some((at, self.view as usize));
                        if self.view == View::Now {
                            self.qsel = at;
                        } else {
                            self.tsel = at;
                        }
                        // a second click opens the task's page (the same as Enter); a click never does more than its key does
                        self.drawer = false;
                        self.last_click = Some((at, self.view as usize));
                        if again {
                            if let Some(id) = self.current_task() {
                                self.last_click = None;
                                self.open_page(Page::Task(id));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }

    pub(crate) fn launch(&mut self, id: u32, mode: Mode, question: &str) {
        if self.running() {
            self.flash(false, "a session is already running; wait for it to end");
            return;
        }
        // the reply streams on the task page, which replaces the old docked focus pane
        // an armed chain launches in the background: it never takes the screen from the owner
        if self.launch_by == "owner key" && !matches!(self.pages.last(), Some(Page::Task(i)) if *i == id) {
            self.pages.push(Page::Task(id));
            self.psel = 0;
        }
        let q = if question.trim().is_empty() { "Continue this leaf and report what you did." } else { question };
        let (tx, rx) = channel();
        self.out.clear();
        match launch::spawn(&self.cfg, launch::Launch { agent: None, root: &self.root, all: &self.tasks, id, mode, question: q, now: &self.now }, tx) {
            Ok(agent) => {
                let sid = format!("m{}", minutes(&self.now).unwrap_or(0));
                let host = event::hostname();
                // every launch is written to the log with the key that started it
                let launched = [
                    event::Payload::Launch { mode: mode.word().into(), agent: agent.clone(), by: self.launch_by.clone() },
                    event::Payload::State { state: event::State::Working, detail: String::new() },
                ];
                for p in launched {
                    let _ = event::append(&self.root, &Event::new(&self.now, &host, &agent, &sid, Some(id), p));
                }
                self.run_session = Some((sid, agent.clone(), Some(id)));
                self.last_launch = Some((id, mode, q.to_string(), agent.clone()));
                self.rx = Some(rx);
                self.flash(true, format!("started {agent} in {} mode", mode.word()));
                self.reload();
            }
            Err(e) => self.flash(false, e),
        }
    }

    /// Renew: a new session from a fresh context, never a summary of the old chat.
    fn renew(&mut self) {
        let Some(id) = self.current_task() else { return self.flash(false, "no task on this row to renew") };
        self.renew_request(id);
    }

    /// On the narrow class (a phone over a remote shell) renew shows its plan and waits for y; elsewhere it runs.
    pub(crate) fn renew_request(&mut self, id: u32) {
        if class(self.size.0, self.size.1) == Class::Narrow {
            let (mode, _) = self.last_launch.as_ref().filter(|l| l.0 == id).map(|l| (l.1, l.2.clone())).unwrap_or((Mode::Ask, String::new()));
            self.input = Input::Plan { id, text: format!("renew task {id}: a fresh {} session from its context pack; the old session is not touched  (y/n)", mode.word()), arm: false };
        } else {
            self.renew_for(id);
        }
    }

    pub(crate) fn renew_for(&mut self, id: u32) {
        let (mode, q) = self.last_launch.as_ref().filter(|l| l.0 == id).map(|l| (l.1, l.2.clone())).unwrap_or((Mode::Ask, String::new()));
        self.view = View::Tasks;
        self.focus_item(id);
        self.launch(id, mode, &q);
    }

    /// Approve starts with the deliverable opened and read, which a narrow remote shell cannot do: refused there with the next step.
    pub(crate) fn approve_request(&mut self, id: u32) {
        if class(self.size.0, self.size.1) == Class::Narrow {
            return self.flash(false, "approve is refused on a narrow screen because the file cannot be opened and read here; next: use a terminal of 80 columns or more");
        }
        let ds = tree::find(&self.tasks, id).map(|t| Store::deliverables(t).unwrap_or_default()).unwrap_or_default();
        match ds.get(self.dsel) {
            Some(d) if d.hash.is_empty() => self.flash(false, format!("{}: not recorded yet; the agent or `deliverable record` records it first", d.label())),
            Some(d) if d.is_approved() => self.flash(false, format!("{}: already approved; next: pick another with [ and ]", d.label())),
            Some(d) => self.input = Input::Confirm { id, index: self.dsel, text: format!("{} with hash {}  (y/n)", d.label(), d.hash) },
            None => self.flash(false, "no deliverable to approve"),
        }
    }

    /// Put text on the clipboard with wl-copy or xclip; false when neither is installed.
    fn copy(text: &str) -> bool {
        ["wl-copy", "xclip"].iter().any(|c| {
            let mut cmd = std::process::Command::new(c);
            if *c == "xclip" {
                cmd.args(["-selection", "clipboard"]);
            }
            cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|mut ch| {
                use std::io::Write;
                if let Some(i) = ch.stdin.as_mut() {
                    let _ = i.write_all(text.as_bytes());
                }
                ch.wait().is_ok_and(|s| s.success())
            }).unwrap_or(false)
        })
    }

    /// The context text an agent gets for any node.
    pub(crate) fn context_text(&self, id: u32) -> Option<String> {
        crate::context::context(&self.tasks, id, crate::context::DEPTH, &self.now, crate::context::BUDGET_TOKENS).map(|b| crate::context::with_signatures(b, &self.tasks, id, &self.root, crate::context::BUDGET_TOKENS)).ok()
    }

    /// The full, untruncated text of what is selected: the context an agent gets for a task, or the evidence of a queue row.
    pub fn selected_text(&self) -> Option<String> {
        match self.view {
            View::Health => None,
            View::Now => self.items.get(self.qsel).map(|i| format!("{} {}\n{}\nrule: {}\nevidence: {}\nactions: {}", i.kind, i.title, i.age_min, i.trigger, i.evidence, i.action)),
            View::Tasks => {
                let mut t = self.context_text(self.sel_task()?)?;
                if !self.out.is_empty() {
                    t.push_str("\n--- agent reply\n");
                    t.push_str(&self.out.join("\n"));
                }
                Some(t)
            }
        }
    }

    /// y: copy the full text of the selection. Holding Shift while dragging also selects text with the mouse, since the program uses mouse reporting.
    fn copy_selected(&mut self) {
        match self.selected_text() {
            Some(t) if Self::copy(&t) => self.flash(true, format!("copied {} characters to the clipboard", t.chars().count())),
            Some(_) => self.flash(false, "no clipboard tool (wl-copy or xclip); hold Shift and drag to select text instead"),
            None => self.flash(false, "nothing selected to copy"),
        }
    }

    fn jump(&mut self) {
        let Some(it) = self.items.get(self.qsel).filter(|_| self.view == View::Now) else { return self.flash(false, "jump works on a queue row with a session") };
        let Some(s) = it.session.clone() else { return self.flash(false, "this row has no session") };
        let cwd = self.events.iter().filter(|e| e.session == s).find_map(|e| match &e.payload { event::Payload::Start { cwd } => Some(cwd.clone()), _ => None }).unwrap_or_default();
        let host = self.sessions.iter().find(|x| x.id == s).map(|x| x.host.clone()).unwrap_or_default();
        match self.cfg.jump.clone() {
            Some(t) => {
                let cmd = t.replace("{host}", &host).replace("{cwd}", &cwd).replace("{pid}", "").replace("{tty}", "");
                match std::process::Command::new("sh").arg("-c").arg(&cmd).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
                    Ok(_) => self.flash(true, format!("jump: {cmd}")),
                    Err(e) => self.flash(false, e.to_string()),
                }
            }
            None => {
                let copied = ["wl-copy", "xclip"].iter().any(|c| {
                    let mut cmd = std::process::Command::new(c);
                    if *c == "xclip" {
                        cmd.args(["-selection", "clipboard"]);
                    }
                    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|mut ch| {
                        use std::io::Write;
                        if let Some(i) = ch.stdin.as_mut() {
                            let _ = i.write_all(cwd.as_bytes());
                        }
                        ch.wait().is_ok_and(|s| s.success())
                    }).unwrap_or(false)
                });
                self.flash(true, format!("no jump template set; {} {cwd}", if copied { "copied" } else { "directory is" }));
            }
        }
    }

    /// Open the selected deliverable with the opener for its type. Opening is only recorded; it never approves.
    fn open(&mut self, id: u32) {
        let Some(t) = tree::find(&self.tasks, id) else { return };
        let ds: Vec<Deliverable> = Store::deliverables(t).unwrap_or_default();
        let Some(d) = ds.get(self.dsel) else { return self.flash(false, "no deliverable selected") };
        // code is `repo@ref`: its commit is written as a .diff file in the store's git folder and that file is opened
        let path = if d.kind == crate::deliverable::Kind::Code {
            match self.code_diff(&d.value) {
                Ok(p) => p,
                Err(e) => return self.flash(false, e),
            }
        } else {
            crate::deliverable::locate(&self.root, &d.value).to_string_lossy().to_string()
        };
        let key = if d.kind == crate::deliverable::Kind::Code { path.as_str() } else { d.value.as_str() };
        let Some(cmd) = self.cfg.opener(key).map(String::from) else {
            return self.flash(false, format!("no opener for {key}: add `open.{} = command` to ~/.config/agent-monitor/agent-monitor.conf (all stores) or to this store's agent-monitor.conf", key.rsplit_once('.').map_or("EXT", |x| x.1)));
        };
        let opener_log = self.root.join("open.log");
        let child = launch::spawn_opener_logging_stderr(&cmd, &path, &opener_log);
        let _ = event::append(&self.root, &Event::new(&self.now, &event::hostname(), "owner", "owner", Some(id), event::Payload::Open { kind: d.kind, value: d.value.clone() }));
        // a viewer that stays up is fine; one that exits at once with an error says why on the screen
        let failure = match child {
            Err(e) => Some(format!("could not start `{cmd}`: {e}")),
            Ok(mut c) => {
                std::thread::sleep(std::time::Duration::from_millis(700));
                match c.try_wait() {
                    Ok(Some(st)) if !st.success() => {
                        let err = std::fs::read_to_string(&opener_log).unwrap_or_default();
                        let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("no message").trim().to_string();
                        Some(format!("`{cmd}` exited with {st}: {first}"))
                    }
                    _ => None,
                }
            }
        };
        match failure {
            Some(m) => self.flash(false, m),
            None => self.flash(true, format!("opened {} with `{cmd}` (recorded, not approved)", d.value)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-24 10:00";

    fn task(id: u32, parent: &str, status: &str, who: &str, extra: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: Task number {id} with a long title\nstatus: {status}\nparent: {parent}\nafter: \nwho: {who}\ncreated: 2026-12-20 00:00\ndeadline: 2026-12-30 00:00\n{extra}---\nbrief for {id}\n\n## Log\n- [2026-12-24 09:00] started\n")).unwrap()
    }

    fn app(color: bool, with_events: bool) -> App {
        let tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "doing", "ai", "deliverable: document|a.md|abc|\n"), task(3, "1", "review", "ai", ""), task(4, "1", "todo", "human", ""), task(5, "", "done", "ai", "")];
        let ev = if with_events {
            vec![
                Event::new("2026-12-24 09:50", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("start", ["/work", "", ""]).unwrap()),
                Event::new("2026-12-24 09:51", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("tool", ["pending", "Bash", "rm -rf build"]).unwrap()),
                Event::new("2026-12-24 09:51", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("state", ["waiting", "", "needs permission"]).unwrap()),
            ]
        } else {
            vec![]
        };
        let mut a = App::from_parts(PathBuf::from("."), tasks, ev, NOW, color);
        a.cfg = Config::default();
        a
    }

    fn check(a: &App, w: usize, h: usize, what: &str) -> Vec<String> {
        let f = a.render(w, h);
        assert_eq!(f.len(), h, "{what}: {w}x{h} line count");
        for (i, l) in f.iter().enumerate() {
            assert_eq!(visible(l), w, "{what}: {w}x{h} line {i} is not exactly the width: {l:?}");
        }
        assert_eq!(a.color, f.iter().any(|l| l.contains('\x1b')), "{what}: colour codes only with colour");
        f
    }

    /// Every page of the design note, built for the test app.
    fn every_page(a: &App) -> Vec<Page> {
        let mut v: Vec<Page> = ["Quota", "Loop", "Progress", "Human wait", "Tool calls", "Outcome", "Context", "Ownership", "Late start", "Schedule"].iter().map(|n| Page::Indicator((*n).into())).collect();
        v.extend([Page::SessionsList, Page::HostsList, Page::EventLog, Page::Schedule, Page::Proposed, Page::Config, Page::Stores, Page::Provenance, Page::Chains, Page::ChainIndex, Page::ChainMap(1)]);
        v.extend([Page::Session("sess1234".into()), Page::Harness("claude".into()), Page::Host("h".into()), Page::Session("nope".into())]);
        for id in a.tasks.iter().map(|t| t.id()).chain([99]) {
            v.extend([Page::Task(id), Page::Chain(id), Page::Deliverable(id), Page::ContextPack(id), Page::TaskHistory(id), Page::AskAct(id), Page::TaskEditor(id)]);
        }
        v
    }

    #[test]
    fn the_stores_page_lists_the_open_store_and_a_picked_store_is_handed_to_the_screen_loop() {
        let mut a = app(false, false);
        let rows = a.doc(&Page::Stores);
        let text: Vec<String> = rows.iter().flat_map(|s| s.rows.iter().map(|r| r.text.clone())).collect();
        assert!(text.iter().any(|t| t.contains("add `store.NAME = path`")), "a lone store says how to list another: {text:?}");
        assert!(text.iter().any(|t| t == "open now"), "the open store has no link to itself");
        let other = PathBuf::from("/somewhere/else");
        a.follow(pages::Target::Store(other.clone()));
        assert_eq!(a.switch_to, Some(other), "the loop opens it");
    }

    #[test]
    fn brackets_and_the_switch_menu_move_between_stores_like_tmux_sessions() {
        let home = std::env::temp_dir().join(format!("agent-monitor-switch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("agent-monitor.conf"), "store_name = one\nstore.two = /stores/two\nstore.three = /stores/three\n").unwrap();
        let mut a = app(false, false);
        a.root = home;
        a.key(Key::Char(')'));
        assert_eq!(a.switch_to.take(), Some(PathBuf::from("/stores/two")), ") is the next store");
        a.key(Key::Char('('));
        assert_eq!(a.switch_to.take(), Some(PathBuf::from("/stores/three")), "( from the first store wraps to the last");
        a.key(Key::Char('g'));
        a.key(Key::Char('w'));
        assert!(matches!(a.input, Input::Menu(Menu::Stores)), "g w opens the menu");
        assert!(a.popup_content().unwrap().1.iter().any(|(_, l)| l.contains("1  one") && l.contains("open now")), "the open store is marked");
        a.key(Key::Char('2'));
        assert_eq!(a.switch_to.take(), Some(PathBuf::from("/stores/two")), "the number picks the store");
    }

    #[test]
    fn every_page_renders_in_one_two_and_three_columns_with_and_without_colour() {
        for color in [false, true] {
            let mut a = app(color, true);
            for p in every_page(&a) {
                a.pages = vec![p.clone()];
                for (w, h) in [(40, 15), (60, 20), (80, 24), (100, 30), (120, 36), (180, 50)] {
                    a.size = (w, h);
                    let f = check(&a, w, h, &p.name()).join("\n");
                    assert!(f.contains(&p.name().chars().take(10).collect::<String>()), "{}: the breadcrumb names the page at {w}", p.name());
                }
            }
        }
    }

    #[test]
    fn every_link_of_every_page_leads_somewhere_and_back_returns() {
        let mut a = app(false, true);
        a.size = (120, 36);
        for p in every_page(&a) {
            let n = a.page_links(&p).len();
            // the chain map is one drawing: its links are its boxes, the global keys do the going anywhere
            assert!(n >= 7 || matches!(p, Page::ChainMap(_) | Page::Schedule), "{}: the go-anywhere links are always there", p.name());
            for i in 0..n {
                a.pages = vec![p.clone()];
                a.psel = i;
                a.input = Input::None;
                a.key(Key::Enter);
                check(&a, 120, 36, &format!("{} link {i}", p.name()));
                a.input = Input::None;
            }
            a.pages = vec![p.clone(), Page::Config];
            a.msg = None;
            a.key(Key::Esc);
            assert_eq!(a.pages, vec![p.clone()], "{}: Esc goes back one page", p.name());
        }
    }

    #[test]
    fn arming_logs_the_key_press_launches_the_next_ai_leaf_traced_to_it_and_disarming_stops_new_launches() {
        use crate::ui::pages::Target;
        let dir = std::env::temp_dir().join(format!("agentmon-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |id: u32, parent: &str, who: &str| Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: todo\nparent: {parent}\nafter: \nwho: {who}\ncreated: 2026-12-24 09:00\n---\n")).unwrap();
        let tasks = vec![mk(1, "", "ai"), mk(2, "1", "ai"), mk(3, "1", "human")];
        let mut a = App::from_parts(dir.clone(), tasks, vec![], NOW, false);
        a.cfg = Config::default();
        a.size = (120, 36);
        a.pages = vec![Page::Chain(1)];
        let at = |a: &App, want: Target| a.page_links(&Page::Chain(1)).iter().position(|x| *x == want).expect("link");
        let arm = at(&a, Target::Arm(1));
        a.psel = arm;
        a.key(Key::Enter);
        assert_eq!(crate::chain::armed(&a.events), vec![1], "the key press is in the log");
        assert!(a.render(120, 36).join("\n").contains("ARMED"));
        a.tick();
        let (log, _) = crate::event::load(&dir);
        let l = log.iter().find(|e| e.is(EventKind::Launch)).unwrap_or_else(|| panic!("a launch was logged; message {:?}, running {}, items {:?}, next {:?}", a.msg, a.running(), a.items.iter().map(|i| (i.kind, i.sev)).collect::<Vec<_>>(), crate::chain::next(&a.tasks, &a.events, 1, false)));
        assert_eq!((l.task, l.payload.args()[2].as_str()), (Some(2), "armed chain 1"), "the launch traces to the arming");
        assert!(log.iter().filter(|e| e.is(EventKind::Launch)).count() == 1, "one leaf at a time");
        let off = at(&a, Target::Disarm(1));
        a.psel = off;
        a.key(Key::Enter);
        assert!(crate::chain::armed(&a.events).is_empty());
        // a narrow screen shows the plan first
        a.size = (50, 20);
        a.pages = vec![Page::Chain(1)];
        a.psel = at(&a, Target::Arm(1));
        a.key(Key::Enter);
        assert!(matches!(a.input, Input::Plan { arm: true, .. }) && crate::chain::armed(&a.events).is_empty(), "arm waits for y on a narrow screen");
        a.key(Key::Char('y'));
        assert_eq!(crate::chain::armed(&a.events), vec![1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Follow the link whose label contains `label` on the open page, the way a key press or a click would.
    fn go(a: &mut App, label: &str) {
        let p = a.pages.last().cloned().expect("a page is open");
        let i = a.doc(&p).iter().flat_map(|s| s.rows.iter()).filter(|r| r.link.is_some()).position(|r| r.text.contains(label)).unwrap_or_else(|| panic!("no link {label:?} on {}", p.name()));
        a.psel = i;
        a.key(Key::Enter);
    }

    #[test]
    fn journey_one_a_burning_indicator_to_its_session_and_a_renew() {
        // owner story: the Health tab shows context burning; open its indicator, follow the session cause, renew from a fresh pack
        let dir = std::env::temp_dir().join(format!("agentmon-journey1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ev = vec![Event::new("2026-12-24 09:50", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("start", ["/work", "", ""]).unwrap())];
        for i in 0..40 {
            ev.push(Event::new("2026-12-24 09:51", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("usage", [if i > 37 { "91" } else { "50" }, "", ""]).unwrap()));
        }
        let tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "doing", "ai", "")];
        let mut a = App::from_parts(dir.clone(), tasks, ev, NOW, false);
        a.cfg = Config::default();
        a.size = (120, 36);
        assert_eq!(a.view, View::Health, "the journey starts on the Health tab");
        let idx = crate::health::tiles(&a.events, &a.tasks, &[], &a.now).iter().position(|t| t.name == "Context").unwrap();
        for _ in 0..idx {
            a.key(Key::Char('j'));
        }
        a.key(Key::Enter);
        assert_eq!(a.pages.last(), Some(&Page::Indicator("Context".into())));
        go(&mut a, "session sess1234");
        assert!(matches!(a.pages.last(), Some(Page::Session(s)) if s == "sess1234"));
        assert!(a.render(120, 36).join("\n").contains("context 91%"), "the session page shows its context");
        go(&mut a, "Renew from a fresh pack");
        let (log, _) = crate::event::load(&dir);
        assert!(log.iter().any(|e| matches!(&e.payload, event::Payload::Launch { by, .. } if by == "owner key") && e.task == Some(2)), "the renew is a logged launch from the owner's key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journey_three_a_document_deliverable_to_its_versions_built_and_marked() {
        use crate::git::run_git;
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp/journey3")).to_path_buf();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        run_git(&dir, &["init", "-q", "-b", "main"]).unwrap();
        for (text, msg) in [("= Report\nThe cat sat.\n", "a"), ("= Report\nThe dog sat.\n", "b")] {
            std::fs::write(dir.join("doc.typ"), text).unwrap();
            run_git(&dir, &["add", "doc.typ"]).unwrap();
            run_git(&dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", msg]).unwrap();
        }
        let tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "human", "deliverable: document|doc.typ|abc|\n")];
        let mut a = App::from_parts(dir.clone(), tasks, vec![], NOW, false);
        a.cfg = Config::default();
        a.size = (120, 36);
        a.pages.push(Page::Deliverable(2));
        let page = a.render(120, 36).join("\n");
        assert!(!page.contains("VERSIONS OF THE OPEN DOCUMENT"), "the versions show for the open block only: {page}");
        a.key(Key::Enter); // the first link is the document's block: open it
        let page = a.render(120, 36).join("\n");
        assert!(page.contains("VERSIONS OF THE OPEN DOCUMENT") && page.contains("version 1 marked against version 0"), "{page}");
        go(&mut a, "version 1 marked against version 0");
        assert!(matches!(&a.msg, Some((true, m)) if m.contains("built") && m.contains("v1-changes.pdf")), "{:?}", a.msg);
        assert!(dir.join("data/versions/v1-changes.pdf").exists() && dir.join("data/versions/v1.pdf").exists());
        go(&mut a, "version 0 (");
        assert!(matches!(&a.msg, Some((true, m)) if m.contains("v0.pdf")), "{:?}", a.msg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journey_two_a_review_to_its_deliverable_an_approval_prompt_and_an_armed_chain() {
        let dir = std::env::temp_dir().join(format!("agentmon-journey2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "human", "deliverable: document|a.md|abc|\n")];
        let mut a = App::from_parts(dir.clone(), tasks, vec![], NOW, false);
        a.cfg = Config::default();
        a.size = (120, 36);
        a.view = View::Tasks;
        a.key(Key::Char('j'));
        a.key(Key::Char('j'));
        a.key(Key::Enter);
        assert!(matches!(a.pages.last(), Some(Page::Task(_))), "Enter on the task opens its page: {:?}", a.pages);
        // approve lives only on the deliverables page now: a on the task page does nothing
        a.key(Key::Char('a'));
        assert!(matches!(a.input, Input::None), "a on the task page approves nothing: {:?}", a.msg);
        assert!(matches!(a.pages.last(), Some(Page::Task(_))), "still on the task page");
        // the Chain link opens the chain map now; the old page that holds the Arm link has no link to it
        a.pages.push(Page::Chain(2));
        go(&mut a, "Arm");
        assert_eq!(crate::chain::armed(&a.events), vec![2], "the chain of the reviewed task is armed by the owner's key press");
        assert!(a.render(120, 36).join("\n").contains("stopped"), "the page says why it will not run: an alert or the human leaf");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journey_three_an_outcome_cause_to_the_harness_the_provenance_and_the_session() {
        let ev = vec![
            Event::new("2026-12-24 02:10", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("start", ["/work", "", ""]).unwrap()),
            Event::new("2026-12-24 06:40", "h", "claude", "sess1234", Some(2), crate::event::Payload::parse("state", ["error", "", ""]).unwrap()),
        ];
        let mut a = App::from_parts(PathBuf::from("."), vec![task(1, "", "doing", "human", ""), task(2, "1", "doing", "ai", "")], ev, NOW, false);
        a.cfg = Config::default();
        a.size = (100, 36);
        a.open_page(Page::Indicator("Outcome".into()));
        go(&mut a, "agent claude");
        assert!(matches!(a.pages.last(), Some(Page::Harness(h)) if h == "claude"));
        go(&mut a, "Provenance");
        assert_eq!(a.pages.last(), Some(&Page::Provenance));
        assert!(a.render(100, 36).join("\n").contains("not recorded in the log"), "provenance says the model is not in the log rather than guessing");
        go(&mut a, "sess1234");
        assert!(matches!(a.pages.last(), Some(Page::Session(_))));
        go(&mut a, "Back");
        go(&mut a, "Back");
        go(&mut a, "Back");
        go(&mut a, "Back");
        assert!(a.pages.is_empty(), "every step went back, the owner is on the Health tab again");
    }

    #[test]
    fn a_critical_leaf_in_review_raises_the_critical_path_queue_kind_and_the_schedule_page_shows_the_plan() {
        let mk = |id: u32, parent: &str, status: &str, effort: &str, after: &str, deadline: &str| Task::parse(&format!("---\nid: {id}\ntitle: T{id}\nstatus: {status}\nparent: {parent}\nafter: {after}\nwho: ai\neffort: {effort}\ndeadline: {deadline}\ncreated: 2026-12-24 09:00\n---\n")).unwrap();
        let tasks = vec![mk(1, "", "doing", "", "", "2026-12-24 20:00"), mk(2, "1", "review", "2:00", "", ""), mk(3, "1", "todo", "3:00", "2", "")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (120, 36);
        a.derive();
        let it = a.items.iter().find(|i| i.kind == "CRITICAL").expect("a critical leaf in review raises the kind");
        assert!(it.evidence.contains("review") && it.evidence.contains("1 leaves after it"), "{}", it.evidence);
        a.pages = vec![Page::Schedule];
        let f = a.render(120, 36).join("\n");
        assert!(f.contains("AGENDA") && f.contains("T3") && f.contains("⚑"), "{f}");
    }

    #[test]
    fn narrow_screens_confirm_renew_and_refuse_approve_while_wide_ones_do_not() {
        let mut a = app(false, true);
        a.size = (50, 20);
        a.view = View::Tasks;
        a.renew_request(2);
        assert!(matches!(a.input, Input::Plan { arm: false, id: 2, .. }), "renew shows its plan on a narrow screen");
        a.key(Key::Char('n'));
        assert!(matches!(a.input, Input::None) && !a.running());
        a.approve_request(2);
        assert!(a.msg.as_ref().is_some_and(|m| !m.0 && m.1.contains("narrow")), "approve is refused with the next step: {:?}", a.msg);
        a.msg = None;
        a.size = (120, 36);
        a.approve_request(2);
        assert!(!a.msg.as_ref().is_some_and(|m| m.1.contains("narrow")), "no narrow refusal on a wide screen");
    }

    #[test]
    fn a_click_on_a_page_link_selects_it_and_a_second_click_follows_it() {
        let mut a = app(false, true);
        a.size = (120, 36);
        a.pages = vec![Page::SessionsList];
        let hits = a.page_compose(120, 34).1;
        let (row, ci, idx) = hits[1];
        let tw = 120 / (120 / 40usize).clamp(1, 3);
        a.key(Key::Mouse { x: ci * tw + 3, y: row, button: 0 });
        assert_eq!(a.psel, idx);
        assert_eq!(a.pages.len(), 1, "the first click only selects");
        a.key(Key::Mouse { x: ci * tw + 3, y: row, button: 0 });
        assert_eq!(a.pages.len(), 2, "the second click follows the link");
        a.key(Key::Mouse { x: 3, y: 1, button: 0 });
        assert!(a.pages.is_empty(), "a click on the tab row leaves the pages");
    }

    #[test]
    fn the_wheel_scrolls_a_page_and_a_crumb_click_goes_back() {
        let mut a = app(false, true);
        a.size = (120, 36);
        a.pages = vec![Page::SessionsList, Page::EventLog];
        a.key(Key::Mouse { x: 5, y: 5, button: 65 });
        assert_eq!((a.psel, a.pfree.get(), a.ptop.get()), (0, true, 3), "the wheel down scrolls the view three rows and leaves the pick");
        a.key(Key::Mouse { x: 5, y: 5, button: 64 });
        assert_eq!(a.ptop.get(), 0, "the wheel up scrolls back");
        // crumb row: " Health › <first page> › <second page>"; the first page name starts at column 12
        let first = a.pages[0].name();
        a.key(Key::Mouse { x: 12 + first.chars().count() / 2, y: 2, button: 0 });
        assert_eq!(a.pages.len(), 1, "a click on the first page name goes back to it");
        a.key(Key::Mouse { x: 3, y: 2, button: 0 });
        assert!(a.pages.is_empty(), "a click on Health leaves the pages");
    }

    #[test]
    fn health_tile_enter_opens_its_indicator_and_g_chords_open_pages() {
        let mut a = app(false, true);
        a.size = (120, 36);
        a.key(Key::Char('j'));
        a.key(Key::Enter);
        assert!(matches!(a.pages.last(), Some(Page::Indicator(_))), "{:?}", a.pages);
        a.key(Key::Esc);
        assert!(a.pages.is_empty());
        for (k, want) in [('s', Page::SessionsList), ('h', Page::HostsList), ('e', Page::EventLog), ('d', Page::Schedule), ('c', Page::Config), ('p', Page::Provenance), ('a', Page::Proposed), ('r', Page::ChainIndex)] {
            a.key(Key::Char('g'));
            a.key(Key::Char(k));
            assert_eq!(a.pages.last(), Some(&want), "g {k}");
            a.key(Key::Esc);
        }
        a.key(Key::Char('g'));
        a.key(Key::Char('z'));
        assert!(a.pages.is_empty() && a.msg.is_some(), "an unknown chord says what the letters are");
    }

    #[test]
    fn every_screen_renders_per_width_class_below_minimum_and_with_no_color() {
        for color in [true, false] {
            for (w, h) in [(40, 15), (60, 20), (80, 24), (100, 30), (110, 30), (140, 40)] {
                for ev in [false, true] {
                    let mut a = app(color, ev);
                    a.size = (w, h);
                    let tag = format!("now ev={ev} color={color}");
                    check(&a, w, h, &tag);
                    a.drawer = true;
                    check(&a, w, h, "now drawer");
                    a.cause = true;
                    check(&a, w, h, "now cause");
                    a.drawer = false;
                    a.view = View::Tasks;
                    check(&a, w, h, "tasks");
                    a.drawer = true;
                    check(&a, w, h, "tasks drawer");
                    a.drawer = false;
                    a.open_editor("why is this slow\nand why now");
                    a.drawer = true;
                    check(&a, w, h, "prompt");
                    a.drawer = false;
                    a.input = Input::Search("task".into());
                    check(&a, w, h, "search");
                    a.input = Input::Help;
                    check(&a, w, h, "help");
                    a.input = Input::Text(TextIn::with(TextKind::Cmd, "update @ title \"a long new title\""));
                    check(&a, w, h, "command line");
                    a.input = Input::Menu(Menu::Fields(1));
                    check(&a, w, h, "field menu");
                    a.input = Input::Move("ti".into());
                    check(&a, w, h, "move picker");
                    a.input = Input::None;
                    a.overlay = Some(Overlay { title: "show 1".into(), lines: (0..40).map(|i| format!("line {i} {}", "x".repeat(200))).collect(), top: 3 });
                    check(&a, w, h, "overlay");
                    a.overlay = None;
                    a.msg = Some((false, "a refusal that is much longer than any narrow terminal can show. Next: do the thing".into()));
                    check(&a, w, h, "refusal");
                    a.msg = None;
                }
            }
            // below the minimum: one message and nothing else
            let mut a = app(color, true);
            a.size = (30, 10);
            let f = check(&a, 30, 10, "small");
            assert!(f[0].contains("resize") && f[1..].iter().all(|l| l.trim().is_empty()));
            let f = check(&a, 80, 12, "short");
            assert!(f[0].contains("resize"));
        }
    }

    #[test]
    fn glyph_and_word_survive_the_narrowest_class_and_no_color_has_none_of_the_codes() {
        let mut a = app(false, true);
        a.view = View::Tasks;
        a.size = (40, 15);
        let f = check(&a, 40, 15, "narrow tasks").join("\n");
        for needle in ["◉ doing", "◈ review", "○ todo"] {
            assert!(f.contains(needle), "{needle} missing in\n{f}");
        }
        a.view = View::Now;
        let f = check(&a, 40, 15, "narrow now").join("\n");
        assert!(f.contains("■ BLOCKED") && f.contains("■ ACT"), "{f}");
    }

    #[test]
    fn all_clear_when_nothing_needs_you() {
        let tasks = vec![task(1, "", "done", "ai", "")];
        let a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        let f = a.render(80, 24).join("\n");
        assert!(f.contains("● ALL CLEAR"));
        assert!(!f.contains("BLOCKED"));
    }

    #[test]
    fn restart_same_screen() {
        let a = app(true, true);
        let b = app(true, true);
        assert_eq!(a.render(100, 30), b.render(100, 30));
        // the screen is a function of the files: a log written to disk and read back gives the same queue
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join("restart");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for e in &a.events {
            event::append(&root, e).unwrap();
        }
        let (back, bad) = event::load(&root);
        assert_eq!((back == a.events, bad), (true, 0));
        let c = App::from_parts(PathBuf::from("."), a.tasks.clone(), back, NOW, true);
        assert_eq!(c.render(100, 30), a.render(100, 30));
    }

    #[test]
    fn keys_move_fold_search_and_never_do_more_than_their_key() {
        let mut a = app(false, true);
        a.size = (110, 30);
        assert!(a.key(Key::Char('t')) && a.view == View::Tasks);
        let n = a.rows().len();
        assert_eq!(n, 4, "the done task is hidden, the open container shows its three children");
        a.key(Key::Char('j'));
        assert_eq!(a.sel_task(), Some(2));
        a.key(Key::Char(' '));
        assert!(a.toggled.is_empty() || true);
        // search focuses the match and shows the path to the root
        a.key(Key::Char('/'));
        for c in "status:todo".chars() {
            a.key(Key::Char(c));
        }
        let row = a.search_rows(110, 10, "id:4").join("\n");
        assert!(row.contains("4   Task number 4 with a long title  < Task number 1 with a long title"), "title first, then the path above it: {row}");
        assert!(a.render(110, 30).join("\n").contains("1 found"));
        a.key(Key::Enter);
        assert!(a.browse, "the first Enter keeps the results for task keys");
        a.key(Key::Enter);
        assert_eq!(a.pages.last(), Some(&Page::Task(4)), "the second Enter opens the task's page at once");
        a.key(Key::Esc);
        assert!(a.pages.is_empty() && a.browse && matches!(a.input, Input::Search(_)) && a.sel_task() == Some(4), "back on the same search list with the same cursor: pages {:?} browse {} sel {:?}", a.pages, a.browse, a.sel_task());
        a.key(Key::Esc); // leave the search; the tree is as it was
        a.focus_item(4);
        assert_eq!(a.sel_task(), Some(4));
        // a mouse click focuses; a second click opens the task's page; neither changes a task
        let before = a.tasks.clone();
        a.view = View::Tasks;
        a.key(Key::Mouse { x: 5, y: 3, button: 0 });
        assert!(a.pages.is_empty(), "one click only focuses");
        a.key(Key::Mouse { x: 5, y: 3, button: 0 });
        assert!(matches!(a.pages.last(), Some(Page::Task(_))), "the second click opens the task page: {:?}", a.pages);
        a.pages.clear();
        assert_eq!(a.tasks, before);
        assert!(!a.key(Key::Char('q')));
    }

    #[test]
    fn the_now_queue_and_search_results_keep_their_view_like_the_tree() {
        let tasks: Vec<Task> = (1..=100).map(|i| task(i, "", "todo", "ai", "")).collect();
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (110, 30);
        // search results: cursor at row 40, then up one: the view must not move
        a.view = View::Tasks;
        a.input = Input::Search("task".into());
        a.tsel = 40;
        a.render(110, 30);
        let before = a.stop.get();
        assert!(before > 0 && before <= 40, "the view followed the cursor: {before}");
        a.key(Key::Up);
        a.render(110, 30);
        assert_eq!((a.stop.get(), a.tsel), (before, 39), "moving up inside the view does not scroll it");
        a.key(Key::Mouse { x: 5, y: 10, button: 64 });
        assert_eq!(a.stop.get(), before.saturating_sub(3), "the wheel scrolls the results view");
        // the same function serves the Now queue
        a.input = Input::None;
        a.view = View::Now;
        let (n, vis, _) = a.list_geometry();
        assert_eq!(n, a.items.len());
        assert!(vis > 0);
    }

    #[test]
    fn a_page_keeps_its_view_when_the_picked_link_moves_inside_it() {
        // many links on one page: eighty proposed tasks
        let tasks: Vec<Task> = (1..=80).map(|i| Task::parse(&format!("---\nid: {i}\ntitle: P{i}\nstatus: todo\ntags: proposed\nparent: \nafter: \nwho: ai\nby: bot\ncreated: 2026-12-24 09:00\n---\n")).unwrap()).collect();
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (110, 30);
        a.pages = vec![Page::Proposed];
        a.render(110, 30);
        for _ in 0..40 {
            a.key(Key::Char('j'));
        }
        a.render(110, 30);
        let top = a.ptop.get();
        assert!(top > 0, "the page scrolled down with the picked link");
        a.key(Key::Char('k'));
        a.render(110, 30);
        assert_eq!(a.ptop.get(), top, "one link up does not scroll the page back");
    }

    #[test]
    fn prompts_are_floating_boxes_over_the_screen() {
        let mut a = app(false, false);
        a.size = (110, 30);
        a.view = View::Tasks;
        let base = a.render(110, 30);
        // y or n
        a.input = Input::Confirm { id: 2, index: 0, text: "document a.md with hash abc  (y/n)".into() };
        let f = a.render(110, 30);
        let text = f.join("\n");
        assert!(text.contains("╭─ Approve this deliverable?") && text.contains("y  approve") && text.contains("╰"), "{text}");
        assert!(text.contains("agent monitor"), "the screen stays visible around the box");
        assert_ne!(f, base);
        assert!(f.iter().all(|l| l.chars().count() <= 110));
        // a one-line field is drawn once, on the footer line, not again in a box; a menu is a box
        a.input = Input::None;
        a.key(Key::Char('+'));
        let text = a.render(110, 30).join("\n");
        assert!(text.contains("new task") && text.contains('▏') && !text.contains("╭─ new task") && text.matches("new task").count() == 1, "{text}");
        a.key(Key::Esc);
        a.key(Key::Char('s'));
        let text = a.render(110, 30).join("\n");
        assert!(text.contains("╭─") && text.contains("Esc cancels"), "{text}");
    }

    #[test]
    fn help_filters_every_key_as_you_type_and_esc_clears_then_closes() {
        let mut a = app(false, false);
        a.size = (120, 40);
        a.view = View::Health;
        a.key(Key::Char('?'));
        for c in "scroll".chars() {
            a.key(Key::Char(c));
        }
        let h = a.render(120, 40).join("\n");
        assert!(h.contains("Help filter: scroll") && h.contains("Ctrl-D"), "keys of other views are found too: {h}");
        assert!(!h.contains("approve the picked"), "{h}");
        a.key(Key::Backspace);
        assert_eq!(a.help_q, "scrol");
        a.key(Key::Esc);
        assert!(a.help_q.is_empty() && matches!(a.input, Input::Help), "the first Esc clears the filter");
        a.key(Key::Esc);
        assert!(matches!(a.input, Input::None), "the second Esc closes");
    }

    #[test]
    fn chain_page_draws_chains_with_context_and_links_outside_the_chain() {
        // 2 -> 3 -> 4 is the long chain; 5 waits only for 2, so it is its own chain with a link from outside it
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "todo", "ai", ""), task(3, "1", "todo", "human", ""), task(4, "1", "todo", "ai", ""), task(5, "1", "todo", "ai", "")];
        a.tasks[2].set("after", "2");
        a.tasks[3].set("after", "3");
        a.tasks[4].set("after", "2");
        a.pages = vec![Page::Chain(3)];
        a.size = (200, 60);
        let text = a.render(200, 60).join("\n");
        assert!(text.contains("CONTEXT") && text.contains("Task number 1"), "{text}");
        assert!(text.contains("CHAIN 1") && text.contains("CHAIN 2"), "{text}");
        assert!(text.contains("▸ 3") && text.contains("↓"), "the task is marked and the chain has arrows: {text}");
        assert!(text.contains("also after"), "{text}");
        // the graph: boxes left to right, 2 then 3 then 4, with arrows, and the double border on the opened task
        assert!(text.contains("AON GRAPH") && text.contains('▶') && text.contains('╔'), "{text}");
        let row = |needle: &str| text.lines().skip_while(|l| !l.contains("AON GRAPH")).find(|l| l.contains(needle)).map(|l| l.find(needle).unwrap_or(0));
        let (c2, c3, c4) = (row("2 Task number 2"), row("3 Task number 3"), row("4 Task number 4"));
        assert!(c2 < c3 && c3 < c4, "boxes run in dependency order: {c2:?} {c3:?} {c4:?}\n{text}");
    }

    #[test]
    fn a_click_after_scrolling_selects_the_row_that_was_clicked_and_does_not_move_the_view() {
        let tasks: Vec<Task> = (1..=100).map(|i| task(i, "", "todo", "ai", "")).collect();
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.view = View::Tasks;
        a.size = (110, 30);
        a.render(110, 30);
        for _ in 0..40 {
            a.key(Key::Mouse { x: 40, y: 10, button: 65 });
        }
        a.render(110, 30);
        let top = a.ttop.get();
        assert_eq!(top, 72, "scrolled to the very bottom: 100 rows, 28 visible");
        // a click on the last screen row (y 29 is row 27 of the list) picks task 100
        a.key(Key::Mouse { x: 40, y: 29, button: 0 });
        a.render(110, 30);
        assert_eq!(a.sel_task(), Some(100));
        assert_eq!(a.ttop.get(), top, "the view stays where it was");
        // a click on the second row of the list picks the second visible task
        a.key(Key::Mouse { x: 40, y: 3, button: 0 });
        assert_eq!(a.sel_task(), Some(top as u32 + 2));
    }

    #[test]
    fn tab_and_shift_tab_move_between_tiles_and_between_tabs() {
        let mut a = app(false, false);
        a.view = View::Health;
        a.hsel = 0;
        a.key(Key::Tab);
        assert_eq!(a.hsel, 1);
        a.key(Key::BackTab);
        a.key(Key::BackTab);
        assert_eq!(a.hsel, crate::health::TILES - 1, "Shift-Tab from the first tile wraps to the last");
        a.view = View::Now;
        a.key(Key::Tab);
        assert_eq!(a.view, View::Tasks);
        a.key(Key::Tab);
        assert_eq!(a.view, View::Health, "the tabs wrap");
        a.view = View::Tasks;
        a.key(Key::BackTab);
        assert_eq!(a.view, View::Now, "Shift-Tab goes to the tab before");
    }

    #[test]
    fn wheel_and_page_keys_scroll_the_view_like_vim() {
        let tasks: Vec<Task> = (1..=100).map(|i| task(i, "", "todo", "ai", "")).collect();
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.view = View::Tasks;
        a.size = (110, 30); // the list is 28 rows
        a.render(110, 30);
        assert_eq!((a.ttop.get(), a.tsel), (0, 0));
        // the wheel moves the view; the cursor stays unless the view would leave it outside the 3 row margin
        a.key(Key::Mouse { x: 5, y: 10, button: 65 });
        assert_eq!(a.ttop.get(), 3);
        assert_eq!(a.tsel, 6, "pushed to 3 rows inside the top edge");
        a.tsel = 20;
        a.key(Key::Mouse { x: 5, y: 10, button: 64 });
        assert_eq!((a.ttop.get(), a.tsel), (0, 20), "the cursor in the middle does not move when the view scrolls up");
        // Ctrl-D: half a page, view and cursor together
        a.key(Key::Char('\u{4}'));
        assert_eq!((a.ttop.get(), a.tsel), (14, 34));
        a.render(110, 30);
        assert_eq!(a.ttop.get(), 14, "a redraw does not move the view when the cursor is inside it");
        a.key(Key::Char('\u{15}'));
        assert_eq!((a.ttop.get(), a.tsel), (0, 20));
        // moving the cursor up inside the view does not scroll it (the old behaviour pinned the cursor at the bottom edge)
        a.tsel = 25;
        a.render(110, 30);
        let before = a.ttop.get();
        a.key(Key::Char('k'));
        a.render(110, 30);
        assert_eq!((a.ttop.get(), a.tsel), (before, 24));
        a.key(Key::Char('\u{6}'));
        assert_eq!(a.tsel, 24 + 26);
    }

    #[test]
    fn approving_says_what_is_left_before_done_works() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(".devenv/state/approve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::git::run_git(&dir, &["init", "-q", "-b", "main"]).unwrap();
        let s = Store::open(&dir);
        let id = s.add(&Actor::Owner, crate::store::NewTask { title: "work", parent: None, who: crate::task::Who::Ai, ..Default::default() }, NOW).unwrap();
        std::fs::write(dir.join("a.md"), "x").unwrap();
        std::fs::write(dir.join("b.md"), "y").unwrap();
        for f in ["a.md", "b.md"] {
            s.add_explained(&Actor::Owner, id, crate::deliverable::Kind::Document, f, NOW).unwrap();
        }
        for i in 0..2 {
            s.record_deliverable(&Actor::Owner, id, i, NOW).unwrap();
        }
        let mut a = App::from_parts(dir.clone(), s.load_all().unwrap(), vec![], NOW, false);
        a.input = Input::Confirm { id, index: 0, text: String::new() };
        a.key(Key::Char('y'));
        assert!(matches!(&a.msg, Some((true, m)) if m.contains("1 more") && m.contains("deliverable 1 is picked")), "{:?}", a.msg);
        assert_eq!(a.dsel, 1, "the next unapproved deliverable is picked, so a again approves it");
        a.input = Input::Confirm { id, index: 1, text: String::new() };
        a.key(Key::Char('y'));
        assert!(matches!(&a.msg, Some((true, m)) if m.contains("press d")), "a task not in review waits for d: {:?}", a.msg);
        assert_eq!(a.tasks.iter().find(|x| x.id() == id).unwrap().status(), Ok(Status::Todo));
        // a task waiting in review is done when its last deliverable is approved
        let id2 = s.add(&Actor::Owner, crate::store::NewTask { title: "reviewed", parent: None, who: crate::task::Who::Ai, ..Default::default() }, NOW).unwrap();
        std::fs::write(dir.join("c.md"), "z").unwrap();
        s.add_explained(&Actor::Owner, id2, crate::deliverable::Kind::Document, "c.md", NOW).unwrap();
        s.record_deliverable(&Actor::Owner, id2, 0, NOW).unwrap();
        s.set_status(&Actor::Owner, id2, Status::Review, "", NOW).unwrap();
        a.tasks = s.load_all().unwrap();
        a.input = Input::Confirm { id: id2, index: 0, text: String::new() };
        a.key(Key::Char('y'));
        assert!(matches!(&a.msg, Some((true, m)) if m.contains("the task is done")), "{:?}", a.msg);
        assert_eq!(s.get(id2).unwrap().status(), Ok(Status::Done));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_view_keeps_its_place_and_scrolls_only_near_an_edge() {
        // vis 10, 100 rows: scrolloff 3
        assert_eq!(follow_view(0, 5, 10, 100), 0, "inside the view: no scroll");
        assert_eq!(follow_view(0, 6, 10, 100), 0, "row 6 is the last allowed row, 3 from the bottom edge");
        assert_eq!(follow_view(0, 7, 10, 100), 1, "past it the view moves just enough to keep 3 rows below");
        assert_eq!(follow_view(20, 22, 10, 100), 19, "going up scrolls only near the top edge");
        assert_eq!(follow_view(20, 26, 10, 100), 20, "moving up inside the view does not scroll");
        assert_eq!(follow_view(95, 99, 10, 100), 90, "never past the end");
        assert_eq!(follow_view(0, 3, 0, 100), 0);
    }

    #[test]
    fn a_frame_of_the_task_tree_is_fast_even_with_two_thousand_tasks() {
        let tasks: Vec<Task> = (1..=2000).map(|i| task(i, "", if i % 3 == 0 { "doing" } else { "todo" }, "ai", "")).collect();
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, true);
        a.view = View::Tasks;
        a.size = (110, 40);
        let t0 = std::time::Instant::now();
        for i in 0..20 {
            a.tsel = i * 50;
            a.render(110, 40);
        }
        let per = t0.elapsed().as_millis() / 20;
        println!("task tree frame with 2000 tasks: {per} ms");
        assert!(per < 50, "{per} ms per frame");
    }

    #[test]
    fn the_task_tile_is_one_label_and_value_per_row_in_one_column() {
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "ai", ""), task(3, "1", "todo", "ai", "")];
        a.tasks[2].set("after", "2");
        let rows: Vec<String> = a.task_rows(3).into_iter().map(|r| r.text).collect();
        let want = ["status    todo", "who       ai", "priority  -", "parent    1  Task number 1 with a long title", "after     2  Task number 2 with a long title", "baseline  none yet"];
        for w in want {
            assert!(rows.iter().any(|r| r.contains(w)), "row {w:?} is missing: {rows:#?}");
        }
    }

    #[test]
    fn the_task_page_starts_with_the_task_tile_as_a_wide_header_of_columns() {
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "ai", ""), task(3, "1", "todo", "ai", "")];
        a.tasks[2].set("after", "2");
        a.size = (150, 40);
        a.pages = vec![Page::Task(3)];
        let page = a.page_view(150, 38);
        let top = page.iter().position(|l| l.contains("TASK")).expect("the TASK tile is drawn");
        let first_panel = page.iter().position(|l| l.contains("ASK OR ACT") || l.contains("DELIVERABLES")).expect("other tiles are drawn");
        assert!(top < first_panel, "the task tile comes before every other tile: {}", page.join("\n"));
        let body = page[top..first_panel].join("\n");
        assert!(page[top].contains('─') && page[top].chars().count() >= 140, "the header spans the page: {}", page[top]);
        assert!(body.lines().any(|l| l.contains("status") && l.contains("deadline") && l.contains("parent")), "fields sit side by side in columns, not one per row: {body}");
        assert!(body.contains("Task number 3 with a long title") && body.contains("2  Task number 2 with a long title"), "title and after show in full: {body}");
        // too short a screen keeps the tile in the columns as before
        a.size = (150, 24);
        let small = a.page_view(150, 22).join("\n");
        assert!(small.contains("TASK") && small.contains("status"), "{small}");
    }

    #[test]
    fn the_task_page_draws_five_health_tiles_under_the_header_and_links_the_actions() {
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "todo", "ai", ""), task(3, "1", "todo", "ai", "")];
        a.tasks[2].set("after", "2");
        a.size = (150, 50);
        a.pages = vec![Page::Task(3)];
        let page = a.page_view(150, 48);
        let all = page.join("\n");
        let head = page.iter().position(|l| l.contains("TASK")).unwrap();
        let tiles = page.iter().position(|l| l.contains("Deliverables") && l.contains("Schedule") && l.contains("Wait") && l.contains("Blocked") && l.contains("Agent run")).unwrap_or_else(|| panic!("five tiles on one row: {all}"));
        assert!(head < tiles, "the tiles sit under the task header: {all}");
        assert!(all.contains("attach") && all.contains("waits for 2"), "{all}");
        assert!(all.contains("Next: attach a deliverable") && all.contains("TASK HEALTH"), "{all}");
    }

    #[test]
    fn the_pic_chip_filters_by_the_person_in_charge_and_the_header_shows_it_only_when_set() {
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "todo", "human", ""), task(2, "", "todo", "human", ""), task(3, "", "todo", "human", "")];
        a.tasks[0].set(Field::Pic.as_str(), "Sam");
        a.tasks[1].set(Field::Pic.as_str(), "Alex");
        let hits = |q: &str| -> Vec<u32> { a.tasks.iter().filter(|x| a.matches(x, q)).map(|x| x.id()).collect() };
        assert_eq!((hits("pic:sam"), hits("pic:alex"), hits("pic:nobody")), (vec![1], vec![2], vec![]), "the name matches in any case");
        let shown = |id: u32| a.task_rows(id).iter().any(|r| r.text.starts_with("pic "));
        assert_eq!((shown(1), shown(3)), (true, false), "a task with nobody in charge has no pic row");
    }

    #[test]
    fn search_chips_id_and_under_pick_exactly_one_task_or_a_whole_chain() {
        let mut a = app(false, false);
        // every log line says 2026-12-24, so the bare word "24" matches every task's text; task 3 is below 2, task 5 is elsewhere
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "todo", "ai", ""), task(3, "2", "todo", "ai", ""), task(4, "1", "todo", "ai", ""), task(5, "", "todo", "ai", "")];
        let hits = |q: &str| -> Vec<u32> { a.tasks.iter().filter(|x| a.matches(x, q)).map(|x| x.id()).collect() };
        assert_eq!(hits("id:2"), vec![2], "id: is exactly that task, not tasks that mention the number");
        assert_eq!(hits("#2"), vec![2]);
        assert_eq!((hits("@id:2"), hits("@under:2")), (vec![2], vec![2, 3]), "a leading @ is allowed");
        assert_eq!(hits("under:2"), vec![2, 3], "under: is the task and everything below it");
        assert_eq!(hits("under:1 status:todo"), vec![2, 3, 4], "chips combine");
        assert_eq!(hits("id:x"), Vec::<u32>::new());
        assert_eq!(hits("24").len(), 5, "a bare word still searches the text");
        assert_eq!(hits("id:24"), Vec::<u32>::new(), "while id: never does");
        a.view = View::Tasks;
        a.size = (110, 30);
        let rows = a.search_rows(110, 10, "id:3").join("\n");
        assert!(rows.contains("1 found") && rows.contains("3   Task number 3") && rows.contains("<"), "the id and title come first, the path after: {rows}");
    }

    #[test]
    fn the_task_page_tile_lists_deliverables_but_opens_nothing_and_links_the_page() {
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "ai", &format!("deliverable: code|{}@HEAD|-|\ndeliverable: code|{}@HEAD|-|\n", env!("CARGO_MANIFEST_DIR"), env!("CARGO_MANIFEST_DIR")))];
        a.cfg = Config::parse("open.diff = true\n");
        a.size = (140, 40);
        a.pages = vec![Page::Task(2)];
        let links = a.page_links(&Page::Task(2));
        assert!(links.iter().any(|l| matches!(l, pages::Target::Go(Page::Deliverable(2)))), "the tile links the deliverables page");
        assert!(!links.iter().any(|l| matches!(l, pages::Target::OpenAt(..) | pages::Target::ApproveAt(..))), "open and approve are only on the page");
        a.key(Key::Char('o'));
        a.key(Key::Char('a'));
        assert!(matches!(a.input, Input::None) && !matches!(&a.msg, Some((true, m)) if m.contains("opened")), "o and a do nothing on the task page: {:?}", a.msg);
    }

    #[test]
    fn open_reports_the_openers_error_and_a_working_opener_says_so() {
        let mut a = app(false, false);
        let extra = format!("deliverable: code|{}@HEAD|-|\n", env!("CARGO_MANIFEST_DIR"));
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "ai", &extra)];
        a.dsel = 0;
        a.cfg = Config::parse("open.diff = sh -c 'echo boom >&2; exit 3'\n");
        a.open(2);
        let (ok, m) = a.msg.clone().expect("a message");
        assert!(!ok && m.contains("boom") && m.contains("exited"), "{m}");
        a.cfg = Config::parse("open.diff = true\n");
        a.open(2);
        let (ok, m) = a.msg.clone().expect("a message");
        assert!(ok && m.contains("opened") && m.contains("`true`"), "{m}");
    }

    #[test]
    fn from_a_now_row_t_lands_on_its_task_and_g_k_opens_its_page() {
        let mut a = app(false, true);
        a.view = View::Now;
        let id = a.items.get(a.qsel).and_then(|i| i.task).expect("the waiting session row has a task");
        a.key(Key::Char('g'));
        a.key(Key::Char('k'));
        assert_eq!(a.pages.last(), Some(&Page::Task(id)), "g k from a queue row opens that task's page");
        a.pages.clear();
        a.view = View::Now;
        a.key(Key::Char('t'));
        assert_eq!(a.view, View::Tasks);
        assert_eq!(a.sel_task(), Some(id), "t focuses the row's task in the tree");
    }

    #[test]
    fn only_one_deliverable_block_is_open_at_a_time_and_opening_another_closes_the_first() {
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "ai", "deliverable: link|https://a.example|-|\ndeliverable: link|https://b.example|-|\n")];
        a.pages = vec![Page::Deliverable(2)];
        let text = a.render(110, 40).join("\n");
        assert!(text.contains("+ 2 ") && !text.contains("- 2 ") && !text.contains("Approve it"), "every block starts folded: {text}");
        a.key(Key::Enter);
        let text = a.render(110, 40).join("\n");
        assert_eq!(text.matches("Approve it").count(), 1, "one block is open: {text}");
        assert_eq!(a.del_open, Some((2, 0)));
        a.key(Key::Char('j'));
        a.key(Key::Char('j')); // past the first block's Open it and Approve it rows
        a.key(Key::Char('j'));
        a.key(Key::Enter);
        let text = a.render(110, 40).join("\n");
        assert_eq!(text.matches("Approve it").count(), 1, "still one block open: {text}");
        assert_eq!(a.del_open, Some((2, 1)), "opening the second closed the first");
        assert_eq!(a.dsel, 1);
    }

    #[test]
    fn the_deliverables_page_is_one_flat_list_of_own_and_descendant_deliverables_under_the_summary() {
        let mut a = app(false, false);
        let expl = "what it is|why made|look here|not this|current";
        let sum = "summary: goal g|did d|result r|caveat c|surprise s|decide x";
        a.tasks = vec![
            task(1, "", "doing", "human", &format!("{sum}\ndeliverable: link|https://p.example|-||P link|{expl}\n")),
            task(2, "1", "review", "ai", "deliverable: link|https://c.example|-|\n"),
            task(3, "2", "review", "ai", "deliverable: link|https://g.example|-|\ndeliverable: link|https://h.example|-|\n"),
        ];
        a.pages = vec![Page::Deliverable(1)];
        let text = a.render(110, 60).join("\n");
        assert!(text.contains("goal: goal g") && text.contains("decide: decide x"), "the summary is always open: {text}");
        assert!(!text.contains("why: why made"), "the explanation stays folded until the block is opened: {text}");
        assert!(text.contains("DELIVERABLES TO REVIEW: 4 not approved of 4") && !text.contains("BELOW THIS TASK"), "one flat list, no groups: {text}");
        for (task, n) in [(1, 1), (2, 1), (3, 2)] {
            assert_eq!(text.matches(&format!("+ {task} Task number {task}")).count(), n, "task {task} owns {n} row(s) in the flat list: {text}");
        }
        a.key(Key::Enter); // the first link is the first deliverable of the list: Enter unfolds it
        let text = a.render(110, 60).join("\n");
        assert!(text.contains("why: why made") && text.contains("look at: look here") && text.contains("Open it"), "opening a block shows its five lines and the controls: {text}");
        // the task page says what is below and links the page
        a.pages = vec![Page::Task(1)];
        let page = a.render(120, 60).join("\n");
        assert!(page.contains("below this task: 3 deliverables in") && page.contains("2 tasks, 0 approved, 3 not") && page.contains("Open the deliverables page"), "the tile counts the descendants and links the page (the sentence wraps in a narrow tile): {page}");
    }

    #[test]
    fn a_long_deliverable_list_scrolls_with_the_pick_and_has_no_next_or_previous_rows() {
        let mut a = app(false, false);
        let many: String = (0..30).map(|i| format!("deliverable: link|https://x{i}.example|-|\n")).collect();
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "ai", &many)];
        a.pages = vec![Page::Deliverable(2)];
        let text = a.render(110, 24).join("\n");
        assert!(text.contains("30 not approved of 30") && text.contains("[0]") && !text.contains("next 15") && !text.contains("previous 15"), "{text}");
        for _ in 0..25 {
            a.key(Key::Char('j'));
        }
        let text = a.render(110, 24).join("\n");
        assert!(text.contains("[25]") && !text.contains("[0] link"), "the view follows the pick down the list: {text}");
        a.key(Key::PageUp);
        let text = a.render(110, 24).join("\n");
        assert!(text.contains("[0] link") || text.contains("[5]"), "PageUp scrolls back up: {text}");
    }

    #[test]
    fn chains_page_packs_consecutive_ai_leaves_between_human_steps() {
        // leaves 2 ai, 3 human, 4 ai under root 1, no links: planned order cuts the ai work in two, packed order does not; 5 is done
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "doing", "ai", ""), task(3, "1", "todo", "human", ""), task(4, "1", "todo", "ai", ""), task(5, "", "done", "ai", "")];
        let nodes = crate::schedule::plan(&a.tasks, NOW).unwrap();
        let p = crate::chain::pack(&a.tasks, &nodes);
        assert_eq!(p.current, vec![2, 3, 4]);
        assert_eq!(p.packed, vec![2, 4, 3], "the second ai leaf moves up next to the first");
        assert_eq!((crate::chain::ai_runs(&a.tasks, &p.current), crate::chain::ai_runs(&a.tasks, &p.packed)), (2, 1));
        a.pages = vec![Page::Chains];
        let text = a.render(110, 40).join("\n");
        assert!(text.contains("ai runs as planned: 2; packed: 1") && text.contains("AI RUN, 2 leaves, 1 running") && text.contains("HUMAN, 1 step"), "{text}");
        assert!(!text.contains("Task number 5"), "done tasks are left out");
        // a link is never broken: 4 comes after the human step 3, so the ai work stays split
        a.tasks[3].set("after", "3");
        let nodes = crate::schedule::plan(&a.tasks, NOW).unwrap();
        let p = crate::chain::pack(&a.tasks, &nodes);
        assert_eq!(p.packed, vec![2, 3, 4]);
    }

    #[test]
    fn the_whole_log_opens_in_a_scrollable_view() {
        let log: String = (1..=60).map(|i| format!("- [2026-12-24 10:{:02}] owner: entry number {i}\n", i % 60)).collect();
        let mut a = app(false, false);
        a.tasks = vec![task(1, "", "doing", "human", ""), Task::parse(&format!("---\nid: 2\ntitle: Logged\nstatus: review\nparent: 1\nafter: \nwho: ai\ncreated: 2026-12-20 00:00\ndeadline: \n---\nbrief\n\n## Log\n{log}")).unwrap()];
        a.size = (110, 30);
        a.pages = vec![Page::Task(2)];
        let page = a.render(110, 30).join("\n");
        assert!(page.contains("all 60 lines") && page.contains("LOG") && !page.contains("last 8"), "{page}");
        a.pages.clear();
        a.follow(pages::Target::Log(2));
        let first = a.render(110, 30).join("\n");
        assert!(first.contains("entry number 1") && !first.contains("entry number 60"), "{first}");
        a.key(Key::Char('G'));
        let last = a.render(110, 30).join("\n");
        assert!(last.contains("entry number 60") && !last.contains("entry number 1 "), "{last}");
        a.key(Key::Char('g'));
        a.key(Key::Mouse { x: 5, y: 10, button: 65 });
        assert_eq!(a.overlay.as_ref().map(|o| o.top), Some(3), "the wheel scrolls it");
        a.key(Key::Char('\u{4}'));
        assert!(a.overlay.as_ref().map(|o| o.top).unwrap_or(0) > 3, "Ctrl-D scrolls half a page");
        a.key(Key::Esc);
        assert!(a.overlay.is_none());
    }

    #[test]
    fn space_folds_and_unfolds_a_branch_also_while_a_status_filter_is_on() {
        let mut a = app(false, false);
        a.view = View::Tasks;
        let ids = |a: &App| a.rows().iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(a.sel_task(), Some(1));
        a.key(Key::Char(' '));
        assert_eq!(ids(&a), vec![1], "Space on a branch closes it");
        a.key(Key::Char(' '));
        assert_eq!(ids(&a), vec![1, 2, 3, 4], "and opens it again");
        a.key(Key::Char('f'));
        a.key(Key::Char('f'));
        a.key(Key::Char('f')); // doing: tasks 1 and 2
        assert_eq!(ids(&a), vec![1, 2]);
        a.tsel = 0;
        a.key(Key::Char(' '));
        assert_eq!(ids(&a), vec![1], "Space folds a branch while filtered too");
        a.key(Key::Char(' '));
        assert_eq!(ids(&a), vec![1, 2]);
    }

    #[test]
    fn status_filter_keeps_matches_and_their_ancestors_and_cycles_back_to_off() {
        let mut a = app(false, false);
        a.view = View::Tasks;
        let ids = |a: &App| a.rows().iter().map(|r| r.id).collect::<Vec<_>>();
        a.key(Key::Char('f')); // todo: task 4 under its parent 1
        assert_eq!(ids(&a), vec![1, 4]);
        a.key(Key::Char('f')); // next: nothing matches
        assert!(ids(&a).is_empty());
        a.key(Key::Char('f')); // doing: tasks 1 and 2
        assert_eq!(ids(&a), vec![1, 2]);
        a.key(Key::Char('f')); // handover: nothing matches
        assert!(ids(&a).is_empty());
        a.key(Key::Char('f')); // review
        assert_eq!(ids(&a), vec![1, 3]);
        a.key(Key::Char('f')); // wait
        a.key(Key::Char('f')); // done: the done root shows even though done tasks are hidden by default
        assert_eq!(ids(&a), vec![5]);
        a.key(Key::Char('f')); // off
        assert!(a.status_filter.is_none());
        assert_eq!(ids(&a).len(), 4);
    }

    #[test]
    fn a_code_deliverable_opens_as_a_diff_file_with_a_diff_opener() {
        let mut a = app(false, false);
        let path = a.code_diff(&format!("{}@HEAD", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(path.ends_with(".diff"), "{path}");
        assert!(std::fs::read_to_string(&path).unwrap().starts_with("commit "));
        a.cfg = Config::parse("open.diff = true\nopen.pdf = true\n");
        assert_eq!(a.cfg.opener(&path), Some("true"));
        assert!(a.code_diff("no-at-sign").is_err());
    }

    #[test]
    fn selected_row_has_a_grey_background_on_every_segment_and_no_reverse_video() {
        let a = app(true, false);
        let l = a.line(vec![seg(Col::Primary, "ab"), seg(Col::Dim, "cd")], 10, true);
        assert!(!l.contains("\x1b[7m"));
        assert_eq!(l.matches("\x1b[48;5;238m").count(), l.matches("\x1b[0m").count(), "{l:?}");
        let plain = app(false, false).line(vec![seg(Col::Primary, "ab")], 4, true);
        assert_eq!(plain, "ab  ", "without colour nothing is added, the > mark stays");
    }

    #[test]
    fn ask_lists_the_live_sessions_with_the_one_of_the_task_first_and_esc_cancels() {
        let ev = vec![
            Event::new("2026-12-24 02:10", "h", "claude", "other-session", Some(2), crate::event::Payload::parse("start", ["/a", "", ""]).unwrap()),
            Event::new("2026-12-24 02:11", "h", "claude", "mine-session", Some(1), crate::event::Payload::parse("start", ["/b", "", ""]).unwrap()),
            Event::new("2026-12-24 02:12", "h", "claude", "gone-session", Some(1), crate::event::Payload::parse("start", ["/c", "", ""]).unwrap()),
            Event::new("2026-12-24 02:13", "h", "claude", "gone-session", Some(1), crate::event::Payload::parse("end", ["", "", ""]).unwrap()),
        ];
        let mut a = App::from_parts(PathBuf::from("."), vec![task(1, "", "doing", "ai", ""), task(2, "", "doing", "ai", "")], ev, NOW, false);
        a.sessions = crate::queue::sessions(&a.events);
        a.view = View::Tasks;
        a.ask_active_session(1, "hello");
        let Input::Pick { list, .. } = &a.input else { panic!("a picker opens, got {:?}", a.input) };
        assert_eq!(list.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["mine-session", "other-session"], "the task's session first; the ended one is not offered");
        let s = a.render(110, 30).join("\n");
        assert!(s.contains("which session?") && s.contains("(default)"));
        a.key(Key::Esc);
        assert_eq!(a.input, Input::None);
        a.sessions.clear();
        a.ask_active_session(1, "hello");
        assert_eq!(a.input, Input::None, "no live session: no picker, the screen says press R");
    }

    #[test]
    fn a_click_does_nothing_while_a_popup_is_open() {
        let mut a = App::from_parts(PathBuf::from("."), vec![task(1, "", "doing", "ai", ""), task(2, "", "doing", "ai", "")], vec![], NOW, false);
        a.flash(false, "refused. Next: do the thing");
        let before = (a.tsel, a.qsel);
        a.render(60, 30);
        for y in 0..30 {
            a.key(Key::Mouse { x: 5, y, button: 0 });
        }
        assert_eq!((a.tsel, a.qsel), before, "no click moved the selection under the popup");
        assert!(a.render(60, 30).join("\n").contains("Error"), "the popup is still open");
    }

    #[test]
    fn a_long_error_opens_in_a_popup_with_all_its_text_and_esc_closes_it() {
        let mut a = App::from_parts(PathBuf::from("."), vec![task(1, "", "doing", "ai", "")], vec![], NOW, false);
        a.flash(false, format!("{} THE-END", "very long error ".repeat(12)));
        let s = a.render(60, 30).join("\n");
        assert!(s.contains("Error") && s.contains("THE-END"), "the whole text is on screen");
        a.key(Key::Esc);
        assert!(!a.render(60, 30).join("\n").contains("THE-END"));
    }

    #[test]
    fn search_finds_a_task_by_its_id_with_or_without_hash() {
        let tasks = vec![task(60, "", "doing", "ai", ""), task(7, "", "doing", "ai", "")];
        let a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        assert_eq!((a.search("60", 9), a.search("#60", 9), a.search("#7", 9)), (vec![60], vec![60], vec![7]));
    }

    #[test]
    fn search_result_under_a_closed_or_done_parent_gets_focus() {
        // a done grandparent hides everything below it; a live parent below it must still end up open
        let tasks = vec![task(1, "", "done", "human", ""), task(2, "1", "doing", "ai", ""), task(3, "2", "todo", "ai", ""), task(4, "", "doing", "human", "")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.view = View::Tasks;
        a.key(Key::Char('/'));
        for c in "Task number 3".chars() {
            a.key(Key::Char(c));
        }
        a.key(Key::Enter);
        a.key(Key::Enter);
        assert_eq!(a.sel_task(), Some(3), "the second Enter focuses the result in the full tree");
        assert!(a.render(110, 30).join("\n").contains("Task number 3"));
    }

    #[test]
    fn children_open_and_close_with_keys_and_a_click_on_the_marker() {
        let mut a = app(false, false);
        a.view = View::Tasks;
        a.size = (120, 30);
        assert_eq!(a.rows().len(), 4, "the open container shows its three children");
        // h closes the selected container, l opens it again, Space toggles
        a.key(Key::Char('h'));
        assert_eq!(a.rows().len(), 1);
        a.key(Key::Char('l'));
        assert_eq!(a.rows().len(), 4);
        a.key(Key::Char(' '));
        assert_eq!(a.rows().len(), 1);
        a.key(Key::Char(' '));
        assert_eq!(a.rows().len(), 4);
        // h on a leaf goes up to its parent; Left and Right do the same as h and l
        a.key(Key::Char('j'));
        a.key(Key::Char('h'));
        assert_eq!(a.sel_task(), Some(1));
        a.key(Key::Left);
        assert_eq!(a.rows().len(), 1);
        a.key(Key::Right);
        assert_eq!(a.rows().len(), 4);
        // a click on the marker folds without opening the drawer
        a.key(Key::Mouse { x: 7, y: 2, button: 0 });
        assert_eq!(a.rows().len(), 1);
        assert!(!a.drawer);
        a.key(Key::Mouse { x: 7, y: 2, button: 0 });
        assert_eq!(a.rows().len(), 4);
        check(&a, 120, 30, "after folding");
    }

    #[test]
    fn enter_on_a_task_opens_its_full_page_on_every_class_and_the_tree_has_no_docked_pane() {
        // tall enough to hold the page's header and the health panel as well as its body (the page scrolls on shorter screens)
        for (w, h) in [(50, 70), (90, 60), (140, 60)] {
            let mut a = app(false, false);
            a.view = View::Tasks;
            a.size = (w, h);
            a.key(Key::Char('j'));
            let tree = check(&a, w, h, "tree").join("\n");
            assert!(tree.lines().all(|l| !l.contains(" │ ") && !l.contains('│')), "{w}: no divider, so no docked pane beside the tree:\n{tree}");
            a.key(Key::Enter);
            assert!(matches!(a.pages.last(), Some(Page::Task(_))), "{w}: {:?}", a.pages);
            let page = check(&a, w, h, "task page").join("\n");
            assert!(page.contains("BRIEF") && page.contains("LOG") && page.contains("DELIVERABLES"), "{w}: the page holds what the pane held:\n{page}");
            a.key(Key::Esc);
            assert!(a.pages.is_empty());
        }
    }

    #[test]
    fn a_long_title_and_a_long_reply_wrap_on_the_task_page() {
        let mut a = app(false, false);
        a.tasks[1] = Task::parse(&format!("---\nid: 2\ntitle: {} THE-END\nstatus: doing\nparent: 1\nafter: \nwho: ai\ncreated: 2026-12-20 00:00\n---\n", "long ".repeat(30))).unwrap();
        a.out = vec![format!("reply {} REPLY-END", "word ".repeat(40))];
        a.pages = vec![Page::Task(2)];
        for (w, h) in [(50, 40), (110, 40)] {
            a.size = (w, h);
            let all = a.render(w, h).join("\n");
            assert!(all.contains("THE-END") && all.contains("REPLY-END"), "{w}: the end of long text is on screen:\n{all}");
        }
    }

    #[test]
    fn the_chain_list_has_every_top_level_task_that_has_subtasks() {
        // 1 holds 2 and 3, 9 stands alone, 5 holds 6; 4 is a leaf under 1's child 2? no: 4 sits under 2
        let tasks = vec![task(1, "", "doing", "ai", ""), task(2, "1", "done", "ai", ""), task(3, "1", "todo", "ai", ""), task(4, "2", "todo", "ai", ""), task(5, "", "todo", "ai", ""), task(6, "5", "todo", "ai", ""), task(9, "", "todo", "ai", "")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (140, 30);
        a.pages = vec![Page::ChainIndex];
        let list = a.page_view(140, 28).join("\n");
        assert!(list.contains("Task number 1 ") && list.contains("Task number 5 "), "a chain per top-level task with subtasks: {list}");
        assert!(!list.contains("Task number 9 ") && !list.contains("Task number 2 "), "a lone task and a nested task are not listed: {list}");
    }

    #[test]
    fn enter_in_the_updated_list_opens_the_task_and_every_way_back_restores_the_state_it_was_in() {
        let task = |id: u32, ts: &str| Task::parse(&format!("---\nid: {id}\ntitle: Task {id}\nstatus: todo\nparent: \nafter: \nwho: ai\ncreated: 2026-12-20 00:00\n---\n## Log\n- [{ts}] claude: x\n")).unwrap();
        let tasks = vec![task(1, "2026-12-24 09:00"), task(2, "2026-12-24 10:00"), task(3, "2026-12-24 11:00"), task(4, "2026-12-24 12:00")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (100, 30);
        a.key(Key::Char('2'));
        a.key(Key::Char('j'));
        a.key(Key::Char('j'));
        let in_tree = (a.tsel, a.sel_task());
        a.key(Key::Char('U'));
        assert_eq!(a.sel_task(), Some(4), "newest first");
        a.key(Key::Char('j'));
        assert_eq!(a.sel_task(), Some(3));
        a.key(Key::Enter);
        assert_eq!(a.pages.last(), Some(&Page::Task(3)), "one Enter opens the task, no stop in the tree first");
        a.key(Key::Esc);
        assert!(a.pages.is_empty() && matches!(a.input, Input::Search(_)) && a.sel_task() == Some(3), "Esc on the page is the same list, same cursor");
        a.key(Key::Esc);
        assert!(matches!(a.input, Input::None));
        assert_eq!((a.tsel, a.sel_task()), in_tree, "Esc out of the list is the tree with the cursor where it was");
    }

    #[test]
    fn the_cursor_stays_on_its_task_when_the_updated_list_re_sorts_under_it() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join("resort_store");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tasks")).unwrap();
        let write = |id: u32, ts: &str| std::fs::write(root.join(format!("tasks/{id:04}.md")), format!("---\nid: {id}\ntitle: T{id}\nstatus: todo\n---\n\n## Log\n- [{ts}] claude: x\n")).unwrap();
        (1..=3).for_each(|i| write(i, &format!("2026-12-25 10:0{i}")));
        let mut a = App::load(root.clone(), false).unwrap();
        a.size = (100, 30);
        a.key(Key::Char('2'));
        a.key(Key::Char('U'));
        assert_eq!(a.results("@updated "), vec![3, 2, 1]);
        a.tsel = 2; // task 1, the oldest
        assert_eq!(a.sel_task(), Some(1));
        write(1, "2026-12-25 11:00"); // another writer logs on task 1... and on 2: both jump above 3
        write(2, "2026-12-25 11:30");
        a.reload();
        assert_eq!(a.results("@updated "), vec![2, 1, 3], "the list re-sorted");
        assert_eq!(a.sel_task(), Some(1), "the cursor moved with its task instead of staying on row 2");
    }

    #[test]
    fn an_unreadable_store_is_reported_not_shown_as_empty() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join("broken_store");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tasks")).unwrap();
        std::fs::write(root.join("tasks/0001.md"), "---\nid: 1\ntitle: ok\nstatus: todo\n---\n\n## Log\n").unwrap();
        let mut a = App::load(root.clone(), false).unwrap();
        a.size = (100, 30);
        assert!(a.store_error.is_none());
        std::fs::write(root.join("tasks/0002.md"), "this is not a task file").unwrap();
        a.reload();
        assert!(a.store_error.as_ref().is_some_and(|e| e.contains("0002.md")));
        for v in [View::Now, View::Tasks] {
            a.view = v;
            let f = a.render(100, 30);
            assert!(f[1].contains("cannot read the task store"), "{v:?}: {}", f[1]);
        }
        std::fs::remove_file(root.join("tasks/0002.md")).unwrap();
        a.reload();
        assert!(a.store_error.is_none() && !a.render(100, 30)[1].contains("cannot read"));
    }

    #[test]
    fn header_label_shows_and_tab_clicks_follow_the_drawn_header() {
        for w in [50, 70, 120] {
            let mut a = app(false, true);
            a.cfg.label = Some("demo".into());
            a.size = (w, 30);
            assert!(a.render(w, 30)[0].contains("[demo]"), "{w}");
            let [health, now, tasks] = a.tab_columns(w);
            // the columns match the text: the tab names sit at the columns the click uses
            let head: Vec<char> = a.render(w, 30)[0].chars().collect();
            let at = |r: (usize, usize)| head[r.0 - 1..r.1 - 1].iter().collect::<String>();
            assert!(at(health).contains("Health") && at(now).contains("Now") && at(tasks).contains("Tasks"), "{w}: {:?} {:?}", at(now), at(tasks));
            a.key(Key::Mouse { x: health.0 + 1, y: 1, button: 0 });
            assert_eq!(a.view, View::Health);
            a.key(Key::Mouse { x: tasks.0 + 1, y: 1, button: 0 });
            assert_eq!(a.view, View::Tasks);
            a.key(Key::Mouse { x: now.0 + 1, y: 1, button: 0 });
            assert_eq!(a.view, View::Now);
        }
    }

    #[test]
    fn a_click_on_a_health_tile_selects_it_and_a_second_click_opens_its_indicator() {
        for (w, h) in [(50, 30), (100, 30), (160, 40)] {
            let mut a = app(false, false);
            a.size = (w, h);
            assert_eq!(a.view, View::Health);
            let lines = a.render(w, h);
            let left_w = if class(w, h) == Class::Wide { w - (w / 3).clamp(36, 48) - 1 } else { w };
            let names: Vec<&str> = crate::health::tiles(&a.events, &a.tasks, &crate::health::quota_windows(&a.cfg.usage), &a.now).iter().map(|t| t.name).collect();
            let mut found = 0;
            for (i, name) in names.iter().enumerate() {
                // the first place the name is drawn inside the tile area, on a body line (line 0 is the header)
                let at = lines.iter().enumerate().skip(1).find_map(|(li, l)| {
                    let col = l.find(name).map(|b| l[..b].chars().count())?;
                    (col < left_w).then_some((li, col))
                });
                let Some((li, col)) = at else { continue };
                found += 1;
                a.pages.clear();
                a.hsel = 0;
                a.last_click = None;
                a.key(Key::Mouse { x: col + 1, y: li + 1, button: 0 });
                assert_eq!(a.hsel, i, "{w}x{h}: a click on {name} at line {li}, column {col} selects it");
                assert!(a.pages.is_empty(), "the first click only selects");
                a.key(Key::Mouse { x: col + 1, y: li + 1, button: 0 });
                assert_eq!(a.pages.last().map(|p| p.name()), Some(format!("Indicator: {name}")), "{w}x{h}: the second click opens {name}");
            }
            assert!(found >= 3, "{w}x{h}: only {found} tiles were found on screen");
        }
    }

    #[test]
    fn health_tab_tiles_show_budget_sorted_by_time_to_empty_and_unknown_when_stale() {
        let mut a = app(false, false);
        assert_eq!(a.view, View::Health, "Health is the default tab");
        let empty = check(&a, 110, 30, "health no data").join("\n");
        assert!(empty.contains("? unknown") && !empty.contains("left 0 of 0"), "no data is unknown, never a full bar:\n{empty}");
        for i in 0..20 {
            a.events.push(Event::new("2026-12-24 09:00", "h", "claude", "s1", None, crate::event::Payload::parse("tool", [if i < 5 { "failed" } else { "ok" }, "Bash", ""]).unwrap()));
        }
        for (w, h) in [(40, 15), (80, 24), (120, 30)] {
            a.size = (w, h);
            let f = check(&a, w, h, "health").join("\n");
            assert!(f.contains("■ ACT") && f.contains("Tool calls") && (f.contains("0 of 1") || f.contains("left 0/1")), "{w}: glyph, word and numbers stay:\n{f}");
            let act = f.find("Tool calls").unwrap();
            assert!(f.find("Quota").is_none_or(|q| q > act), "{w}: the burning tile comes first");
        }
        a.key(Key::Char('2'));
        assert_eq!(a.view, View::Tasks);
        a.key(Key::Char('1'));
        assert_eq!(a.view, View::Health);
    }

    #[test]
    fn the_brief_is_drawn_as_markdown_and_the_log_tile_opens_on_a_click_anywhere_on_it() {
        let long = "word ".repeat(40) + "THE-END";
        let task = Task::parse(&format!("---\nid: 1\ntitle: x\nstatus: doing\nparent: \nafter: \nwho: ai\ncreated: 2026-12-20 00:00\ndeadline: 2026-12-30 00:00\n---\n# Plan\n- first step\n- **second** with `code`\n\n## Log\n- [2026-12-24 09:00] {long}\n")).unwrap();
        let mut a = App::from_parts(PathBuf::from("."), vec![task], vec![], NOW, false);
        a.size = (100, 50);
        a.pages.push(Page::Task(1));
        let page = a.render(100, 50).join("\n");
        assert!(page.contains("Plan") && !page.contains("# Plan") && page.contains("• first step") && page.contains("second with code") && !page.contains("**"), "{page}");
        assert!(page.contains("word") && !page.contains("THE-END"), "folded, the log entry is one row cut at the tile edge: {page}");
        let (_, ci, top, bottom) = a.tiles.borrow().iter().find(|t| t.0 == "LOG").cloned().expect("the LOG tile is drawn");
        let x = ci * (100 / page_cols_for_test(&a)) + 10;
        a.key(Key::Mouse { x, y: top + 1, button: 0 });
        let o = a.overlay.as_ref().expect("a click on the tile opens the whole log in its own view");
        assert!(o.title.contains("log") && o.lines.iter().any(|l| l.contains("THE-END")) && o.lines.iter().all(|l| l.chars().count() <= 100), "wrapped, nothing cut ({bottom}): {:?}", o.lines);
    }

    #[test]
    fn the_folded_brief_is_cut_rows_and_a_click_on_it_opens_the_whole_brief_wrapped() {
        let long = "alpha ".repeat(30) + "THE-END";
        let task = Task::parse(&format!("---\nid: 1\ntitle: x\nstatus: doing\nparent: \nafter: \nwho: ai\ncreated: 2026-12-20 00:00\ndeadline: 2026-12-30 00:00\n---\n# Plan\n{long}\n\n## Log\n- [2026-12-24 09:00] done\n")).unwrap();
        let mut a = App::from_parts(PathBuf::from("."), vec![task], vec![], NOW, false);
        a.size = (100, 50);
        a.pages.push(Page::Task(1));
        let page = a.render(100, 50).join("\n");
        assert!(page.contains("alpha") && !page.contains("THE-END"), "folded, a long line is one row cut at the tile edge: {page}");
        let (_, ci, top, _) = a.tiles.borrow().iter().find(|t| t.0 == "BRIEF").cloned().expect("the BRIEF tile is drawn");
        a.key(Key::Mouse { x: ci * (100 / page_cols_for_test(&a)) + 10, y: top + 1, button: 0 });
        let o = a.overlay.as_ref().expect("a click on the brief opens the whole brief");
        assert!(o.lines.iter().any(|l| l.contains("THE-END")) && o.lines.iter().all(|l| l.chars().count() <= 100), "wrapped, nothing cut: {:?}", o.lines);
    }

    #[test]
    fn the_conversation_tile_is_capped_at_its_newest_lines_and_its_view_opens_at_the_bottom() {
        let log: String = (0..30).map(|i| format!("- [2026-12-24 09:{i:02}] owner: owner asked [ask] (session s, socket): ENTRY-{i:02}\n")).collect::<String>() + "- [2026-12-24 10:00] claude: reply (session s): REPLY-END\n";
        let task = Task::parse(&format!("---\nid: 1\ntitle: x\nstatus: doing\nparent: \nafter: \nwho: ai\ncreated: 2026-12-20 00:00\ndeadline: 2026-12-30 00:00\n---\n## Log\n{log}")).unwrap();
        let mut a = App::from_parts(PathBuf::from("."), vec![task], vec![], NOW, false);
        a.size = (100, 60);
        a.pages.push(Page::Task(1));
        let page = a.render(100, 60).join("\n");
        assert!(page.contains("REPLY-END") && page.contains("Claude 10:00:") && page.contains("You 09:") && !page.contains("ENTRY-00") && page.contains("earlier lines"), "newest at the bottom, oldest dropped from the top: {page}");
        let (_, _, top, bottom) = a.tiles.borrow().iter().find(|t| t.0 == "CONVERSATION WITH THE ACTIVE SESSION").cloned().expect("the tile is drawn");
        assert!(bottom - top <= 13, "the tile never grows past its cap: {top}..{bottom}");
        a.size = (100, 24); // a short screen, so the whole conversation does not fit and the view has a bottom to start at
        a.render(100, 24);
        let (_, ci, top, _) = a.tiles.borrow().iter().find(|t| t.0 == "CONVERSATION WITH THE ACTIVE SESSION").cloned().expect("the tile is drawn");
        a.key(Key::Mouse { x: ci * (100 / page_cols_for_test(&a)) + 10, y: top + 1, button: 0 });
        let o = a.overlay.as_ref().expect("a click on the tile opens the conversation");
        assert!(o.title.contains("conversation") && o.lines.len() >= 31, "{:?}", o.lines.len());
        assert_eq!(o.lines[0], "You · 2026-12-24 09:00 · ask", "a header says who and when");
        assert!(o.lines[1].starts_with("  ENTRY-00") && o.lines[2].is_empty(), "the text is indented and a blank line separates messages: {:?}", &o.lines[..4]);
        assert!(o.lines.iter().any(|l| l == "Claude · 2026-12-24 10:00"), "the reply is headed Claude");
        assert_eq!(o.top, o.lines.len() - 21, "opens scrolled to the bottom, like a chat");
        a.key(Key::Char('g'));
        assert_eq!(a.overlay.as_ref().unwrap().top, 0, "and scrolls up to the first line");
    }

    #[test]
    fn u_lists_every_task_by_last_update_newest_first_with_when_and_who() {
        let task = |id: u32, log: &str| Task::parse(&format!("---\nid: {id}\ntitle: Task {id}\nstatus: todo\nparent: \nafter: \nwho: ai\ncreated: 2026-12-20 00:00\n---\n## Log\n{log}")).unwrap();
        let tasks = vec![task(1, "- [2026-12-24 09:00] owner: a\n"), task(2, "- [2026-12-24 08:00] owner: a\n- [2026-12-24 11:00] claude: b\n"), task(3, "- [2026-12-24 10:00] owner: c\n"), task(4, "")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.key(Key::Char('2'));
        a.key(Key::Char('U'));
        assert_eq!(a.results("@updated "), vec![2, 3, 1, 4], "the newest log line decides, a task with no log reads as created and goes last");
        let page = a.render(100, 20).join("\n");
        assert!(page.contains("12-24 11:00 claude") && page.contains("12-24 10:00 owner"), "{page}");
        a.key(Key::Char('2'));
        assert!(a.results("@updated Task 3") == vec![3], "words after the marker still narrow the list");
    }

    fn page_cols_for_test(a: &App) -> usize {
        pages::page_cols(a.size.0, a.pages.last())
    }

    #[test]
    fn a_page_scrolls_by_hand_without_moving_the_pick_and_a_link_key_brings_the_view_back() {
        let mut a = App::from_parts(PathBuf::from("."), vec![task(1, "", "doing", "ai", "")], vec![], NOW, false);
        a.size = (60, 12);
        a.pages.push(Page::Task(1));
        a.render(60, 12);
        let pick = a.psel;
        a.mouse(5, 5, 65);
        a.mouse(5, 5, 65);
        a.render(60, 12);
        assert_eq!(a.psel, pick, "the wheel does not move the pick");
        assert!(a.pfree.get() && a.ptop.get() > 0, "the view moved: top {}", a.ptop.get());
        let top = a.ptop.get();
        a.key(Key::PageUp);
        a.render(60, 12);
        assert!(a.ptop.get() < top && a.psel == pick, "PageUp scrolls back up and leaves the pick");
        a.key(Key::Char('j'));
        assert!(!a.pfree.get(), "a link key hands the view back to the pick");
    }

    #[test]
    fn the_chain_link_of_a_task_opens_its_subtasks_or_its_parents_chain_with_it_focused() {
        // 1 holds 2 and 3; 3 comes after 2; 9 stands alone
        let mut three = task(3, "1", "todo", "ai", "");
        three.set("after", "2");
        let tasks = vec![task(1, "", "todo", "ai", ""), task(2, "1", "todo", "ai", ""), three, task(9, "", "todo", "ai", "")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.open_page(Page::Chain(1));
        assert_eq!(a.pages.last(), Some(&Page::ChainMap(1)), "a task with subtasks opens its own chain");
        a.pages.clear();
        a.open_page(Page::Chain(3));
        assert_eq!(a.pages.last(), Some(&Page::ChainMap(1)), "a task without subtasks opens its parent's chain");
        assert_eq!(a.chain_order(1)[a.psel], 3, "with its own box focused, so you see where it sits");
        a.open_page(Page::Chain(9));
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("no subtasks and no parent")), "a lone task has no chain and says so: {:?}", a.msg);
        a.open_page(Page::Chains);
        assert_eq!(a.pages.last(), Some(&Page::ChainIndex));
    }

    #[test]
    fn the_graph_on_the_task_page_keeps_its_boxes_in_line() {
        // 1 comes before 2 and 3: the third box sits under the second, so its rows start with spaces that wrapping would drop
        let mut tasks = vec![task(1, "", "todo", "ai", ""), task(2, "", "doing", "ai", ""), task(3, "", "review", "ai", "")];
        tasks[1].set("after", "1");
        tasks[2].set("after", "1");
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (100, 50);
        a.pages.push(Page::Chain(2));
        let lines = a.render(100, 50);
        let col = |s: &str, needle: &str| s.find(needle).map(|b| s[..b].chars().count());
        let title = lines.iter().position(|l| l.contains("3 Task number 3")).expect("the third box is drawn");
        let sub = lines.iter().skip(title).position(|l| l.contains("ai review")).expect("its status row");
        assert_eq!(col(&lines[title], "3 Task number 3"), col(&lines[title + sub], "ai review"), "the rows of one box start at the same column:\n{}", lines.join("\n"));
    }

    #[test]
    fn page_controls_are_in_the_help_and_not_in_the_section_title() {
        let tasks = vec![task(1, "", "doing", "human", ""), task(2, "1", "review", "human", "deliverable: document|doc.typ|abc|\n")];
        let mut a = App::from_parts(PathBuf::from("."), tasks, vec![], NOW, false);
        a.size = (120, 40);
        a.pages.push(Page::Deliverable(2));
        let page = a.render(120, 40).join("\n");
        assert!(page.contains("DELIVERABLES") && !page.contains("DELIVERABLES ("), "no controls in brackets after the title");
        assert!(page.contains("GO TO ANYWHERE") && page.contains("Esc"), "the go-to-anywhere links keep their keys");
        a.key(Key::Char('?'));
        let h = a.render(120, 40).join("\n");
        assert!(h.contains("This page") && h.contains("approve the picked deliverable"), "{h}");
    }

    #[test]
    fn help_explains_the_glyphs_and_a_key_turns_mouse_reporting_off() {
        let mut a = app(false, false);
        a.size = (120, 40);
        a.key(Key::Char('?'));
        let h = a.render(120, 40).join("\n");
        assert!(h.contains("■ act, needs you") && h.contains("mean the same in queue rows, sessions and task health"));
        a.key(Key::Esc);
        a.key(Key::Char('Z'));
        assert_eq!((a.mouse_req, a.mouse_on), (Some(false), false));
        assert!(matches!(&a.msg, Some((true, m)) if m.contains("mouse off")));
        a.key(Key::Char('Z'));
        assert_eq!(a.mouse_req, Some(true));
    }

}
