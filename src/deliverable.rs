use crate::git::{run_git, R};
use crate::util::fnv;
use std::path::{Path, PathBuf};

/// The `workdir` of a store (`$AGENT_MONITOR_WORKDIR` wins over the `workdir` setting), read once per process: it is part of the store's local configuration and does not change while a screen is open.
fn workdir_of(root: &Path) -> Option<PathBuf> {
    type Cache = std::sync::Mutex<std::collections::HashMap<PathBuf, Option<PathBuf>>>;
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut cache = cache.lock().ok()?;
    cache
        .entry(root.to_path_buf())
        .or_insert_with(|| {
            let dir = std::env::var("AGENT_MONITOR_WORKDIR").ok().filter(|d| !d.is_empty()).or_else(|| crate::config::Config::load(root).workdir)?;
            let home = std::env::var("HOME").unwrap_or_default();
            Some(PathBuf::from(dir.strip_prefix("~/").map_or(dir.clone(), |rest| format!("{home}/{rest}"))))
        })
        .clone()
}

/// Where a deliverable value is on this machine: an absolute value as it is; a relative one inside the store when the file is there
/// (a proof run), else under the store's `workdir`, which each machine sets for itself.
pub fn locate(root: &Path, value: &str) -> PathBuf {
    // a link is an address, not a file: putting the workdir in front of it breaks it
    if value.contains("://") {
        return PathBuf::from(value);
    }
    let in_store = root.join(value);
    match workdir_of(root) {
        Some(dir) if !in_store.exists() => dir.join(value),
        _ => in_store,
    }
}

/// What a deliverable is. One enum, so every `match` on it is exhaustive: a new kind does not compile until each place handles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Document,
    Image,
    Code,
    Program,
    Command,
    Data,
    Link,
    Recording,
    Decision,
}

impl Kind {
    pub const ALL: [Kind; 9] = [Kind::Document, Kind::Image, Kind::Code, Kind::Program, Kind::Command, Kind::Data, Kind::Link, Kind::Recording, Kind::Decision];

    /// The word stored in the task file and typed on the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Document => "document",
            Kind::Image => "image",
            Kind::Code => "code",
            Kind::Program => "program",
            Kind::Command => "command",
            Kind::Data => "data",
            Kind::Link => "link",
            Kind::Recording => "recording",
            Kind::Decision => "decision",
        }
    }

    pub fn parse(word: &str) -> R<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == word).ok_or_else(|| format!("unknown deliverable type: {word}"))
    }

    /// The roles a title may start with: a title is `Role: what it is`, so the same kind of thing is named the same way in every task.
    pub fn roles(self) -> &'static [&'static str] {
        match self {
            Kind::Code => &["Code"],
            Kind::Program => &["Program"],
            Kind::Image => &["Design picture", "Screenshot proof"],
            Kind::Document => &["Document"],
            Kind::Data => &["Data"],
            Kind::Command => &["Command output"],
            Kind::Link => &["Link"],
            Kind::Recording => &["Recording"],
            Kind::Decision => &["Decision"],
        }
    }
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A title must be `Role: what`, the role one of `kind.roles()` and the rest 1 to 80 characters.
pub fn check_title(kind: Kind, title: &str) -> R<()> {
    let ok = kind.roles().iter().any(|r| title.strip_prefix(r).and_then(|t| t.strip_prefix(": ")).is_some_and(|w| !w.trim().is_empty() && w.chars().count() <= 80));
    if ok && !title.contains('|') && !title.contains('\n') {
        return Ok(());
    }
    Err(format!("a {kind} title is 'Role: what it is', the role one of: {}; the rest at most 80 characters, no |", kind.roles().join(", ")))
}

/// The five parts of an explanation, in order: what it is, why it was made, what to look at, what it does not show, its status.
pub const EXPLAIN_PARTS: [&str; 5] = ["what it is", "why", "look at", "it does not show", "status"];

/// The six lines of a task summary, in the order a supervisor wants them.
pub const SUMMARY_PARTS: [&str; 6] = ["goal", "did", "result", "caveat", "surprise", "decide"];

/// Shared by the explanation and the task summary: exactly `names.len()` parts, each 1 to 240 characters (counted as characters),
/// no `|` or newline because both are stored on one `|`-separated line. The error names the part that failed.
pub fn check_parts(what: &str, names: &[&str], parts: &[String]) -> R<()> {
    if parts.len() != names.len() {
        return Err(format!("{what} has {} parts ({}), not {}", names.len(), names.join(", "), parts.len()));
    }
    for (name, p) in names.iter().zip(parts) {
        if p.trim().is_empty() {
            return Err(format!("{name} is empty"));
        }
        if p.trim().chars().count() > 240 {
            return Err(format!("{name} is longer than 240 characters"));
        }
        if p.contains('|') || p.contains('\n') {
            return Err(format!("{name} has a | or a newline"));
        }
    }
    Ok(())
}

