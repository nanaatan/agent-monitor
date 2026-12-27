//! The text editor of the screen: a multi-line buffer, and the key to action map that drives it.
//! The keys are data (the default list below, overridden line by line by `editor.keys` in the store folder);
//! the buffer only knows named actions. The defaults follow the Claude Code chat box: Enter sends, Ctrl-J is a newline,
//! and the editing keys are the Emacs ones.
use crate::ui::Key;
use std::collections::BTreeMap;

type Snap = (Vec<String>, usize, usize);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Buf {
    lines: Vec<String>,
    /// cursor line and column (in characters)
    pub row: usize,
    pub col: usize,
    kill: String,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    typing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Left,
    Right,
    Up,
    Down,
    LineStart,
    LineEnd,
    WordLeft,
    WordRight,
    BufStart,
    BufEnd,
    Newline,
    DeleteChar,
    Backspace,
    KillWordBack,
    KillWordFwd,
    KillToEnd,
    KillToStart,
    Yank,
    Undo,
    Redo,
    /// the three below are for the screen, not the buffer
    Send,
    Cancel,
    OpenExternal,
}

pub const ACTIONS: [(&str, Action); 23] = [
    ("left", Action::Left),
    ("right", Action::Right),
    ("up", Action::Up),
    ("down", Action::Down),
    ("line-start", Action::LineStart),
    ("line-end", Action::LineEnd),
    ("word-left", Action::WordLeft),
    ("word-right", Action::WordRight),
    ("buffer-start", Action::BufStart),
    ("buffer-end", Action::BufEnd),
    ("newline", Action::Newline),
    ("delete-char", Action::DeleteChar),
    ("backspace", Action::Backspace),
    ("kill-word-back", Action::KillWordBack),
    ("kill-word-forward", Action::KillWordFwd),
    ("kill-to-end", Action::KillToEnd),
    ("kill-to-start", Action::KillToStart),
    ("yank", Action::Yank),
    ("undo", Action::Undo),
    ("redo", Action::Redo),
    ("send", Action::Send),
    ("cancel", Action::Cancel),
    ("open-external", Action::OpenExternal),
];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Buf {
    pub fn new() -> Buf {
        Buf::from("")
    }

    /// The text, with the cursor at its end.
    pub fn from(text: &str) -> Buf {
        let lines: Vec<String> = text.split('\n').map(String::from).collect();
        let (row, col) = (lines.len() - 1, lines[lines.len() - 1].chars().count());
        Buf { lines, row, col, kill: String::new(), undo: vec![], redo: vec![], typing: false }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    fn len(&self, row: usize) -> usize {
        self.lines[row].chars().count()
    }

    fn byte(&self, row: usize, col: usize) -> usize {
        self.lines[row].char_indices().nth(col).map_or(self.lines[row].len(), |x| x.0)
    }

    fn save(&mut self) {
        self.undo.push((self.lines.clone(), self.row, self.col));
        self.redo.clear();
        self.typing = false;
    }

    pub fn insert(&mut self, c: char) {
        if !self.typing {
            self.save();
            self.typing = true;
        }
        let b = self.byte(self.row, self.col);
        self.lines[self.row].insert(b, c);
        self.col += 1;
    }

    fn insert_str(&mut self, s: &str) {
        let b = self.byte(self.row, self.col);
        let tail = self.lines[self.row].split_off(b);
        let mut parts = s.split('\n');
        self.lines[self.row].push_str(parts.next().unwrap_or(""));
        for p in parts {
            self.row += 1;
            self.lines.insert(self.row, p.to_string());
        }
        self.col = self.len(self.row);
        self.lines[self.row].push_str(&tail);
    }

    /// Remove the text between two positions of the buffer and put the cursor at the first one.
    fn cut(&mut self, from: (usize, usize), to: (usize, usize)) -> String {
        let (a, b) = (self.byte(from.0, from.1), self.byte(to.0, to.1));
        let removed = if from.0 == to.0 {
            self.lines[from.0].drain(a..b).collect()
        } else {
            let mut s = self.lines[from.0].split_off(a);
            s.push('\n');
            for r in from.0 + 1..to.0 {
                s.push_str(&self.lines[r]);
                s.push('\n');
            }
            s.push_str(&self.lines[to.0][..b]);
            let tail = self.lines[to.0][b..].to_string();
            self.lines.drain(from.0 + 1..=to.0);
            self.lines[from.0].push_str(&tail);
            s
        };
        (self.row, self.col) = from;
        removed
    }

    fn word_left(&self) -> (usize, usize) {
        if self.col == 0 {
            return if self.row > 0 { (self.row - 1, self.len(self.row - 1)) } else { (0, 0) };
        }
        let cs: Vec<char> = self.lines[self.row].chars().collect();
        let mut c = self.col;
        while c > 0 && !is_word(cs[c - 1]) {
            c -= 1;
        }
        while c > 0 && is_word(cs[c - 1]) {
            c -= 1;
        }
        (self.row, c)
    }

    fn word_right(&self) -> (usize, usize) {
        let n = self.len(self.row);
        if self.col >= n {
            return if self.row + 1 < self.lines.len() { (self.row + 1, 0) } else { (self.row, n) };
        }
        let cs: Vec<char> = self.lines[self.row].chars().collect();
        let mut c = self.col;
        while c < n && !is_word(cs[c]) {
            c += 1;
        }
        while c < n && is_word(cs[c]) {
            c += 1;
        }
        (self.row, c)
    }

    fn kill_to(&mut self, from: (usize, usize), to: (usize, usize)) {
        if from == to {
            return;
        }
        self.save();
        let s = self.cut(from, to);
        // text killed one after another builds up one piece, as in Emacs
        self.kill = s;
    }

    /// Run one action on the text. False for the actions that belong to the screen (send, cancel, open-external).
    pub fn apply(&mut self, a: Action) -> bool {
        let here = (self.row, self.col);
        // any action ends the run of typed characters, which is one undo step
        self.typing = false;
        match a {
            Action::Left if self.col > 0 => self.col -= 1,
            Action::Left if self.row > 0 => (self.row, self.col) = (self.row - 1, self.len(self.row - 1)),
            Action::Right if self.col < self.len(self.row) => self.col += 1,
            Action::Right if self.row + 1 < self.lines.len() => (self.row, self.col) = (self.row + 1, 0),
            Action::Up if self.row > 0 => (self.row, self.col) = (self.row - 1, self.col.min(self.len(self.row - 1))),
            Action::Down if self.row + 1 < self.lines.len() => (self.row, self.col) = (self.row + 1, self.col.min(self.len(self.row + 1))),
            Action::LineStart => self.col = 0,
            Action::LineEnd => self.col = self.len(self.row),
            Action::WordLeft => (self.row, self.col) = self.word_left(),
            Action::WordRight => (self.row, self.col) = self.word_right(),
            Action::BufStart => (self.row, self.col) = (0, 0),
            Action::BufEnd => (self.row, self.col) = (self.lines.len() - 1, self.len(self.lines.len() - 1)),
            Action::Newline => {
                self.save();
                self.insert_str("\n");
            }
            Action::DeleteChar => {
                let to = if self.col < self.len(self.row) { (self.row, self.col + 1) } else if self.row + 1 < self.lines.len() { (self.row + 1, 0) } else { here };
                if to != here {
                    self.save();
                    self.cut(here, to);
                }
            }
            Action::Backspace => {
                let from = if self.col > 0 { (self.row, self.col - 1) } else if self.row > 0 { (self.row - 1, self.len(self.row - 1)) } else { here };
                if from != here {
                    self.save();
                    self.cut(from, here);
                }
            }
            Action::KillWordBack => {
                let from = self.word_left();
                self.kill_to(from, here);
            }
            Action::KillWordFwd => {
                let to = self.word_right();
                self.kill_to(here, to);
            }
            Action::KillToEnd => {
                let to = if self.col < self.len(self.row) { (self.row, self.len(self.row)) } else if self.row + 1 < self.lines.len() { (self.row + 1, 0) } else { here };
                self.kill_to(here, to);
            }
            Action::KillToStart => self.kill_to((self.row, 0), here),
            Action::Yank if !self.kill.is_empty() => {
                self.save();
                let k = self.kill.clone();
                self.insert_str(&k);
            }
            Action::Undo => {
                if let Some((l, r, c)) = self.undo.pop() {
                    self.redo.push((std::mem::replace(&mut self.lines, l), self.row, self.col));
                    (self.row, self.col) = (r, c);
                }
                self.typing = false;
            }
            Action::Redo => {
                if let Some((l, r, c)) = self.redo.pop() {
                    self.undo.push((std::mem::replace(&mut self.lines, l), self.row, self.col));
                    (self.row, self.col) = (r, c);
                }
                self.typing = false;
            }
            Action::Send | Action::Cancel | Action::OpenExternal => return false,
            _ => {}
        }
        true
    }

    /// The cursor as (line in `lines()`, column).
    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }
}

