use std::path::Path;

/// `agent-monitor.conf` in the store folder, one `key = value` per line, `#` starts a comment:
///   agent.NAME = command template that reads the prompt from "$AGENT_MONITOR_PROMPT"
///   default_agent = NAME
///   label = text shown in the header, for example demo for a store with made-up data
///   jump = command template, with {host} {pid} {tty} {cwd}
///   open.EXT = command that gets the deliverable as its argument (EXT is a file extension or a link scheme)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub agents: Vec<(String, String)>,
    pub default_agent: Option<String>,
    pub jump: Option<String>,
    pub openers: Vec<(String, String)>,
    pub keys: Vec<(char, String)>,
    pub label: Option<String>,
    /// Usage feeds, one JSON line per sample with the five hour window: `usage.NAME = path` (the quota indicator reads them).
    pub usage: Vec<(String, String)>,
    /// Agents found by command line: `process.NAME = text`.
    pub process: Vec<(String, String)>,
    /// The model a harness is launched with: `model.NAME = provider:model`.
    pub models: Vec<(String, String)>,
    /// Build command of a document kind by source extension: `kind.EXT = command` with {src}, {out}, {dir}.
    pub kinds: Vec<(String, String)>,
    /// Folder that relative deliverable values resolve under on this machine: `workdir = ~/work`.
    pub workdir: Option<String>,
    /// Other stores by name: `store.NAME = path`.
    pub stores: Vec<(String, String)>,
    /// What this store is called in the store list: `store_name = team`.
    pub name: Option<String>,
}

/// A later line for the same name replaces the earlier one, so a layer read afterwards overrides the layers before it.
fn put(list: &mut Vec<(String, String)>, name: String, value: String) {
    match list.iter_mut().find(|(n, _)| *n == name) {
        Some(entry) => entry.1 = value,
        None => list.push((name, value)),
    }
}