pub fn check_summary(parts: &[String]) -> R<()> {
    check_parts("a task summary", &SUMMARY_PARTS, parts)
}

/// An explanation is 5 parts (`EXPLAIN_PARTS`), each 1 to 240 characters, no `|` or newline (the deliverable is one `|`-separated line);
/// the status part starts with `current` or `superseded by deliverable `. The error names the part that failed.
pub fn check_explanation(parts: &[String]) -> R<()> {
    check_parts("an explanation", &EXPLAIN_PARTS, parts)?;
    let s = parts[4].trim();
    if !(s.starts_with("current") || s.starts_with("superseded by deliverable ")) {
        return Err("status starts with 'current' or 'superseded by deliverable N'".into());
    }
    Ok(())
}

/// One deliverable, stored as the front matter line `deliverable: kind|value|hash|approved[|title[|what|why|look|not|status]]`.
/// The five explanation parts are not part of the hash, like the title, so writing one never undoes an approval.
/// `hash` is what the owner will be shown (empty until recorded); `approved` is the hash the owner approved.
/// value by kind: a path (document, image, data, recording, command output file), `repo@ref` (code), text (link, decision).
/// `title` is the short name shown instead of the path (see `check_title`); it is not part of the hash, so a title never undoes an approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deliverable {
    pub kind: Kind,
    pub value: String,
    pub hash: String,
    pub approved: String,
    pub title: String,
    /// Empty (an old deliverable, not explained yet) or the 5 parts of `check_explanation`.
    pub explanation: Vec<String>,
}

impl Deliverable {
    /// What the screen and `show` call it: the title, or kind and value when it has none yet.
    pub fn label(&self) -> String {
        if self.title.is_empty() { format!("{} {}", self.kind, self.value) } else { self.title.clone() }
    }

    pub fn new(kind: Kind, value: &str) -> R<Deliverable> {
        // shortcut: '|' is the field separator and cannot appear in a value; escape it if a real path needs it
        if value.is_empty() || value.contains('|') || value.contains('\n') {
            return Err("deliverable value must be non-empty and have no | or newline".into());
        }
        Ok(Deliverable { kind, value: value.into(), hash: String::new(), approved: String::new(), title: String::new(), explanation: Vec::new() })
    }

    pub fn parse(line: &str) -> R<Deliverable> {
        let p: Vec<&str> = line.split('|').collect();
        // 4 fields (old), 5 (with a title) or 10 (title, then the five explanation parts)
        if p.len() != 4 && p.len() != 5 && p.len() != 10 {
            return Err(format!("bad deliverable line: {line}"));
        }
        let explanation = if p.len() == 10 { p[5..].iter().map(|s| s.to_string()).collect() } else { Vec::new() };
        Ok(Deliverable { kind: Kind::parse(p[0])?, value: p[1].into(), hash: p[2].into(), approved: p[3].into(), title: p.get(4).map(|t| t.to_string()).unwrap_or_default(), explanation })
    }

    pub fn render(&self) -> String {
        let base = format!("{}|{}|{}|{}", self.kind, self.value, self.hash, self.approved);
        if !self.explanation.is_empty() {
            // an explained deliverable always writes the title field, even when it is empty, so the parts keep their place
            return format!("{base}|{}|{}", self.title, self.explanation.join("|"));
        }
        if self.title.is_empty() { base } else { format!("{base}|{}", self.title) }
    }

    /// The hash of the deliverable as it is now; an error says why it is not valid for its type.
    pub fn current_hash(&self, root: &Path) -> R<String> {
        // The screen checks every deliverable on every redraw and reload. A file is hashed again only when its size or
        // modified time changed, and a commit named by its hash is resolved once (a commit never changes).
        type Stamp = (u64, Option<std::time::SystemTime>);
        type Cache = std::sync::Mutex<std::collections::HashMap<String, (Option<Stamp>, String)>>;
        static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let file = |rel: &str| locate(root, rel);
        let (key, stamp): (String, Option<Stamp>) = match self.kind {
            Kind::Document | Kind::Image | Kind::Data | Kind::Recording | Kind::Command | Kind::Program => {
                let m = std::fs::metadata(file(&self.value)).map_err(|e| format!("{}: {e}", self.value))?;
                (format!("{}|{}", self.kind, file(&self.value).display()), Some((m.len(), m.modified().ok())))
            }
            Kind::Code => {
                let hex = self.value.rsplit_once('@').is_some_and(|(_, r)| r.len() >= 7 && r.chars().all(|c| c.is_ascii_hexdigit()));
                if !hex {
                    return self.compute_hash(root);
                }
                (format!("code|{}", self.value), None)
            }
            Kind::Link | Kind::Decision => return self.compute_hash(root),
        };
        if let Some(h) = cache.lock().ok().and_then(|c| c.get(&key).filter(|e| e.0 == stamp).map(|e| e.1.clone())) {
            return Ok(h);
        }
        let h = self.compute_hash(root)?;
        if let Ok(mut c) = cache.lock() {
            c.insert(key, (stamp, h.clone()));
        }
        Ok(h)
    }