impl Default for Buf {
    fn default() -> Self {
        Buf::new()
    }
}

/// The name a key has in `editor.keys`: C-a, M-f, Enter, Left, and so on; None for a key that cannot be bound.
pub fn key_name(k: &Key) -> Option<String> {
    Some(match k {
        Key::Char(c) if (1..=26).contains(&(*c as u32)) => format!("C-{}", (b'a' + *c as u8 - 1) as char),
        Key::Char('\u{1f}') => "C-_".into(),
        Key::Char(c) if !c.is_control() => return None,
        Key::Alt(c) => format!("M-{c}"),
        Key::Enter => "Enter".into(),
        Key::Esc => "Esc".into(),
        Key::Tab => "Tab".into(),
        Key::Backspace => "Backspace".into(),
        Key::Delete => "Delete".into(),
        Key::Up => "Up".into(),
        Key::Down => "Down".into(),
        Key::Left => "Left".into(),
        Key::Right => "Right".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        _ => return None,
    })
}

/// The keys the editor ships with. A line of `editor.keys` with the same key replaces the default one.
pub const DEFAULT_KEYS: &str = "\
# key   action          (C-x is Ctrl+x, M-x is Alt+x; `none` unbinds a key)
Enter   send
C-j     newline
Esc     cancel
C-g     open-external
C-a     line-start
C-e     line-end
C-f     right
C-b     left
C-n     down
C-p     up
M-f     word-right
M-b     word-left
M-<     buffer-start
M->     buffer-end
C-k     kill-to-end
C-u     kill-to-start
C-w     kill-word-back
M-d     kill-word-forward
C-y     yank
C-d     delete-char
C-_     undo
M-z     redo
Backspace backspace
Delete  delete-char
Left    left
Right   right
Up      up
Down    down
Home    line-start
End     line-end
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap(BTreeMap<String, Action>);