impl Config {
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((k, v)) = l.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim().to_string());
            if let Some(n) = k.strip_prefix("agent.") {
                put(&mut c.agents, n.into(), v);
            } else if let Some(e) = k.strip_prefix("open.") {
                put(&mut c.openers, e.trim_start_matches('.').to_lowercase(), v);
            } else if let Some(n) = k.strip_prefix("usage.") {
                put(&mut c.usage, n.into(), v);
            } else if let Some(e) = k.strip_prefix("kind.") {
                put(&mut c.kinds, e.trim_start_matches('.').into(), v);
            } else if let Some(n) = k.strip_prefix("model.") {
                put(&mut c.models, n.into(), v);
            } else if let Some(n) = k.strip_prefix("process.") {
                put(&mut c.process, n.into(), v);
            } else if let Some(key) = k.strip_prefix("key.") {
                let mut chars = key.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    c.keys.push((ch, v));
                }
            } else if let Some(n) = k.strip_prefix("store.") {
                put(&mut c.stores, n.into(), v);
            } else if k == "workdir" {
                c.workdir = Some(v);
            } else if k == "store_name" {
                c.name = Some(v);
            } else if k == "label" {
                c.label = Some(v);
            } else if k == "default_agent" {
                c.default_agent = Some(v);
            } else if k == "jump" {
                c.jump = Some(v);
            }
        }
        c
    }

    /// The key bindings that can be used, and a message for each one that clashes with a key the screen uses.
    pub fn bindings(&self, reserved: &str) -> (Vec<(char, String)>, Vec<String>) {
        let (mut ok, mut errs): (Vec<(char, String)>, Vec<String>) = (vec![], vec![]);
        for (k, cmd) in &self.keys {
            if reserved.contains(*k) {
                errs.push(format!("key.{k} is already used by the screen; choose another key"));
            } else if ok.iter().any(|b| b.0 == *k) {
                errs.push(format!("key.{k} is bound twice; the first line wins"));
            } else {
                ok.push((*k, cmd.clone()));
            }
        }
        (ok, errs)
    }

    /// The settings file of this user, for every store: `$AGENT_MONITOR_CONFIG` (empty means none), else
    /// `$XDG_CONFIG_HOME/agent-monitor/agent-monitor.conf`, else `~/.config/agent-monitor/agent-monitor.conf`.
    pub fn global_path() -> Option<std::path::PathBuf> {
        if let Some(p) = std::env::var_os("AGENT_MONITOR_CONFIG") {
            return Some(std::path::PathBuf::from(p)).filter(|p| !p.as_os_str().is_empty());
        }
        let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
        Some(base.join("agent-monitor").join("agent-monitor.conf"))
    }

    /// Three layers, each read after the one before it, so the later one wins for a single value and for a name it repeats:
    /// the user file (every store on this machine), `agent-monitor.conf` in the store (shared through git), and
    /// `agent-monitor.local.conf` in the store (this machine and this store only, git-ignored).
    pub fn load(root: &Path) -> Config {
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap_or_default();
        let user = Config::global_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        Config::parse(&format!("{user}\n{}\n{}", read("agent-monitor.conf"), read("agent-monitor.local.conf")))
    }

    /// The agent to launch: the default, else the first listed, else a demo that only prints the prompt.
    pub fn agent(&self, name: Option<&str>) -> (String, String) {
        let want = name.or(self.default_agent.as_deref());
        self.agents
            .iter()
            .find(|(n, _)| Some(n.as_str()) == want)
            .or(self.agents.first())
            .cloned()
            .unwrap_or(("demo".into(), "printf '%s\\n' \"$AGENT_MONITOR_PROMPT\"".into()))
    }

    /// The opener for a deliverable value, matched by link scheme or file extension.
    pub fn opener(&self, value: &str) -> Option<&str> {
        let key = match value.split_once("://") {
            Some((scheme, _)) => scheme.to_string(),
            None => value.rsplit_once('.')?.1.to_lowercase(),
        };
        self.openers.iter().find(|(e, _)| *e == key).map(|(_, c)| c.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_layer_overrides_a_name_it_repeats_and_keeps_the_rest() {
        let c = Config::parse("open.pdf = okular\nopen.png = feh\nlabel = a\n\nopen.pdf = zathura\nlabel = b\n");
        assert_eq!(c.opener("x.pdf"), Some("zathura"));
        assert_eq!(c.opener("x.png"), Some("feh"));
        assert_eq!(c.label.as_deref(), Some("b"));
    }

    #[test]
    fn the_user_file_is_the_base_layer_of_every_store() {
        let dir = std::env::temp_dir().join(format!("agent-monitor-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("user.conf"), "open.pdf = okular\nopen.png = feh\n").unwrap();
        std::fs::write(dir.join("agent-monitor.conf"), "open.pdf = zathura\n").unwrap();
        std::env::set_var("AGENT_MONITOR_CONFIG", dir.join("user.conf"));
        let c = Config::load(&dir);
        std::env::remove_var("AGENT_MONITOR_CONFIG");
        assert_eq!(c.opener("x.png"), Some("feh"), "from the user file");
        assert_eq!(c.opener("x.pdf"), Some("zathura"), "the store overrides the user file");
    }

    #[test]
    fn parse_and_lookup() {
        let c = Config::parse("# c\nagent.claude = claude -p \"$AGENT_MONITOR_PROMPT\"\nagent.echo = echo hi\ndefault_agent = echo\nopen.pdf = zathura\nopen.https = firefox\nopen.MD = emacsclient\n");
        assert_eq!(c.agent(None).0, "echo");
        assert_eq!(c.agent(Some("claude")).0, "claude");
        assert_eq!(c.opener("a/b.pdf"), Some("zathura"));
        assert_eq!(c.opener("https://x.org/p"), Some("firefox"));
        assert_eq!(c.opener("Notes.MD"), Some("emacsclient"), "extensions match in lower case");
        assert_eq!(c.opener("noext"), None);
        assert_eq!(Config::default().agent(None).0, "demo");
    }
}