    fn compute_hash(&self, root: &Path) -> R<String> {
        match self.kind {
            Kind::Document | Kind::Image | Kind::Data | Kind::Recording => {
                let bytes = std::fs::read(locate(root, &self.value)).map_err(|e| format!("{}: {e}", self.value))?;
                Ok(fnv(&bytes))
            }
            // a program deliverable is a steps file for the owner to follow: numbered steps, each a command, key or click and the result to expect
            Kind::Program => {
                let text = std::fs::read_to_string(locate(root, &self.value)).map_err(|e| format!("{}: {e}", self.value))?;
                if !text.lines().any(|l| l.trim_start().starts_with("1.")) {
                    return Err(format!("{}: a program deliverable is numbered steps and has no line starting '1.'", self.value));
                }
                Ok(fnv(text.as_bytes()))
            }
            Kind::Command => {
                let text = std::fs::read_to_string(locate(root, &self.value)).map_err(|e| format!("{}: {e}", self.value))?;
                if !text.lines().any(|l| l == "exit: 0") {
                    return Err(format!("{}: the command did not exit 0", self.value));
                }
                Ok(fnv(text.as_bytes()))
            }
            Kind::Code => {
                let (repo, r) = self.value.split_once('@').ok_or("code value must be repo@ref")?;
                run_git(&locate(root, repo), &["rev-parse", "--verify", &format!("{r}^{{commit}}")])
            }
            // a link or decision has nothing to check offline (no automatic network check)
            Kind::Link | Kind::Decision => Ok("-".into()),
        }
    }

    pub fn record(&mut self, root: &Path) -> R<()> {
        self.hash = self.current_hash(root)?;
        Ok(())
    }

    /// Valid: recorded, exists, fits its type and unchanged since it was recorded.
    pub fn check(&self, root: &Path) -> R<()> {
        if self.hash.is_empty() {
            self.current_hash(root)?; // says why it cannot be recorded: missing file, failed command, bad ref
            return Err(format!("{} {}: not recorded yet", self.kind, self.value));
        }
        let now = self.current_hash(root)?;
        if now != self.hash {
            return Err(format!("{} {}: changed since it was recorded", self.kind, self.value));
        }
        Ok(())
    }