impl Keymap {
    /// The defaults with the user's lines on top. A bad line is reported and skipped; the rest still applies.
    pub fn load(user: &str) -> (Keymap, Vec<String>) {
        let mut map = BTreeMap::new();
        let mut errors = vec![];
        Keymap::parse(DEFAULT_KEYS, &mut map, &mut errors, false);
        Keymap::parse(user, &mut map, &mut errors, true);
        (Keymap(map), errors)
    }

    fn parse(text: &str, map: &mut BTreeMap<String, Action>, errors: &mut Vec<String>, user: bool) {
        let mut seen = std::collections::BTreeSet::new();
        for (n, l) in text.lines().enumerate() {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let mut w = l.split_whitespace();
            let (key, act) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
            if w.next().is_some() || act.is_empty() {
                errors.push(format!("editor.keys line {}: expected `key action`, got `{l}`", n + 1));
                continue;
            }
            if user && !seen.insert(key.to_string()) {
                errors.push(format!("editor.keys line {}: {key} is bound twice in this file", n + 1));
                continue;
            }
            let valid_key = key.len() == 3 && (key.starts_with("C-") || key.starts_with("M-")) || ["Enter", "Esc", "Tab", "Backspace", "Delete", "Up", "Down", "Left", "Right", "Home", "End"].contains(&key);
            if !valid_key {
                errors.push(format!("editor.keys line {}: unknown key {key}", n + 1));
                continue;
            }
            if act == "none" {
                map.remove(key);
            } else if let Some((_, a)) = ACTIONS.iter().find(|x| x.0 == act) {
                map.insert(key.to_string(), *a);
            } else {
                errors.push(format!("editor.keys line {}: unknown action {act}", n + 1));
            }
        }
    }

