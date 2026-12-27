use crate::config::Config;
use crate::git::R;
use std::path::{Path, PathBuf};

/// One store the monitor knows by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreRef {
    pub name: String,
    pub root: PathBuf,
}

/// The store whose configuration lists the others: `AGENT_MONITOR_HOME` while another store is selected, else the store in use.
pub fn home(root: &Path) -> PathBuf {
    std::env::var_os("AGENT_MONITOR_HOME").map_or_else(|| root.to_path_buf(), PathBuf::from)
}

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => Path::new(&std::env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(path),
    }
}

/// A store is named in its configuration (`store_name = ...`), else by its folder; a folder called `store` takes its parent's name.
fn name_of(root: &Path, cfg: &Config) -> String {
    if let Some(name) = &cfg.name {
        return name.clone();
    }
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let folder = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string());
    match folder(&root) {
        Some(name) if name != "store" => name,
        _ => root.parent().and_then(folder).unwrap_or_else(|| "store".into()),
    }
}

/// Every store the home store lists, the home store first.
pub fn list(home_root: &Path) -> Vec<StoreRef> {
    let cfg = Config::load(home_root);
    let mut out = vec![StoreRef { name: name_of(home_root, &cfg), root: home_root.to_path_buf() }];
    for (name, path) in &cfg.stores {
        let root = expand(path);
        if !out.iter().any(|s| s.name == *name || s.root == root) {
            out.push(StoreRef { name: name.clone(), root });
        }
    }
    out
}

pub fn find(home_root: &Path, name: &str) -> R<PathBuf> {
    let all = list(home_root);
    all.iter().find(|s| s.name == name).map(|s| s.root.clone()).ok_or_else(|| {
        let known: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
        format!("no store named {name}; known: {}; add `store.NAME = path` to agent-monitor.conf", known.join(", "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, conf: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agent-monitor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("agent-monitor.conf"), conf).unwrap();
        d
    }

    #[test]
    fn the_home_store_comes_first_and_listed_stores_follow() {
        let home = folder("stores_home", "store_name = main\nstore.team = /somewhere/team\nstore.main = /elsewhere\n");
        let all = list(&home);
        assert_eq!(all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["main", "team"], "a listed store with the home name is dropped");
        assert_eq!(find(&home, "team").unwrap(), Path::new("/somewhere/team"));
    }

    #[test]
    fn an_unknown_name_says_which_names_exist() {
        let home = folder("stores_unknown", "store_name = main\n");
        let e = find(&home, "nope").unwrap_err();
        assert!(e.contains("no store named nope") && e.contains("known: main"), "{e}");
    }

    #[test]
    fn a_folder_called_store_is_named_after_its_parent() {
        let parent = folder("stores_parent", "");
        let store = parent.join("store");
        std::fs::create_dir_all(&store).unwrap();
        assert_eq!(list(&store)[0].name, parent.file_name().unwrap().to_string_lossy());
    }
}
