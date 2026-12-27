//! Everything the owner can change from the screen: the text editor, the menus, the command line,
//! bound keys, marks, moving, the brief editor and undo. All writes go through `cli::run`.
use crate::cli;
use crate::launch::Mode;
use crate::deliverable::Kind;
use crate::store::{Actor, Store};
use crate::task::Field;
use crate::tree;
use crate::ui::{App, Input, Key, Page, View};
use std::path::PathBuf;

pub const FIELD_KEYS: [(char, Field); 10] = [('t', Field::Title), ('d', Field::Deadline), ('e', Field::Effort), ('p', Field::Priority), ('g', Field::Tags), ('w', Field::Who), ('a', Field::After), ('r', Field::Parent), ('s', Field::Scheduled), ('i', Field::Pic)];
pub const STATUS_KEYS: [(char, &str); 7] = [('t', "todo"), ('n', "next"), ('g', "doing"), ('r', "review"), ('w', "wait"), ('d', "done"), ('x', "removed")];
pub const KIND_KEYS: [(char, Kind); 9] = [('d', Kind::Document), ('i', Kind::Image), ('c', Kind::Code), ('p', Kind::Program), ('m', Kind::Command), ('a', Kind::Data), ('l', Kind::Link), ('r', Kind::Recording), ('s', Kind::Decision)];

/// Keys the screen uses itself; a config binding on one of them is refused.
pub const RESERVED: &str = "qntjkgGcJRyxrwdXpoaHm/?b<>[]:+i=#eELDMsuvhlZ;OSFA ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextKind {
    Reason(u32),
    Reopen,
    Split(u32),
    Proof(u32),
    Add { parent: Option<u32>, step: usize, vals: Vec<String> },
    Field(u32, &'static str),
    Cmd,
    DelValue { id: u32, kind: Kind },
    /// The five explanation parts of a new deliverable, one prompt each; `vals` holds the parts typed so far.
    DelExplain { id: u32, kind: Kind, value: String, vals: Vec<String> },
    DelEdit { id: u32, index: usize },
}

/// One text line with a cursor, used by every prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextIn {
    pub kind: TextKind,
    pub text: String,
    pub cur: usize,
}

const ADD_STEPS: [&str; 4] = ["title", "who: a for ai, h for human", "effort as h:mm (Enter skips)", "deadline as YYYY-MM-DD (Enter skips)"];

impl TextIn {
    pub fn new(kind: TextKind) -> TextIn {
        TextIn { kind, text: String::new(), cur: 0 }
    }

    /// Prefilled, with the cursor at the end.
    pub fn with(kind: TextKind, text: &str) -> TextIn {
        TextIn { kind, text: text.into(), cur: text.chars().count() }
    }

    /// The text with the cursor mark inserted.
    pub fn shown(&self) -> String {
        let mut s: String = self.text.chars().take(self.cur).collect();
        s.push('▏');
        s.extend(self.text.chars().skip(self.cur));
        s
    }

    fn at(&self, i: usize) -> usize {
        self.text.char_indices().nth(i).map_or(self.text.len(), |x| x.0)
    }

    /// Apply an editing key; false when the key is not one.
    pub fn edit(&mut self, k: &Key) -> bool {
        let n = self.text.chars().count();
        match k {
            Key::Char('\u{15}') => {
                self.text.clear();
                self.cur = 0;
            }
            Key::Char(c) if !c.is_control() => {
                self.text.insert(self.at(self.cur), *c);
                self.cur += 1;
            }
            Key::Backspace if self.cur > 0 => {
                self.cur -= 1;
                self.text.remove(self.at(self.cur));
            }
            Key::Delete if self.cur < n => {
                self.text.remove(self.at(self.cur));
            }
            Key::Left => self.cur = self.cur.saturating_sub(1),
            Key::Right => self.cur = (self.cur + 1).min(n),
            Key::Home => self.cur = 0,
            Key::End => self.cur = n,
            Key::Backspace | Key::Delete => {}
            _ => return false,
        }
        true
    }

    pub fn label(&self, _mode: Mode) -> String {
        match &self.kind {
            TextKind::Reason(_) => " reason for removal > ".into(),
            TextKind::Reopen => " note for reopening > ".into(),
            TextKind::Split(_) => " split into titles, separated by ; > ".into(),
            TextKind::Proof(_) => " proof command > ".into(),
            TextKind::Add { step, .. } => format!(" new task, {} > ", ADD_STEPS[(*step).min(3)]),
            TextKind::Field(_, f) => format!(" {f} > "),
            TextKind::Cmd => " ; ".into(),
            TextKind::DelValue { kind, .. } => format!(" {kind} deliverable, value > "),
            TextKind::DelExplain { kind, vals, .. } => format!(" {kind} deliverable, {} ({}/{}) > ", crate::deliverable::EXPLAIN_PARTS[vals.len().min(4)], vals.len() + 1, crate::deliverable::EXPLAIN_PARTS.len()),
            TextKind::DelEdit { .. } => " deliverable, new value > ".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Fields(u32),
    Statuses(u32),
    Del(u32),
    DelKind(u32),
    Stores,
}

impl Menu {
    pub fn title(&self) -> &'static str {
        match self {
            Menu::Fields(_) => "edit a field",
            Menu::Statuses(_) => "set the status",
            Menu::Del(_) => "deliverables",
            Menu::DelKind(_) => "add a deliverable: choose its type",
            Menu::Stores => "switch to a store",
        }
    }

    /// The keys of the menu and what each does; drawn as a list so it fits every width.
    pub fn entries(&self) -> Vec<(char, String)> {
        match self {
            Menu::Fields(_) => FIELD_KEYS.iter().map(|(c, f)| (*c, f.to_string())).collect(),
            Menu::Statuses(_) => STATUS_KEYS.iter().map(|(c, n)| (*c, if *n == "removed" { "removed (asks for a reason)".to_string() } else { n.to_string() })).collect(),
            Menu::Del(_) => vec![('a', "add a deliverable".into()), ('r', "record the picked one again".into()), ('e', "edit the picked one's value".into()), ('x', "remove the picked one".into())],
            Menu::DelKind(_) => KIND_KEYS.iter().map(|(c, k)| (*c, k.to_string())).collect(),
            Menu::Stores => vec![],
        }
    }
}

/// Output of a command that is longer than one line, shown over the panes.
pub struct Overlay {
    pub title: String,
    pub lines: Vec<String>,
    pub top: usize,
}

/// What to do next after a refusal, so a red line is never a dead end.
pub fn next_step(err: &str) -> Option<&'static str> {
    [
        ("not approved by the owner", "pick the deliverable with [ and ], approve it with a, then press d"),
        ("no deliverable", "add one with D, then a"),
        ("not recorded yet", "record it with D then r, then approve it with a"),
        ("changed since it was recorded", "record it again with D then r, then approve it with a"),
        ("is not done or removed", "finish or remove the child tasks first"),
        ("uncommitted", "commit or discard the changes in tasks first"),
        ("removed needs a reason", "press X and type the reason"),
    ]
    .iter()
    .find(|(k, _)| err.contains(k))
    .map(|(_, v)| *v)
}