    pub fn action(&self, k: &Key) -> Option<Action> {
        self.0.get(&key_name(k)?).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(b: &mut Buf, acts: &[Action]) {
        for a in acts {
            b.apply(*a);
        }
    }

    fn typed(b: &mut Buf, s: &str) {
        for c in s.chars() {
            if c == '\n' {
                b.apply(Action::Newline);
            } else {
                b.insert(c);
            }
        }
    }

    #[test]
    fn typing_newlines_and_moving_across_lines() {
        let mut b = Buf::new();
        typed(&mut b, "héllo\nwörld");
        assert_eq!((b.text().as_str(), b.cursor()), ("héllo\nwörld", (1, 5)));
        run(&mut b, &[Action::Up, Action::LineEnd, Action::Right]);
        assert_eq!(b.cursor(), (1, 0), "Right at a line end goes to the next line");
        run(&mut b, &[Action::Left, Action::LineStart]);
        assert_eq!(b.cursor(), (0, 0));
        run(&mut b, &[Action::BufEnd]);
        assert_eq!(b.cursor(), (1, 5));
    }

    #[test]
    fn words_move_and_kill_with_punctuation_and_utf8() {
        let mut b = Buf::from("foo, bär_x  baz");
        run(&mut b, &[Action::WordLeft]);
        assert_eq!(b.cursor(), (0, 12));
        run(&mut b, &[Action::WordLeft]);
        assert_eq!(b.cursor(), (0, 5), "bär_x is one word");
        run(&mut b, &[Action::KillWordFwd]);
        assert_eq!(b.text(), "foo,   baz");
        run(&mut b, &[Action::BufEnd, Action::Yank]);
        assert_eq!(b.text(), "foo,   bazbär_x", "the killed word comes back at the cursor");
    }

    #[test]
    fn kill_to_end_joins_lines_at_a_line_end_and_delete_works_across_lines() {
        let mut b = Buf::from("ab\ncd\nef");
        run(&mut b, &[Action::BufStart, Action::KillToEnd]);
        assert_eq!(b.text(), "\ncd\nef");
        run(&mut b, &[Action::KillToEnd]);
        assert_eq!(b.text(), "cd\nef", "at a line end the line break is killed");
        run(&mut b, &[Action::LineEnd, Action::DeleteChar, Action::Backspace]);
        assert_eq!(b.text(), "cef", "delete joined the next line, backspace took one char");
        let mut e = Buf::from("x");
        run(&mut e, &[Action::DeleteChar, Action::Down, Action::Up, Action::BufStart, Action::Backspace, Action::KillWordBack]);
        assert_eq!(e.text(), "x", "nothing to remove at the edges, and no panic");
    }

    #[test]
    fn undo_and_redo_step_back_over_a_typed_run_and_over_each_edit() {
        let mut b = Buf::new();
        typed(&mut b, "abc");
        run(&mut b, &[Action::Newline]);
        typed(&mut b, "de");
        run(&mut b, &[Action::Undo]);
        assert_eq!(b.text(), "abc\n", "the typed run is one undo step");
        run(&mut b, &[Action::Undo]);
        assert_eq!(b.text(), "abc");
        run(&mut b, &[Action::Undo]);
        assert_eq!(b.text(), "");
        run(&mut b, &[Action::Redo, Action::Redo, Action::Redo]);
        assert_eq!(b.text(), "abc\nde");
        typed(&mut b, "!");
        run(&mut b, &[Action::Redo]);
        assert_eq!(b.text(), "abc\nde!", "a new edit clears redo");
    }

    #[test]
    fn the_default_keys_follow_the_chat_box_and_a_user_file_overrides_by_line() {
        let (m, errs) = Keymap::load("");
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!((m.action(&Key::Enter), m.action(&Key::Char('\n')), m.action(&Key::Char('\u{1}'))), (Some(Action::Send), Some(Action::Newline), Some(Action::LineStart)));
        assert_eq!((m.action(&Key::Alt('f')), m.action(&Key::Char('\u{1f}'))), (Some(Action::WordRight), Some(Action::Undo)));
        let (m, errs) = Keymap::load("# mine\nC-a  line-end\nM-f  none\nC-x  frobnicate\nEnter send extra\nC-q  send\nC-q  cancel\nFoo  send\n");
        assert_eq!((m.action(&Key::Char('\u{1}')), m.action(&Key::Alt('f')), m.action(&Key::Char('\u{11}'))), (Some(Action::LineEnd), None, Some(Action::Send)), "override, unbind and add work; the first of two C-q lines wins");
        assert_eq!(errs.len(), 4, "unknown action, extra word, duplicate key, unknown key: {errs:?}");
        assert!(errs.iter().any(|e| e.contains("line 4") && e.contains("frobnicate")) && m.action(&Key::Enter) == Some(Action::Send), "a bad line is skipped, the default stays");
    }
}
