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

impl Config {
    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((k, v)) = l.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim().to_string());
            if let Some(n) = k.strip_prefix("agent.") {
                c.agents.push((n.into(), v));
            } else if let Some(e) = k.strip_prefix("open.") {
                c.openers.push((e.trim_start_matches('.').to_lowercase(), v));
            } else if let Some(n) = k.strip_prefix("usage.") {
                c.usage.push((n.into(), v));
            } else if let Some(e) = k.strip_prefix("kind.") {
                c.kinds.push((e.trim_start_matches('.').into(), v));
            } else if let Some(n) = k.strip_prefix("model.") {
                c.models.push((n.into(), v));
            } else if let Some(n) = k.strip_prefix("process.") {
                c.process.push((n.into(), v));
            } else if let Some(key) = k.strip_prefix("key.") {
                let mut chars = key.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    c.keys.push((ch, v));
                }
            } else if let Some(n) = k.strip_prefix("store.") {
                c.stores.push((n.into(), v));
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

    /// `agent-monitor.conf` (shared through git), then `agent-monitor.local.conf` (this machine only, git-ignored): the local file wins for single
    /// values and adds its lists after the shared ones.
    pub fn load(root: &Path) -> Config {
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap_or_default();
        Config::parse(&format!("{}\n{}", read("agent-monitor.conf"), read("agent-monitor.local.conf")))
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
