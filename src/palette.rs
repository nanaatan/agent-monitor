//! Colours by role. The screen never names a colour, only what a thing is: primary text, dim, ok, warn and so on.
//! The values come from a plain file, so a Nix flake can generate it from `colors.nix` and link it into `~/.config`.
//!
//! The file is `$AGENT_MONITOR_COLORS`, else `$XDG_CONFIG_HOME/agent-monitor/colors`, else `~/.config/agent-monitor/colors`.
//! One role per line: `ok = #` and six hex digits (24-bit) or `ok = 71` (a 256-colour number). `#` at the start of a line begins a comment.
//! A role the file leaves out keeps the terminal's own ANSI colour, so with no file the screen looks as it always did.
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Primary,
    Dim,
    Ok,
    Warn,
    Bad,
    Accent,
    Active,
    Review,
}

/// The role names the file uses, what each is for, and the terminal colour it falls back to.
pub const ROLES: [(&str, Role, &str); 8] = [
    ("primary", Role::Primary, "0"),
    ("dim", Role::Dim, "90"),
    ("ok", Role::Ok, "32"),
    ("warn", Role::Warn, "33"),
    ("bad", Role::Bad, "31"),
    ("accent", Role::Accent, "36"),
    ("active", Role::Active, "34"),
    ("review", Role::Review, "35"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    codes: [String; 8],
}

impl Default for Palette {
    fn default() -> Self {
        Palette { codes: ROLES.map(|r| r.2.to_string()) }
    }
}

/// `#rrggbb` becomes a 24-bit code, a number 0 to 255 a 256-colour code.
fn code(value: &str) -> Result<String, String> {
    if let Some(hex) = value.strip_prefix('#') {
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            let n = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
            return Ok(format!("38;2;{};{};{}", n(0), n(2), n(4)));
        }
        return Err(format!("{value} is not #rrggbb"));
    }
    value.parse::<u8>().map(|n| format!("38;5;{n}")).map_err(|_| format!("{value} is not #rrggbb or a number 0 to 255"))
}

impl Palette {
    /// The palette a file describes, and a message for every line that was not understood (those roles keep their default).
    pub fn parse(text: &str) -> (Palette, Vec<String>) {
        let (mut p, mut errs) = (Palette::default(), vec![]);
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((name, value)) = line.split_once('=') else {
                errs.push(format!("colours: '{line}' is not 'role = value'"));
                continue;
            };
            let Some(i) = ROLES.iter().position(|r| r.0 == name.trim()) else {
                errs.push(format!("colours: unknown role '{}' (roles: {})", name.trim(), ROLES.map(|r| r.0).join(", ")));
                continue;
            };
            match code(value.trim()) {
                Ok(c) => p.codes[i] = c,
                Err(e) => errs.push(format!("colours: {} {e}", name.trim())),
            }
        }
        (p, errs)
    }

    pub fn sgr(&self, role: Role) -> &str {
        &self.codes[ROLES.iter().position(|r| r.1 == role).unwrap_or(0)]
    }
}

fn path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("AGENT_MONITOR_COLORS") {
        return Some(p.into());
    }
    let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".config")))?;
    Some(base.join("agent-monitor").join("colors"))
}

static ACTIVE: OnceLock<Palette> = OnceLock::new();

/// Read the colour file once. A missing file is normal (the defaults); a bad line is returned for the screen to show.
pub fn init() -> Vec<String> {
    let text = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let (p, errs) = Palette::parse(&text);
    let _ = ACTIVE.set(p);
    errs
}

/// The palette in use: the loaded one, or the defaults when `init` never ran (tests).
pub fn active() -> &'static Palette {
    ACTIVE.get_or_init(Palette::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_takes_hex_or_a_256_number_and_the_rest_keep_the_terminal_colour() {
        let (p, errs) = Palette::parse(&format!("# comment\nok = #{}\nwarn=214\n", "5faf5f")); // built, so the no-hex-in-source test stays honest
        assert!(errs.is_empty(), "{errs:?}");
        assert_eq!(p.sgr(Role::Ok), "38;2;95;175;95");
        assert_eq!(p.sgr(Role::Warn), "38;5;214");
        assert_eq!(p.sgr(Role::Dim), "90");
    }

    #[test]
    fn a_bad_line_is_named_and_leaves_that_role_alone() {
        let (p, errs) = Palette::parse("ok = green\nshiny = 3\nnonsense\nbad = #12345\n");
        assert_eq!(errs.len(), 4, "{errs:?}");
        assert_eq!(p, Palette::default());
        assert!(errs[1].contains("roles: primary, dim, ok"), "{}", errs[1]);
    }
}