impl App {
    pub(crate) fn open_text(&mut self, kind: TextKind, text: &str) {
        self.input = Input::Text(TextIn::with(kind, text));
    }

    /// The tasks a change acts on: every marked task, else the selected one.
    pub fn targets(&self) -> Vec<u32> {
        if self.marked.is_empty() {
            return self.sel_task().into_iter().collect();
        }
        let mut v: Vec<u32> = self.marked.iter().copied().collect();
        v.sort_unstable();
        v
    }

    /// Search results, without the tasks being moved and their descendants while a move is open.
    pub fn results(&self, q: &str) -> Vec<u32> {
        let mut r = self.search(q, 200);
        if matches!(self.input, Input::Move(_)) {
            r.retain(|id| !self.move_ids.iter().any(|m| m == id || tree::is_descendant(&self.tasks, *id, *m)));
        }
        r
    }

    /// `open_task` is the task a menu or prompt was opened for (the task page's task); marks still win, else the tree selection is used.
    pub(crate) fn apply_status(&mut self, open_task: Option<u32>, status: &str, reason: &str) {
        let ids = if self.marked.is_empty() { open_task.into_iter().chain(self.sel_task().filter(|_| open_task.is_none())).collect() } else { self.targets() };
        for id in &ids {
            let s = id.to_string();
            let mut a = vec!["status", &s, status];
            if !reason.is_empty() {
                a.extend(["--reason", reason]);
            }
            if !self.exec(&a) {
                return;
            }
        }
        self.marked.clear();
    }

    /// Open the editor of ask, act and discuss with some text in it.
    pub(crate) fn open_editor(&mut self, text: &str) {
        self.input = Input::Editor(crate::textbuf::Buf::from(text));
    }

    /// One key in the editor: typed characters go in, every other key runs the action `editor.keys` binds it to.
    pub(crate) fn editor_key(&mut self, k: Key, mut b: crate::textbuf::Buf) -> bool {
        use crate::textbuf::Action;
        match (&k, self.keymap.action(&k)) {
            (Key::Char(c), _) if !c.is_control() => b.insert(*c),
            (Key::Tab, None) => self.mode = self.mode.next(),
            (_, Some(Action::Send)) => {
                self.input = Input::None;
                if let Some(id) = self.sel_task() {
                    self.ask_active_session(id, b.text().trim());
                }
                return true;
            }
            (_, Some(Action::Cancel)) => {
                self.input = Input::None;
                return true;
            }
            (_, Some(Action::OpenExternal)) => return self.request_prompt_editor(b),
            (_, Some(a)) => {
                b.apply(a);
            }
            _ => {}
        }
        self.input = Input::Editor(b);
        true
    }

    /// Write the text to a file and ask the terminal loop to run `$EDITOR` on it; id 0 marks it as the prompt, not a brief.
    fn request_prompt_editor(&mut self, b: crate::textbuf::Buf) -> bool {
        let path = crate::git::run_git(&self.root, &["rev-parse", "--git-path", "agentmon-prompt.md"]).map(|r| self.root.join(r.trim()));
        match path.and_then(|p| std::fs::write(&p, format!("{}\n", b.text())).map(|_| p).map_err(|e| e.to_string())) {
            Ok(p) => self.editor_request = Some((0, p)),
            Err(e) => self.flash(false, e),
        }
        self.input = Input::Editor(b);
        true
    }

    pub(crate) fn text_key(&mut self, k: Key, mut t: TextIn) -> bool {
        match k {
            Key::Esc => self.input = Input::None,
            Key::Enter => self.text_submit(t),
            Key::Tab if t.kind == TextKind::Cmd => {
                self.complete(&mut t);
                self.input = Input::Text(t);
            }
            Key::Up | Key::Down if t.kind == TextKind::Cmd => {
                self.recall(matches!(k, Key::Up), &mut t);
                self.input = Input::Text(t);
            }
            _ => {
                t.edit(&k);
                self.input = Input::Text(t);
            }
        }
        true
    }

    fn recall(&mut self, older: bool, t: &mut TextIn) {
        let n = self.cmd_hist.len();
        if n == 0 {
            return;
        }
        self.hist_i = if older { self.hist_i.saturating_sub(1).min(n - 1) } else { (self.hist_i + 1).min(n) };
        let line = self.cmd_hist.get(self.hist_i).cloned().unwrap_or_default();
        *t = TextIn::with(TextKind::Cmd, &line);
    }

    /// Tab: complete the subcommand, or the field name after `update @`.
    fn complete(&mut self, t: &mut TextIn) {
        let before: String = t.text.chars().take(t.cur).collect();
        let words: Vec<&str> = before.split(' ').collect();
        let (start, word) = (before.len() - words.last().map_or(0, |w| w.len()), *words.last().unwrap_or(&""));
        let pool: Vec<&str> = match (words.len(), words.first()) {
            (1, _) => cli::command_words(),
            (3, Some(&"update")) => Field::ALL.iter().filter(|f| f.is_updatable()).map(|f| f.as_str()).collect(),
            _ => vec![],
        };
        let hits: Vec<&str> = pool.into_iter().filter(|c| c.starts_with(word)).collect();
        let Some(first) = hits.first() else { return };
        let common = hits.iter().fold(first.to_string(), |acc, h| acc.chars().zip(h.chars()).take_while(|(a, b)| a == b).map(|x| x.0).collect());
        let rest: String = t.text.chars().skip(t.cur).collect();
        let head = &before[..start];
        *t = TextIn::with(TextKind::Cmd, &format!("{head}{common}"));
        t.text.push_str(&rest);
        if hits.len() > 1 {
            self.flash(true, hits.join("  "));
        }
    }

