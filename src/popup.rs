//! A floating box drawn over the finished screen lines, like a popup window in nvim.
//! The screen lines carry colour escapes, so the box is cut into a line by visible column, not by byte.

/// Skip one escape sequence that starts after an ESC the caller already read; returns it as text.
fn escape(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut s = String::from('\x1b');
    if chars.peek() == Some(&'[') {
        s.push(chars.next().unwrap_or('['));
        for c in chars.by_ref() {
            s.push(c);
            if ('@'..='~').contains(&c) {
                break;
            }
        }
    }
    s
}

/// `line` with `repl` (`rw` visible columns wide) put over the columns from `x`. Colour is reset before and after the box.
pub fn splice(line: &str, x: usize, repl: &str, rw: usize, color: bool) -> String {
    let reset = if color { "\x1b[0m" } else { "" };
    let mut chars = line.chars().peekable();
    let (mut out, mut col) = (String::new(), 0);
    while col < x {
        match chars.next() {
            None => {
                out.push_str(&" ".repeat(x - col));
                break;
            }
            Some('\x1b') => out.push_str(&escape(&mut chars)),
            Some(c) => {
                out.push(c);
                col += 1;
            }
        }
    }
    out.push_str(reset);
    out.push_str(repl);
    let mut skipped = 0;
    while skipped < rw {
        match chars.next() {
            None => break,
            Some('\x1b') => {
                escape(&mut chars);
            }
            Some(_) => skipped += 1,
        }
    }
    out.push_str(reset);
    out.extend(chars);
    out
}

/// Put the box lines (each `rw` visible columns wide) at row `top`, column `x`, over the screen lines.
pub fn overlay(screen: &mut [String], top: usize, x: usize, boxed: &[String], rw: usize, color: bool) {
    for (i, b) in boxed.iter().enumerate() {
        if let Some(line) = screen.get_mut(top + i) {
            *line = splice(line, x, b, rw, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible(s: &str) -> String {
        let mut chars = s.chars().peekable();
        let mut out = String::new();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                escape(&mut chars);
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn a_box_replaces_columns_and_keeps_the_text_around_it() {
        let line = "0123456789abcdefghij";
        assert_eq!(visible(&splice(line, 5, "[XXXX]", 6, true)), "01234[XXXX]bcdefghij");
        assert_eq!(splice("abcdef", 2, "XX", 2, false), "abXXef", "without colour nothing but the text is written");
    }

    #[test]
    fn colour_escapes_do_not_count_as_columns() {
        let line = "\x1b[31mred\x1b[0m\x1b[34mblue\x1b[0m-tail";
        let s = splice(line, 3, "##", 2, true);
        assert_eq!(visible(&s), "red##ue-tail");
        assert!(s.contains("\x1b[31m"), "the colour before the box is kept");
    }

    #[test]
    fn a_short_line_is_padded_and_the_box_can_reach_past_its_end() {
        assert_eq!(visible(&splice("ab", 4, "BOX", 3, true)), "ab  BOX");
        let mut screen = vec!["aaaaaaaa".to_string(), "bbbbbbbb".to_string(), "cccccccc".to_string()];
        overlay(&mut screen, 1, 2, &["XX".to_string(), "YY".to_string()], 2, true);
        assert_eq!(visible(&screen[0]), "aaaaaaaa");
        assert_eq!(visible(&screen[1]), "bbXXbbbb");
        assert_eq!(visible(&screen[2]), "ccYYcccc");
    }
}
