use crate::ui::{App, Key};
use std::io::{IsTerminal, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Terminal control with the standard `stty` command and plain escape codes; no crate is needed.
fn stty(args: &[&str]) -> Result<String, String> {
    let out = Command::new("stty").args(args).stdin(Stdio::inherit()).output().map_err(|e| format!("stty not found ({e}); run inside the project devenv shell"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err("stty failed: standard input is not a terminal".into())
    }
}

pub fn size() -> (usize, usize) {
    let s = stty(&["size"]).unwrap_or_default();
    let mut p = s.split_whitespace().map(|x| x.parse::<usize>().unwrap_or(0));
    let (rows, cols) = (p.next().unwrap_or(24), p.next().unwrap_or(80));
    (cols.max(1), rows.max(1))
}

static PAUSED: AtomicBool = AtomicBool::new(false);

/// Raw mode, alternate screen, mouse reporting; restored on drop, also when the program panics.
pub struct Term {
    saved: String,
}

impl Term {
    pub fn enter() -> Result<Term, String> {
        let saved = stty(&["-g"])?;
        stty(&["raw", "-echo", "min", "0", "time", "1"])?;
        print!("\x1b[?1049h\x1b[?25l\x1b[?2004h\x1b[?1002h\x1b[?1006h");
        let _ = std::io::stdout().flush();
        Ok(Term { saved })
    }
}

impl Term {
    /// Leave the screen and raw mode so an editor can use the terminal.
    pub fn suspend(&self) {
        // the key reader must stop reading before the terminal goes back to line mode; its read times out within a tenth of a second
        PAUSED.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(250));
        print!("\x1b[?2004l\x1b[?1006l\x1b[?1002l\x1b[?25h\x1b[?1049l");
        let _ = std::io::stdout().flush();
        let _ = stty(&[&self.saved]);
    }

    pub fn resume(&self) {
        let _ = stty(&["raw", "-echo", "min", "0", "time", "1"]);
        PAUSED.store(false, Ordering::SeqCst);
        print!("\x1b[?1049h\x1b[?25l\x1b[?2004h\x1b[?1002h\x1b[?1006h");
        let _ = std::io::stdout().flush();
    }
}

/// Run the editor from the EDITOR variable (else emacsclient -nw) on one file and wait for it.
fn run_editor(path: &std::path::Path) {
    let _ = Command::new("sh").arg("-c").arg("${EDITOR:-emacsclient -nw} \"$1\"").arg("sh").arg(path).status();
}

impl Drop for Term {
    fn drop(&mut self) {
        print!("\x1b[?2004l\x1b[?1006l\x1b[?1002l\x1b[?25h\x1b[?1049l");
        let _ = std::io::stdout().flush();
        let _ = stty(&[&self.saved]);
    }
}

/// Turn the bytes of one read into keys. An escape byte alone is the Esc key.
pub fn parse_keys(b: &[u8]) -> Vec<Key> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            0x1b if i + 1 >= b.len() => {
                out.push(Key::Esc);
                i += 1;
            }
            // bracketed paste: the text is delivered as plain characters and newlines, never as keys.
            // shortcut: a paste that spans two reads has its second part parsed as keys, upgrade by keeping the paste state between reads
            0x1b if b[i..].starts_with(b"\x1b[200~") => {
                let rest = &b[i + 6..];
                let end = rest.windows(6).position(|w| w == b"\x1b[201~").unwrap_or(rest.len());
                for c in String::from_utf8_lossy(&rest[..end]).chars() {
                    match c {
                        '\n' => out.push(Key::Char('\n')),
                        '\t' => out.push(Key::Char(' ')),
                        c if !c.is_control() => out.push(Key::Char(c)),
                        _ => {}
                    }
                }
                i += (6 + end + 6).min(b.len() - i);
            }
            0x1b if b[i + 1] == b'[' => {
                let rest = &b[i + 2..];
                let end = rest.iter().position(|c| (0x40..=0x7e).contains(c)).unwrap_or(rest.len().saturating_sub(1));
                let (body, fin) = (&rest[..end.min(rest.len())], rest.get(end).copied().unwrap_or(b'~'));
                i += 2 + end + 1;
                let s = String::from_utf8_lossy(body).to_string();
                if let Some(m) = s.strip_prefix('<') {
                    let n: Vec<usize> = m.split(';').filter_map(|x| x.parse().ok()).collect();
                    if n.len() == 3 && fin == b'M' {
                        out.push(Key::Mouse { x: n[1], y: n[2], button: n[0] as u8 });
                    }
                    continue;
                }
                out.push(match (fin, s.as_str()) {
                    (b'A', _) => Key::Up,
                    (b'B', _) => Key::Down,
                    (b'C', _) => Key::Right,
                    (b'D', _) => Key::Left,
                    (b'Z', _) => Key::BackTab,
                    (b'H', _) | (b'~', "1") | (b'~', "7") => Key::Home,
                    (b'F', _) | (b'~', "4") | (b'~', "8") => Key::End,
                    (b'~', "3") => Key::Delete,
                    (b'~', "5") => Key::PageUp,
                    (b'~', "6") => Key::PageDown,
                    // Shift-Enter from terminals that report it (kitty, xterm modifyOtherKeys)
                    (b'u', "13;2") => Key::Char('\n'),
                    _ => continue,
                });
            }
            // Alt-Enter is a newline like Ctrl-J; an Alt chord with a printable key is Key::Alt
            0x1b if b[i + 1] == 0x0d || b[i + 1] == 0x0a => {
                out.push(Key::Char('\n'));
                i += 2;
            }
            0x1b => {
                if (0x20..0x7f).contains(&b[i + 1]) {
                    out.push(Key::Alt(b[i + 1] as char));
                }
                i += 2;
            }
            0x0d => {
                out.push(Key::Enter);
                i += 1;
            }
            0x09 => {
                out.push(Key::Tab);
                i += 1;
            }
            0x7f | 0x08 => {
                out.push(Key::Backspace);
                i += 1;
            }
            // every other control key (Ctrl-A, Ctrl-J which is 0x0a, ...) arrives as its control character
            c if c < 0x20 => {
                out.push(Key::Char(c as char));
                i += 1;
            }
            _ => {
                let len = match b[i] {
                    0xf0..=0xf7 => 4,
                    0xe0..=0xef => 3,
                    0xc0..=0xdf => 2,
                    _ => 1,
                };
                if let Some(c) = std::str::from_utf8(&b[i..(i + len).min(b.len())]).ok().and_then(|s| s.chars().next()) {
                    out.push(Key::Char(c));
                }
                i += len;
            }
        }
    }
    out
}