    fn text_submit(&mut self, t: TextIn) {
        self.input = Input::None;
        let text = t.text.clone();
        match t.kind {
            TextKind::Reason(id) => self.apply_status(Some(id), "removed", &text),
            TextKind::Reopen => self.apply_status(None, "todo", &text),
            TextKind::Split(id) => {
                let who = tree::find(&self.tasks, id).map_or(crate::task::Who::Ai, |t| t.who_or_ai()).to_string();
                let parent = id.to_string();
                for title in text.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    if !self.exec(&["add", title, "--parent", &parent, "--who", &who, "--no-brief"]) {
                        return;
                    }
                }
            }
            TextKind::Proof(id) => {
                let repo = tree::find(&self.tasks, id).and_then(|x| x.get("dir")).filter(|d| !d.is_empty()).map(String::from).unwrap_or_else(|| self.root.to_string_lossy().to_string());
                let mut a = vec!["proof-run".to_string(), id.to_string(), repo];
                a.extend(text.split_whitespace().map(String::from));
                let refs: Vec<&str> = a.iter().map(|s| s.as_str()).collect();
                self.exec(&refs);
            }
            TextKind::Add { parent, step, mut vals } => {
                vals.push(text);
                if step < 3 {
                    self.open_text(TextKind::Add { parent, step: step + 1, vals }, "");
                } else {
                    self.add_task(parent, &vals);
                }
            }
            TextKind::Field(id, f) => {
                let s = id.to_string();
                self.exec(&["update", &s, f, &text]);
            }
            TextKind::Cmd => {
                if !self.run_cmdline(&text) {
                    self.open_text(TextKind::Cmd, &text);
                }
            }
            // the value is only the first prompt: the deliverable is added once its five explanation parts are typed
            TextKind::DelValue { id, kind } => self.open_text(TextKind::DelExplain { id, kind, value: text, vals: vec![] }, ""),
            TextKind::DelExplain { id, kind, value, mut vals } => {
                let part = text.trim().to_string();
                if part.is_empty() || part.contains('|') {
                    self.flash(false, format!("{} is empty or has a |", crate::deliverable::EXPLAIN_PARTS[vals.len()]));
                    return self.open_text(TextKind::DelExplain { id, kind, value, vals }, &text);
                }
                vals.push(part);
                if vals.len() < crate::deliverable::EXPLAIN_PARTS.len() {
                    self.open_text(TextKind::DelExplain { id, kind, value, vals }, "");
                } else {
                    let s = id.to_string();
                    self.exec(&["deliverable", "add", &s, kind.as_str(), &value, "--no-title", "--explain", &vals.join("|")]); // titled afterwards with `deliverable title`
                }
            }
            TextKind::DelEdit { id, index } => {
                let (s, i) = (id.to_string(), index.to_string());
                self.exec(&["deliverable", "edit", &s, &i, &text]);
            }
        }
    }

    fn add_task(&mut self, parent: Option<u32>, vals: &[String]) {
        // empty means ai; "a" and "h" or any start of the word is enough
        let typed = vals[1].trim();
        let who = if typed.is_empty() { Some(crate::task::Who::Ai) } else { crate::task::Who::ALL.iter().copied().find(|w| w.as_str().starts_with(typed)) };
        let Some(who) = who else { return self.flash(false, format!("who is a or h, not {typed}")) };
        let mut a = vec!["add".to_string(), vals[0].clone(), "--who".into(), who.to_string(), "--no-brief".into()]; // typed on the screen: the brief is written on the task page
        for (flag, v) in [("--effort", &vals[2]), ("--deadline", &vals[3])] {
            if !v.trim().is_empty() {
                a.extend([flag.to_string(), v.trim().to_string()]);
            }
        }
        match parent {
            Some(p) => a.extend(["--parent".to_string(), p.to_string()]),
            None => a.push("--root".to_string()), // the # key: a task on purpose in no chain
        }
        let refs: Vec<&str> = a.iter().map(|s| s.as_str()).collect();
        if self.exec(&refs) {
            if let Some(id) = self.msg.as_ref().and_then(|m| m.1.strip_prefix("added ")).and_then(|n| n.parse().ok()) {
                self.view = View::Tasks;
                self.focus_item(id);
            }
        }
    }

    /// Run a command line: `@` is the selected task, `marked` every marked task. Returns false when it failed.
    pub(crate) fn run_cmdline(&mut self, line: &str) -> bool {
        let words = match cli::split_args(line) {
            Ok(w) => w,
            Err(e) => return self.refuse(&e),
        };
        if words.is_empty() {
            return true;
        }
        if self.cmd_hist.last().map(|x| x.as_str()) != Some(line) {
            self.cmd_hist.push(line.to_string());
        }
        self.hist_i = self.cmd_hist.len();
        let by_marked = words.iter().any(|w| w == "marked");
        let ids: Vec<Option<u32>> = if by_marked { self.targets().into_iter().map(Some).collect() } else { vec![self.sel_task()] };
        if words.iter().any(|w| w == "@" || w == "marked") && ids.iter().all(|i| i.is_none()) {
            return self.refuse("@ and marked need a selected task");
        }
        let store = Store::open(&self.root);
        let mut out = Vec::new();
        for id in ids {
            let run: Vec<String> = words.iter().map(|w| if w == "@" || w == "marked" { id.map(|i| i.to_string()).unwrap_or_default() } else { w.clone() }).collect();
            match cli::run(run, &store, &Actor::Owner, &self.now) {
                Ok(o) => out.push(o),
                Err(e) => return self.refuse(&e),
            }
        }
        if by_marked {
            self.marked.clear();
        }
        let text = out.join("\n");
        if text.lines().count() > 1 {
            self.overlay = Some(Overlay { title: line.to_string(), lines: text.lines().map(String::from).collect(), top: 0 });
        } else {
            self.flash(true, if text.is_empty() { "done".to_string() } else { text });
        }
        self.reload();
        true
    }

    fn refuse(&mut self, e: &str) -> bool {
        self.flash(false, e.to_string());
        false
    }

    pub(crate) fn overlay_key(&mut self, k: Key) -> bool {
        let Some(o) = self.overlay.as_mut() else { return true };
        let shown = self.size.1.saturating_sub(3);
        let max = o.lines.len().saturating_sub(shown);
        let (half, page) = ((shown / 2).max(1), shown.saturating_sub(1).max(1));
        match k {
            Key::Esc | Key::Char('q') => self.overlay = None,
            Key::Down | Key::Char('j') => o.top = (o.top + 1).min(max),
            Key::Up | Key::Char('k') => o.top = o.top.saturating_sub(1),
            Key::PageDown | Key::Char('\u{6}') => o.top = (o.top + page).min(max),
            Key::PageUp | Key::Char('\u{2}') => o.top = o.top.saturating_sub(page),
            Key::Char('\u{4}') => o.top = (o.top + half).min(max),
            Key::Char('\u{15}') => o.top = o.top.saturating_sub(half),
            Key::Char('g') | Key::Home => o.top = 0,
            Key::Char('G') | Key::End => o.top = max,
            _ => {}
        }
        true
    }

    pub(crate) fn store_list(&self) -> Vec<crate::stores::StoreRef> {
        crate::stores::list(&crate::stores::home(&self.root))
    }

    /// The store before or after the open one, wrapping round, like tmux's previous and next session.
    pub(crate) fn cycle_store(&mut self, by: isize) {
        let all = self.store_list();
        if all.len() < 2 {
            return self.flash(false, "only one store is known; list others as store.NAME = path in agent-monitor.conf");
        }
        let here = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let at = all.iter().position(|s| std::fs::canonicalize(&s.root).unwrap_or_else(|_| s.root.clone()) == here).unwrap_or(0);
        let next = &all[(at as isize + by).rem_euclid(all.len() as isize) as usize];
        self.flash(true, format!("opening store {}", next.name));
        self.switch_to = Some(next.root.clone());
    }

    pub(crate) fn menu_key(&mut self, k: Key, m: Menu) -> bool {
        let Key::Char(c) = k else {
            if k == Key::Esc {
                self.input = Input::None;
            }
            return true;
        };
        let pick = |keys: &[(char, &'static str)]| keys.iter().find(|x| x.0 == c).map(|x| x.1);
        match m {
            Menu::Fields(id) => {
                if let Some(f) = FIELD_KEYS.iter().find(|x| x.0 == c).map(|x| x.1.as_str()) {
                    let cur = tree::find(&self.tasks, id).and_then(|t| t.get(f)).unwrap_or("").to_string();
                    self.open_text(TextKind::Field(id, f), &cur);
                }
            }
            Menu::Statuses(id) => match pick(&STATUS_KEYS) {
                Some("removed") => self.open_text(TextKind::Reason(id), ""),
                Some(s) => {
                    self.input = Input::None;
                    self.apply_status(Some(id), s, "");
                }
                None => {}
            },
            Menu::Del(id) => {
                let s = id.to_string();
                match c {
                    'a' => self.input = Input::Menu(Menu::DelKind(id)),
                    'r' => {
                        self.input = Input::None;
                        self.exec(&["deliverable", "record", &s, &self.dsel.to_string()]);
                    }
                    'x' => {
                        self.input = Input::None;
                        self.exec(&["deliverable", "remove", &s, &self.dsel.to_string()]);
                    }
                    'e' => {
                        let cur = tree::find(&self.tasks, id).and_then(|t| Store::deliverables(t).ok()).and_then(|d| d.get(self.dsel).map(|x| x.value.clone())).unwrap_or_default();
                        self.open_text(TextKind::DelEdit { id, index: self.dsel }, &cur);
                    }
                    _ => {}
                }
            }
            Menu::Stores => {
                let all = self.store_list();
                match c.to_digit(10).and_then(|n| all.get((n as usize).checked_sub(1)?)) {
                    Some(s) => {
                        self.input = Input::None;
                        self.switch_to = Some(s.root.clone());
                    }
                    None => {}
                }
            }
            Menu::DelKind(id) => {
                if let Some(kind) = KIND_KEYS.iter().find(|x| x.0 == c).map(|x| x.1) {
                    self.open_text(TextKind::DelValue { id, kind }, "");
                }
            }
        }
        true
    }

    /// Typing in search or in the move picker. Enter in a search keeps the results and lets the task keys act on them.
    pub(crate) fn search_key(&mut self, k: Key, mut q: String, moving: bool) -> bool {
        if !moving && self.browse {
            match k {
                Key::Esc => {
                    self.browse = false;
                    self.input = Input::None;
                    self.tsel = self.tree_tsel;
                }
                // Enter opens the task's page at once; the search, the list and the cursor stay as they are, so Esc on the page comes back to them
                Key::Enter => match self.results(&q).get(self.tsel).copied() {
                    Some(id) => self.open_page(Page::Task(id)),
                    None => self.flash(false, "no task on this row"),
                },
                Key::Char('/') => self.browse = false,
                Key::Char('j') | Key::Down => self.move_sel(1),
                Key::Char('k') | Key::Up => self.move_sel(-1),
                other => {
                    let id = self.sel_task();
                    return self.task_key(other, id);
                }
            }
            return true;
        }
        let set = |a: &mut App, q: String| a.input = if moving { Input::Move(q) } else { Input::Search(q) };
        match k {
            Key::Esc => {
                self.input = Input::None;
                if !moving {
                    self.tsel = self.tree_tsel;
                }
            }
            Key::Enter if moving => self.finish_move(self.results(&q).get(self.tsel).copied()),
            Key::Tab if moving => self.finish_move(None),
            Key::Enter => self.browse = !self.results(&q).is_empty() || self.browse,
            Key::Backspace => {
                q.pop();
                self.tsel = 0;
                set(self, q);
            }
            Key::Up => self.move_sel(-1),
            Key::Down => self.move_sel(1),
            Key::Char(c) => {
                q.push(c);
                self.tsel = 0;
                set(self, q);
            }
            _ => {}
        }
        true
    }

    /// Move the picked tasks under `target`, or to the root when there is none.
    fn finish_move(&mut self, target: Option<u32>) {
        let parent = target.map(|p| p.to_string()).unwrap_or_default();
        let ids = std::mem::take(&mut self.move_ids);
        self.input = Input::None;
        for id in ids {
            if !self.exec(&["update", &id.to_string(), "parent", &parent]) {
                return;
            }
        }
        self.marked.clear();
    }

    /// The command bound to a key in the config, if any.
    pub(crate) fn bound(&self, c: char) -> Option<String> {
        self.bindings.iter().find(|b| b.0 == c).map(|b| b.1.clone())
    }

    /// Ask and act: the text goes to the inbox of the task, and the hook in the session working on it shows it to the agent.
    /// No session is started here; a fresh session starts only on renew.
    pub(crate) fn ask_active_session(&mut self, id: u32, text: &str) {
        // every live session, the one working on this task first (the default pick)
        let mut live: Vec<&crate::queue::Session> = self.sessions.iter().filter(|s| !s.ended && s.state != crate::event::State::Done).collect();
        live.sort_by_key(|s| s.task != Some(id));
        if live.is_empty() {
            return self.flash(false, format!("no active session: press R to start a fresh one for task {id}, then ask again"));
        }
        let list = live
            .iter()
            .map(|s| {
                let via = if crate::inbox::socket_of(&self.root, &s.id).is_some() { "socket" } else { "inbox only" };
                (s.id.clone(), format!("{} {}  {}  {}  last {}  [{via}]", s.agent, if s.name.is_empty() { s.id.chars().take(8).collect::<String>() } else { s.name.clone() }, s.state, s.task.map_or("no task".to_string(), |t| format!("task {t}")), s.last))
            })
            .collect();
        self.input = Input::Pick { id, mode: self.mode.word(), text: text.to_string(), list };
    }

    /// Send the message to the one chosen session (not to every session of the task).
    pub(crate) fn send_to_session(&mut self, id: u32, mode: &str, text: &str, session: &str) {
        // exec shows the result: sent through the socket, or queued in the inbox and why
        self.exec(&["ask", &id.to_string(), mode, text, "--session", session]);
    }

    /// Write `git show` of a `repo@ref` code deliverable to a .diff file in the store's git folder (not the task folder); returns its path.
    pub(crate) fn code_diff(&self, value: &str) -> Result<String, String> {
        let (repo, r) = value.split_once('@').ok_or("code value must be repo@ref")?;
        let text = crate::git::run_git(&crate::deliverable::locate(&self.root, repo), &["show", "--stat", "--patch", r])?;
        let safe: String = r.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let rel = crate::git::run_git(&self.root, &["rev-parse", "--git-path", &format!("agentmon-code-{safe}.diff")])?;
        let path = self.root.join(rel);
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        Ok(path.to_string_lossy().to_string())
    }

    /// Write the brief to a temporary file and ask the terminal loop to open the editor on it.
    pub(crate) fn request_editor(&mut self, id: u32) {
        let Some(t) = tree::find(&self.tasks, id) else { return };
        let Ok(rel) = crate::git::run_git(&self.root, &["rev-parse", "--git-path", &format!("agentmon-brief-{id}.md")]) else { return };
        let path = self.root.join(rel);
        match std::fs::write(&path, format!("{}\n", t.description())) {
            Ok(()) => self.editor_request = Some((id, path)),
            Err(e) => self.flash(false, e.to_string()),
        }
    }

    /// Read the edited brief back through the describe subcommand and remove the temporary file.
    pub fn finish_editor(&mut self, id: u32, path: &PathBuf) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let _ = std::fs::remove_file(path);
        self.editor_request = None;
        if id == 0 {
            // the prompt came back from $EDITOR: it is the text of the editor pane again
            self.open_editor(text.trim_end_matches('\n'));
            return;
        }
        let s = id.to_string();
        self.exec(&["describe", &s, &text]);
    }

    pub(crate) fn show_history(&mut self) {
        let Some(id) = self.sel_task() else { return };
        match cli::run(vec!["history".into(), id.to_string()], &Store::open(&self.root), &Actor::Owner, &self.now) {
            Ok(h) => self.overlay = Some(Overlay { title: format!("history of task {id}"), lines: h.lines().map(String::from).collect(), top: 0 }),
            Err(e) => self.flash(false, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::git::run_git;
    use crate::status::Status;

    const NOW: &str = "2026-12-24 10:00";

    /// A real store with three tasks: 1 is a root, 2 and 3 are its children; the screen is open on the Tasks view.
    fn app(name: &str) -> App {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]).unwrap();
        let s = Store::open(&root);
        let r = s.add(&Actor::Owner, crate::store::NewTask { title: "old title", parent: None, who: crate::task::Who::Ai, ..Default::default() }, NOW).unwrap();
        s.add(&Actor::Owner, crate::store::NewTask { title: "second", parent: Some(r), who: crate::task::Who::Ai, ..Default::default() }, NOW).unwrap();
        s.add(&Actor::Owner, crate::store::NewTask { title: "third", parent: Some(r), who: crate::task::Who::Human, ..Default::default() }, NOW).unwrap();
        let mut a = App::load(root, false).unwrap();
        a.size = (120, 30);
        a.key(Key::Char('t'));
        a
    }

    fn type_line(a: &mut App, text: &str) {
        for c in text.chars() {
            a.key(Key::Char(c));
        }
        a.key(Key::Enter);
    }

    fn task(a: &App, id: u32) -> crate::task::Task {
        Store::open(&a.root).get(id).unwrap()
    }

    /// Review needs a recorded deliverable: give a task one before a test sends it to review.
    fn with_deliverable(a: &App, id: u32) {
        std::fs::write(a.root.join("p.md"), "x").unwrap();
        Store::open(&a.root).add_explained(&Actor::Owner, id, crate::deliverable::Kind::Document, "p.md", NOW).unwrap();
    }

    #[test]
    fn the_status_menu_of_a_task_page_changes_that_task_not_the_tree_selection() {
        let mut a = app("status_menu_page_task");
        assert_eq!(a.sel_task(), Some(1), "the tree cursor is on the first task");
        a.pages.push(crate::ui::Page::Task(3));
        a.input = Input::Menu(Menu::Statuses(3));
        a.key(Key::Char('g')); // doing
        assert_eq!(task(&a, 3).status(), Ok(crate::status::Status::Doing), "the open task changed");
        assert_eq!(task(&a, 1).status(), Ok(crate::status::Status::Todo), "the selected task did not");
    }

    #[test]
    fn text_input_cursor_prefill_and_clear() {
        let mut t = TextIn::with(TextKind::Cmd, "helo");
        assert_eq!(t.shown(), "helo▏");
        t.edit(&Key::Left);
        t.edit(&Key::Char('l'));
        assert_eq!((t.text.as_str(), t.cur), ("hello", 4));
        t.edit(&Key::Home);
        t.edit(&Key::Delete);
        assert_eq!(t.text, "ello");
        t.edit(&Key::End);
        t.edit(&Key::Backspace);
        t.edit(&Key::Left);
        t.edit(&Key::Left);
        assert_eq!(t.shown(), "e▏ll");
        t.edit(&Key::Backspace);
        t.edit(&Key::Backspace);
        assert_eq!((t.text.as_str(), t.cur), ("ll", 0), "backspace at the start does nothing");
        t.edit(&Key::Char('é'));
        assert_eq!(t.text, "éll", "multi-byte characters stay whole");
        t.edit(&Key::Char('\u{15}'));
        assert_eq!((t.text.as_str(), t.cur), ("", 0));
        assert!(!t.edit(&Key::Enter) && !t.edit(&Key::Tab));
        // an edit prompt opens prefilled with the current value
        let mut a = app("text_input");
        a.key(Key::Char('e'));
        a.key(Key::Char('t'));
        match &a.input {
            Input::Text(t) => assert_eq!((t.text.as_str(), t.cur), ("old title", 9)),
            other => panic!("{other:?}"),
        }
        a.key(Key::Home);
        a.key(Key::Delete);
        a.key(Key::Char('O'));
        a.key(Key::Enter);
        assert_eq!(task(&a, 1).title(), "Old title");
    }

    #[test]
    fn edit_menus_write_every_field_and_the_status_menu_reaches_every_status() {
        let mut a = app("menus");
        for (key, field, value) in [('d', "deadline", "2027-02-01"), ('e', "effort", "3:00"), ('p', "priority", "A"), ('g', "tags", "x,y"), ('w', "who", "human"), ('a', "after", "2"), ('s', "scheduled", "2027-01-01")] {
            a.key(Key::Char('e'));
            a.key(Key::Char(key));
            a.key(Key::Char('\u{15}'));
            type_line(&mut a, value);
            assert_eq!(task(&a, 1).get(field), Some(value), "{field}");
        }
        // every status is reachable from the status menu, also on a done task
        with_deliverable(&a, 1);
        for (key, want) in [('t', Status::Todo), ('n', Status::Next), ('g', Status::Doing), ('r', Status::Review), ('w', Status::Wait)] {
            a.key(Key::Char('s'));
            a.key(Key::Char(key));
            assert_eq!(task(&a, 1).status(), Ok(want), "{key}");
        }
        a.key(Key::Char('s'));
        a.key(Key::Char('x'));
        type_line(&mut a, "not needed");
        assert_eq!(task(&a, 1).status(), Ok(Status::Cancelled));
        assert!(task(&a, 1).log_lines().last().unwrap().contains("removed (not needed)"));
        // Esc leaves a menu and a prompt without a change
        let n = run_git(&a.root, &["rev-list", "--count", "HEAD"]).unwrap();
        a.key(Key::Char('e'));
        a.key(Key::Esc);
        a.key(Key::Char('e'));
        a.key(Key::Char('t'));
        a.key(Key::Esc);
        assert_eq!(run_git(&a.root, &["rev-list", "--count", "HEAD"]).unwrap(), n);
    }

    #[test]
    fn command_line_runs_any_task_command_with_at_and_keeps_a_failed_line() {
        let mut a = app("cmdline");
        a.key(Key::Char('j'));
        assert_eq!(a.sel_task(), Some(2));
        a.key(Key::Char(';'));
        type_line(&mut a, "update @ title \"two words\"");
        assert_eq!(task(&a, 2).title(), "two words", "@ is the selected task and quotes keep a word together");
        // a failed command shows its error and keeps the line for editing
        a.key(Key::Char(';'));
        type_line(&mut a, "status @ bogus");
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("unknown status")));
        match &a.input {
            Input::Text(t) => assert_eq!((t.kind.clone(), t.text.as_str()), (TextKind::Cmd, "status @ bogus")),
            other => panic!("{other:?}"),
        }
        a.key(Key::Esc);
        a.key(Key::Esc);
        // output longer than a line opens a scrollable overlay; Esc closes it
        a.key(Key::Char(';'));
        type_line(&mut a, "show @");
        assert!(a.overlay.as_ref().is_some_and(|o| o.lines.len() > 3));
        let f = a.render(120, 30).join("\n");
        assert!(f.contains("show @") && f.contains("two words"));
        a.key(Key::Esc);
        assert!(a.overlay.is_none());
        // history recall and Tab completion
        a.key(Key::Char(';'));
        a.key(Key::Up);
        assert!(matches!(&a.input, Input::Text(t) if t.text == "show @"));
        a.key(Key::Esc);
        a.key(Key::Char(';'));
        for c in "hist".chars() {
            a.key(Key::Char(c));
        }
        a.key(Key::Tab);
        assert!(matches!(&a.input, Input::Text(t) if t.text == "history"));
        a.key(Key::Esc);
        // commands the screen has no key for still work: a command without @ and one with a missing task
        a.key(Key::Char(';'));
        type_line(&mut a, "check");
        assert!(a.msg.is_some() || a.overlay.is_some());
        a.key(Key::Esc);
        a.key(Key::Char(';'));
        type_line(&mut a, "add \"made here\" --who human --parent 1 --no-brief");
        assert!(Store::open(&a.root).load_all().unwrap().iter().any(|t| t.title() == "made here"));
    }

    #[test]
    fn bound_key_runs_its_command_and_a_clash_is_refused() {
        let mut a = app("bound");
        let conf = "key.W = status @ wait\nkey.x = status @ done\nkey.W = status @ done\nkey.Y = log @ \"from a bound key\"";
        let (ok, errs) = Config::parse(conf).bindings(RESERVED);
        assert_eq!(ok.iter().map(|b| b.0).collect::<String>(), "WY");
        assert!(errs.iter().any(|e| e.contains("key.x") && e.contains("already used")));
        assert!(errs.iter().any(|e| e.contains("key.W") && e.contains("twice")));
        std::fs::write(a.root.join("agent-monitor.conf"), conf).unwrap();
        a.reload();
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("key.x")), "the clash is shown when the file is read");
        a.key(Key::Esc);
        a.key(Key::Char('W'));
        assert_eq!(task(&a, 1).status(), Ok(Status::Wait));
        a.key(Key::Char('Y'));
        assert!(task(&a, 1).log_lines().last().unwrap().contains("from a bound key"));
    }

    #[test]
    fn create_keys_make_child_sibling_and_root_and_move_picks_a_parent() {
        let mut a = app("create");
        a.key(Key::Char('j'));
        // = makes a sibling of the selected task (same parent), with who, effort and deadline from the form
        a.key(Key::Char('='));
        type_line(&mut a, "sibling");
        type_line(&mut a, "h");
        type_line(&mut a, "1:30");
        type_line(&mut a, "2027-03-01");
        let t = Store::open(&a.root).load_all().unwrap().into_iter().find(|t| t.title() == "sibling").unwrap();
        assert_eq!((t.parent(), t.get("who"), t.get("effort"), t.get("deadline")), (Some(1), Some("human"), Some("1:30"), Some("2027-03-01")));
        assert_eq!(a.sel_task(), Some(t.id()), "the new task is selected");
        // # makes a root, + a child with Enter skipping the optional fields
        a.key(Key::Char('#'));
        for v in ["a root", "", "", ""] {
            type_line(&mut a, v);
        }
        let root = Store::open(&a.root).load_all().unwrap().into_iter().find(|t| t.title() == "a root").unwrap();
        assert_eq!((root.parent(), root.get("who")), (None, Some("ai")));
        a.key(Key::Char('+'));
        for v in ["a child", "", "", ""] {
            type_line(&mut a, v);
        }
        assert!(Store::open(&a.root).load_all().unwrap().iter().any(|t| t.title() == "a child" && t.parent() == Some(root.id())));
        // a bad who is refused and nothing is made
        let n = Store::open(&a.root).load_all().unwrap().len();
        a.key(Key::Char('#'));
        for v in ["bad", "robot", "", ""] {
            type_line(&mut a, v);
        }
        assert_eq!(Store::open(&a.root).load_all().unwrap().len(), n);
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("who is a or h")));
        a.key(Key::Esc);
        // M picks the new parent from a search; the task and its descendants are not offered
        a.focus_item(2);
        a.key(Key::Char('M'));
        assert!(matches!(a.input, Input::Move(_)));
        for c in "title".chars() {
            a.key(Key::Char(c));
        }
        assert!(!a.results("title").contains(&2));
        for _ in 0..5 {
            a.key(Key::Backspace);
        }
        for c in "a root".chars() {
            a.key(Key::Char(c));
        }
        a.key(Key::Enter);
        assert_eq!(task(&a, 2).parent(), Some(root.id()));
        // Tab moves to the root
        a.focus_item(2);
        a.key(Key::Char('M'));
        a.key(Key::Tab);
        assert_eq!(task(&a, 2).parent(), None);
    }

    #[test]
    fn deliverable_menu_adds_records_edits_and_removes() {
        let mut a = app("del_menu");
        std::fs::write(a.root.join("a.md"), "a").unwrap();
        std::fs::write(a.root.join("b.md"), "b").unwrap();
        a.key(Key::Char('D'));
        a.key(Key::Char('a'));
        a.key(Key::Char('d'));
        type_line(&mut a, "a.md");
        assert!(Store::deliverables(&task(&a, 1)).unwrap().is_empty(), "the value is only the first prompt: nothing is added before the five parts");
        type_line(&mut a, "a note");
        type_line(&mut a, "bad|part"); // refused at once, the same prompt is asked again with the text still in it
        assert!(Store::deliverables(&task(&a, 1)).unwrap().is_empty());
        a.key(Key::Char('\u{15}')); // Ctrl-U clears the line, as the edit prompt below does
        for part in ["shows the claim", "the first line", "other data", "current"] {
            type_line(&mut a, part);
        }
        let d = Store::deliverables(&task(&a, 1)).unwrap();
        assert_eq!((d[0].kind.as_str(), d[0].value.as_str(), d[0].hash.is_empty()), ("document", "a.md", false));
        assert_eq!(d[0].explanation.len(), 5);
        a.key(Key::Char('D'));
        a.key(Key::Char('e'));
        a.key(Key::Char('\u{15}'));
        type_line(&mut a, "b.md");
        assert_eq!(Store::deliverables(&task(&a, 1)).unwrap()[0].value, "b.md");
        std::fs::write(a.root.join("b.md"), "changed").unwrap();
        a.key(Key::Char('D'));
        a.key(Key::Char('r'));
        a.key(Key::Char('D'));
        a.key(Key::Char('x'));
        assert!(Store::deliverables(&task(&a, 1)).unwrap().is_empty());
        assert!(task(&a, 1).log_lines().last().unwrap().contains("removed deliverable"));
    }

    fn typed(a: &mut App, s: &str) {
        for c in s.chars() {
            a.key(if c == '\n' { Key::Char('\n') } else { Key::Char(c) });
        }
    }

    #[test]
    fn the_ask_editor_is_one_pane_with_newlines_cursor_keys_and_a_cap_on_its_height() {
        let mut a = app("ask_editor");
        a.key(Key::Char('i'));
        assert!(matches!(a.input, Input::Editor(_)));
        typed(&mut a, "first line\nsecond");
        let text = a.render(120, 30).join("\n");
        assert!(text.contains("│ first line") && text.contains("│ second▏") && text.contains(" ask task 1 "), "{text}");
        assert_eq!(text.matches("Enter send").count(), 2, "the rule above the text and the footer hint, no popup: {text}");
        // Emacs keys: line start, kill to the end, yank back elsewhere; Tab changes the mode; undo
        a.key(Key::Char('\u{1}'));
        a.key(Key::Char('\u{b}'));
        a.key(Key::Char('\u{19}'));
        a.key(Key::Tab);
        let Input::Editor(b) = &a.input else { panic!() };
        assert_eq!((b.text(), a.mode.word()), ("first line\nsecond".to_string(), "act"));
        a.key(Key::Alt('b'));
        a.key(Key::Char('\u{1f}'));
        // a long text grows the pane to a third of the screen and then scrolls with the cursor at the bottom
        typed(&mut a, &"x\n".repeat(60));
        typed(&mut a, "THE-LAST");
        let rows = a.render(120, 30);
        assert_eq!(rows.len(), 30);
        let text = rows.join("\n");
        assert!(text.contains("THE-LAST▏") && !text.contains("first line"), "the cursor row stays visible and the top scrolled away");
        assert!(rows.iter().filter(|l| l.contains("│ ")).count() <= 30 / 3, "{text}");
        // Esc leaves, nothing is sent; Enter sends (no live session here, so the screen says press R)
        a.key(Key::Esc);
        assert_eq!(a.input, Input::None);
        a.key(Key::Char('i'));
        typed(&mut a, "question");
        a.key(Key::Enter);
        assert!(a.input == Input::None && matches!(&a.msg, Some((false, m)) if m.contains("press R")), "{:?}", a.msg);
    }

    #[test]
    fn a_pasted_text_keeps_its_newlines_and_the_editor_keys_can_be_rebound_in_a_file() {
        let mut a = app("ask_editor_keys");
        // the terminal turns a paste into plain characters and newlines, so it never fires a key
        for k in crate::term::parse_keys(b"\x1b[200~ab\x01\ncd\x1b[201~") {
            if a.input == Input::None {
                a.key(Key::Char('i'));
            }
            a.key(k);
        }
        let Input::Editor(b) = &a.input else { panic!() };
        assert_eq!(b.text(), "ab\ncd");
        // editor.keys moves send from Enter to C-s and makes Enter a newline
        std::fs::write(a.root.join("editor.keys"), "Enter newline\nC-s send\n").unwrap();
        let (m, errs) = crate::textbuf::Keymap::load(&std::fs::read_to_string(a.root.join("editor.keys")).unwrap());
        assert!(errs.is_empty());
        a.keymap = m;
        a.key(Key::Enter);
        let Input::Editor(b) = &a.input else { panic!() };
        assert_eq!(b.text(), "ab\ncd\n");
        a.key(Key::Char('\u{13}'));
        assert_eq!(a.input, Input::None, "C-s sends now");
        // a broken file is reported at start and the defaults stay
        std::fs::write(a.root.join("editor.keys"), "C-a frobnicate\n").unwrap();
        let b = App::load(a.root.clone(), false).unwrap();
        assert!(matches!(&b.msg, Some((false, m)) if m.contains("frobnicate")) && b.keymap.action(&Key::Enter) == Some(crate::textbuf::Action::Send));
    }

    #[test]
    fn the_prompt_can_go_through_the_external_editor_and_comes_back_into_the_pane() {
        let mut a = app("ask_external");
        a.key(Key::Char('i'));
        typed(&mut a, "draft");
        a.key(Key::Char('\u{7}'));
        let (id, path) = a.editor_request.clone().expect("C-g asks for $EDITOR");
        assert_eq!((id, std::fs::read_to_string(&path).unwrap().trim().to_string()), (0, "draft".to_string()));
        std::fs::write(&path, "long\nedited text\n").unwrap();
        a.finish_editor(id, &path);
        let Input::Editor(b) = &a.input else { panic!("the pane is open again") };
        assert_eq!(b.text(), "long\nedited text");
        assert!(!path.exists() && a.editor_request.is_none());
    }

    #[test]
    fn brief_editor_round_trip_through_describe() {
        let mut a = app("brief");
        a.key(Key::Char('E'));
        let (id, path) = a.editor_request.clone().expect("the screen asks for the editor");
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), "");
        std::fs::write(&path, "written in the editor\nsecond line\n").unwrap();
        a.finish_editor(id, &path);
        assert_eq!(task(&a, 1).description(), "written in the editor\nsecond line");
        assert!(!path.exists() && a.editor_request.is_none());
    }

    #[test]
    fn marked_rows_change_together_and_a_search_result_takes_task_keys() {
        let mut a = app("marks");
        a.key(Key::Char('j'));
        a.key(Key::Char('v'));
        a.key(Key::Char('j'));
        a.key(Key::Char('v'));
        assert_eq!(a.targets(), [2, 3]);
        let f = a.render(120, 30).join("\n");
        assert!(f.contains('*') || f.contains('»'), "marked rows show a mark");
        a.key(Key::Char('x'));
        assert_eq!((task(&a, 2).status(), task(&a, 3).status()), (Ok(Status::Doing), Ok(Status::Doing)));
        assert!(a.marked.is_empty(), "marks clear after the change");
        // marked with the command line, one command per marked task
        a.key(Key::Char('v'));
        a.key(Key::Char('k'));
        a.key(Key::Char('v'));
        a.key(Key::Char(';'));
        type_line(&mut a, "log marked \"seen\"");
        assert!(task(&a, 3).log_lines().last().unwrap().contains("seen") && task(&a, 2).log_lines().last().unwrap().contains("seen"));
        a.key(Key::Esc);
        assert!(a.marked.is_empty(), "Esc clears marks");
        // in the search results the task keys act on the highlighted result
        a.key(Key::Char('/'));
        for c in "third".chars() {
            a.key(Key::Char(c));
        }
        a.key(Key::Enter);
        assert!(a.browse);
        with_deliverable(&a, 3);
        a.key(Key::Char('r'));
        assert_eq!(task(&a, 3).status(), Ok(Status::Review));
        a.key(Key::Char('/'));
        assert!(!a.browse, "/ goes back to typing");
        a.key(Key::Esc);
        assert!(matches!(a.input, Input::None));
    }

    #[test]
    fn undo_key_reverts_the_last_change_and_history_shows_it() {
        let mut a = app("undo_key");
        a.key(Key::Char('x'));
        assert_eq!(task(&a, 1).status(), Ok(Status::Doing));
        a.key(Key::Char('u'));
        assert_eq!(task(&a, 1).status(), Ok(Status::Todo));
        assert!(matches!(&a.msg, Some((true, m)) if m.starts_with("undone")));
        a.key(Key::Char('L'));
        let o = a.overlay.as_ref().expect("history opens an overlay");
        assert!(o.lines.iter().any(|l| l.contains("status: 1 doing")) && o.lines.iter().any(|l| l.contains("Revert")));
    }

    #[test]
    fn help_lists_keys_for_the_selection_and_a_refusal_names_the_next_step() {
        let mut a = app("help");
        // the footer is built from the key table, never cuts a word, and always ends with the help key
        for w in [40, 50, 60, 80, 110, 140] {
            a.size = (w, 30);
            let f = a.render(w, 30);
            let foot = f.last().unwrap().trim_end().to_string();
            assert!(foot.ends_with("? help"), "{w}: {foot}");
            assert!(!foot.contains('…'));
        }
        // help shows the keys of the current view and the new ones
        a.size = (120, 60);
        a.key(Key::Char('?'));
        let h = a.render(120, 60).join("\n");
        for needle in ["Tasks view", "Everywhere", "edit a field", "undo the last change", "command line", "mark the task", "edit the brief"] {
            assert!(h.contains(needle), "{needle}\n{h}");
        }
        a.key(Key::Esc);
        a.key(Key::Char('n'));
        a.key(Key::Char('?'));
        assert!(a.render(120, 60).join("\n").contains("Now view") && !a.render(120, 60).join("\n").contains("edit the brief"));
        a.key(Key::Esc);
        a.key(Key::Char('t'));
        // a refusal names the next step, stays on screen through other keys, and goes with Esc
        a.key(Key::Char('d'));
        let m = match &a.msg {
            Some((false, m)) => m.clone(),
            other => panic!("{other:?}"),
        };
        assert!(m.contains("no deliverable") && m.contains("Next: add one with D"), "{m}");
        a.key(Key::Char('j'));
        assert!(a.msg.is_some(), "a refusal stays until it is dismissed");
        assert!(a.render(120, 30).last().unwrap().contains("Next: add one with D"));
        a.key(Key::Esc);
        assert!(a.msg.is_none());
    }

    #[test]
    fn task_actions_split_reopen_flip_who_and_accept() {
        let mut a = app("actions");
        a.key(Key::Char('j')); // task 2 "second", ai
        a.key(Key::Char('F'));
        assert_eq!(task(&a, 2).get("who"), Some("human"));
        a.key(Key::Char('F'));
        assert_eq!(task(&a, 2).get("who"), Some("ai"));
        a.key(Key::Char('S'));
        type_line(&mut a, "part one; part two;  ");
        let kids: Vec<_> = Store::open(&a.root).load_all().unwrap().into_iter().filter(|t| t.parent() == Some(2)).collect();
        assert_eq!(kids.iter().map(|t| t.title()).collect::<Vec<_>>(), ["part one", "part two"]);
        // reopen: refused on an open task, needs a note on a done one
        a.key(Key::Char('O'));
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("only a done")));
        a.key(Key::Esc);
        let s = Store::open(&a.root);
        for id in [4, 5] {
            s.set_status(&Actor::Owner, id, Status::Cancelled, "dropped", NOW).unwrap();
        }
        assert!(s.set_status(&Actor::Owner, 4, Status::Todo, "", NOW).is_err(), "no note, no reopen");
        a.key(Key::Char('X'));
        type_line(&mut a, "wrong plan");
        a.key(Key::Char('H')); // show closed tasks so the row stays selectable
        assert_eq!(a.sel_task(), Some(2));
        assert_eq!(task(&a, 2).status(), Ok(Status::Cancelled));
        a.key(Key::Char('O'));
        type_line(&mut a, "found a bug");
        assert_eq!(task(&a, 2).status(), Ok(Status::Todo));
        assert!(task(&a, 2).log_lines().last().unwrap().contains("found a bug"));
        // accept removes only the proposed tag
        s.update(&Actor::Owner, 2, "tags", "x,proposed").unwrap();
        a.reload();
        a.key(Key::Char('A'));
        assert_eq!(task(&a, 2).get("tags"), Some("x"));
        a.key(Key::Char('A'));
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("not proposed")));
    }
}