    pub fn is_approved(&self) -> bool {
        !self.hash.is_empty() && self.approved == self.hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_round_trip_and_rejects() {
        let mut d = Deliverable::new(Kind::Link, "https://example.org/pr/1").unwrap();
        d.record(Path::new(".")).unwrap();
        assert_eq!(Deliverable::parse(&d.render()).unwrap(), d);
        assert!(Kind::parse("bogus").is_err());
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.as_str()), Ok(k), "{k} survives a round trip through its stored word");
            assert!(!k.roles().is_empty(), "{k} has a title role");
        }
        assert!(Deliverable::parse("bogus|x|-|-").is_err(), "a stored line with an unknown kind is refused, not read as text");
        assert!(Deliverable::new(Kind::Link, "a|b").is_err());
        assert!(Deliverable::parse("a|b").is_err());
    }

    #[test]
    fn a_title_is_role_colon_what_with_a_role_that_fits_the_kind_and_old_lines_still_parse() {
        assert!(check_title(Kind::Code, "Code: chain page with a minimap").is_ok());
        assert!(check_title(Kind::Image, "Design picture: chain page for 50 subtasks").is_ok());
        assert!(check_title(Kind::Image, "Screenshot proof: the built page").is_ok());
        assert!(check_title(Kind::Image, "Code: not an image role").is_err());
        assert!(check_title(Kind::Code, "Code:").is_err() && check_title(Kind::Code, "Code: ").is_err() && check_title(Kind::Code, "chain page").is_err());
        assert!(check_title(Kind::Document, &format!("Document: {}", "x".repeat(81))).is_err());
        let mut d = Deliverable::parse("image|a.png|h|h").unwrap();
        assert_eq!((d.title.as_str(), d.label().as_str(), d.render().as_str()), ("", "image a.png", "image|a.png|h|h"));
        d.title = "Screenshot proof: the page".into();
        assert_eq!(Deliverable::parse(&d.render()).unwrap(), d);
        assert_eq!(d.label(), "Screenshot proof: the page");
    }

    #[test]
    fn a_program_deliverable_is_a_steps_file_with_numbered_steps() {
        let dir = std::env::temp_dir().join(format!("am-program-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ok.md"), "Try it\n1. run `mon`: the screen opens\n2. press q: it closes\n").unwrap();
        std::fs::write(dir.join("bad.md"), "just prose, no steps\n").unwrap();
        let mut d = Deliverable::new(Kind::Program, "ok.md").unwrap();
        d.record(&dir).unwrap();
        assert!(d.check(&dir).is_ok());
        assert!(check_title(Kind::Program, "Program: try the monitor screen").is_ok());
        assert!(check_title(Kind::Program, "Code: x").is_err());
        let mut bad = Deliverable::new(Kind::Program, "bad.md").unwrap();
        assert!(bad.record(&dir).unwrap_err().contains("no line starting '1.'"));
        std::fs::write(dir.join("ok.md"), "1. changed\n").unwrap();
        assert!(d.check(&dir).unwrap_err().contains("changed since"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn five() -> Vec<String> {
        ["a page", "shows the claim", "the red box", "other data", "current"].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_explanation_is_five_short_parts_without_a_separator_and_names_the_part_that_fails() {
        assert!(check_explanation(&five()).is_ok());
        let mut s = five();
        s[4] = "superseded by deliverable 7".into();
        assert!(check_explanation(&s).is_ok());
        assert!(check_explanation(&five()[..4]).unwrap_err().contains("not 4"));
        let mut six = five();
        six.push("x".into());
        assert!(check_explanation(&six).unwrap_err().contains("not 6"));
        let mut e = five();
        e[1] = "  ".into();
        assert_eq!(check_explanation(&e).unwrap_err(), "why is empty");
        let mut e = five();
        e[2] = "x".repeat(240);
        assert!(check_explanation(&e).is_ok());
        e[2] = "x".repeat(241);
        assert_eq!(check_explanation(&e).unwrap_err(), "look at is longer than 240 characters");
        let mut e = five();
        e[0] = "é".repeat(100); // 200 bytes, 100 characters
        assert!(check_explanation(&e).is_ok());
        e[0] = "é".repeat(241);
        assert!(check_explanation(&e).is_err());
        let mut e = five();
        e[3] = "a|b".into();
        assert!(check_explanation(&e).unwrap_err().starts_with("it does not show"));
        e[3] = "a\nb".into();
        assert!(check_explanation(&e).is_err());
        let mut e = five();
        e[4] = "old".into();
        assert!(check_explanation(&e).unwrap_err().starts_with("status starts with"));
    }

    #[test]
    fn a_link_is_never_put_under_the_workdir() {
        let dir = std::env::temp_dir().join("agentmon-locate-link");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent-monitor.local.conf"), "workdir = /srv/work\n").unwrap();
        let link = "https://example.org/a/b";
        assert_eq!(locate(&dir, link), PathBuf::from(link), "the address is kept as it is");
        assert_eq!(locate(&dir, "docs/a.md"), PathBuf::from("/srv/work/docs/a.md"), "a file still goes under the workdir");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explanation_fields_round_trip_and_old_lines_still_parse() {
        let old4 = Deliverable::parse("image|a.png|h|h").unwrap();
        assert!(old4.explanation.is_empty() && old4.render() == "image|a.png|h|h");
        let old5 = Deliverable::parse("image|a.png|h|h|Screenshot proof: x").unwrap();
        assert!(old5.explanation.is_empty() && old5.render() == "image|a.png|h|h|Screenshot proof: x");
        let mut d = old5.clone();
        d.explanation = five();
        let line = d.render();
        assert_eq!(line.split('|').count(), 10);
        assert_eq!(Deliverable::parse(&line).unwrap(), d);
        d.title.clear(); // an empty title with an explanation keeps the parts in place
        let line = d.render();
        assert!(line.starts_with("image|a.png|h|h||a page|"));
        assert_eq!(Deliverable::parse(&line).unwrap(), d);
        assert!(Deliverable::parse("image|a.png|h|h|t|1|2|3").is_err()); // 8 fields
    }
}