fn draw(app: &App, w: usize, h: usize) {
    let mut s = String::new();
    for (i, l) in app.render(w, h).iter().enumerate() {
        s.push_str(&format!("\x1b[{};1H{l}", i + 1));
    }
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

/// Modified times of the folders the screen reads. A write by rename or a new file changes the folder's time.
pub fn stamp(root: &std::path::Path) -> [Option<std::time::SystemTime>; 2] {
    let m = |d: &str| std::fs::metadata(root.join(d)).and_then(|m| m.modified()).ok();
    [m("tasks"), m("events")]
}

/// The interactive screen. Colour follows NO_COLOR and whether the output is a terminal.
pub fn run(root: std::path::PathBuf) -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("the screen needs a terminal; use the task command for scripts".into());
    }
    let color = std::env::var_os("NO_COLOR").is_none();
    let mut watch = root.clone();
    // the store the screen started on keeps listing the others, whichever one is open
    if std::env::var_os("AGENT_MONITOR_HOME").is_none() {
        std::env::set_var("AGENT_MONITOR_HOME", &root);
    }
    let mut app = App::load(root, color)?;
    let term = Term::enter()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        let mut stdin = std::io::stdin().lock();
        loop {
            if PAUSED.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            match stdin.read(&mut buf) {
                // a read that times out (raw mode with a short timeout) returns nothing; that is not the end of input
                Ok(0) => std::thread::sleep(Duration::from_millis(10)),
                Ok(n) if parse_keys(&buf[..n]).into_iter().any(|k| tx.send(k).is_err()) => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    let mut last = Instant::now();
    // Live update: one stat call per folder every 200 ms; the screen is redrawn and the files re-read only when something changed.
    let mut seen = stamp(&watch);
    let mut dirty = true;
    let mut drawn = Instant::now();
    let mut drawn_size = (0, 0);
    loop {
        let (w, h) = size();
        app.size = (w, h);
        if dirty || (w, h) != drawn_size || drawn.elapsed() >= Duration::from_secs(1) {
            draw(&app, w, h);
            dirty = false;
            drawn = Instant::now();
            drawn_size = (w, h);
        }
        let wait = Duration::from_millis(if app.running() { 100 } else { 200 });
        match rx.recv_timeout(wait) {
            Ok(first) => {
                // A held key sends many repeats. Take every key already waiting and draw once after them,
                // so the screen never falls behind the keyboard and keeps moving after the key is released.
                let mut keys = vec![first];
                while let Ok(k) = rx.try_recv() {
                    keys.push(k);
                }
                dirty = true;
                let mut quit = false;
                for k in keys {
                    if k == Key::Char('\u{3}') || !app.key(k) {
                        quit = true;
                        break;
                    }
                    if let Some(on) = app.mouse_req.take() {
                        print!("{}", if on { "\x1b[?1002h\x1b[?1006h" } else { "\x1b[?1006l\x1b[?1002l" });
                        let _ = std::io::stdout().flush();
                    }
                    if let Some((id, path)) = app.editor_request.clone() {
                        term.suspend();
                        run_editor(&path);
                        term.resume();
                        app.finish_editor(id, &path);
                    }
                    if let Some(next) = app.switch_to.take() {
                        match App::load(next.clone(), color) {
                            Ok(mut other) => {
                                other.size = app.size;
                                app = other;
                                watch = next;
                                seen = stamp(&watch);
                                last = Instant::now();
                            }
                            Err(e) => app.msg = Some((false, e)),
                        }
                    }
                }
                if quit {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                dirty |= app.tick() || app.running();
                let now = stamp(&watch);
                if now != seen {
                    seen = now;
                    app.reload();
                    last = Instant::now();
                    dirty = true;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // safety net: a full re-read now and then, in case a change did not touch the watched folders
        if last.elapsed() >= Duration::from_secs(5) {
            app.reload();
            last = Instant::now();
            dirty = true;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_keys_from_bytes() {
        // Enter is CR; Ctrl-J (LF), Alt-Enter and Shift-Enter are a newline; other Ctrl keys and Alt chords arrive as such
        assert_eq!(parse_keys(b"\r\n\x1b\r\x1b[13;2u"), [Key::Enter, Key::Char('\n'), Key::Char('\n'), Key::Char('\n')]);
        assert_eq!(parse_keys(b"\x01\x0b\x1f\x1bf\x1b<"), [Key::Char('\u{1}'), Key::Char('\u{b}'), Key::Char('\u{1f}'), Key::Alt('f'), Key::Alt('<')]);
        // a bracketed paste is characters and newlines; its control bytes and escape sequences fire nothing
        assert_eq!(parse_keys(b"\x1b[200~a\x01\x1b[A\r\nb\tc\x1b[201~d"), [Key::Char('a'), Key::Char('['), Key::Char('A'), Key::Char('\n'), Key::Char('b'), Key::Char(' '), Key::Char('c'), Key::Char('d')]);
    }

    #[test]
    fn keys_from_bytes() {
        assert_eq!(parse_keys(b"\x1b"), [Key::Esc]);
        assert_eq!(parse_keys(b"j\x1b[A\r"), [Key::Char('j'), Key::Up, Key::Enter]);
        assert_eq!(parse_keys(b"\x1b[<0;12;5M"), [Key::Mouse { x: 12, y: 5, button: 0 }]);
        assert_eq!(parse_keys(b"\x1b[<0;12;5m"), []);
        assert_eq!(parse_keys(b"\x1b[<65;3;4M"), [Key::Mouse { x: 3, y: 4, button: 65 }]);
        assert_eq!(parse_keys(b"\x1b[6~\x7f\t"), [Key::PageDown, Key::Backspace, Key::Tab]);
        assert_eq!(parse_keys(b"\x1b[Z"), [Key::BackTab], "Shift-Tab");
        assert_eq!(parse_keys(b"\x04\x06\x02"), [Key::Char('\u{4}'), Key::Char('\u{6}'), Key::Char('\u{2}')], "Ctrl-D, Ctrl-F, Ctrl-B");
        assert_eq!(parse_keys("é✔".as_bytes()), [Key::Char('é'), Key::Char('✔')]);
        assert_eq!(parse_keys(b"\x03"), [Key::Char('\u{3}')]);
        assert_eq!(parse_keys(b"\x1b[<32;50;10M"), [Key::Mouse { x: 50, y: 10, button: 32 }], "a drag is a motion with the button held");
    }
}
