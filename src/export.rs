use crate::config::Config;
use crate::git::{run_git, R};
use crate::stores;
use crate::store::{Actor, Store};
use crate::status::Status;
use crate::task::{Field, Task};
use crate::tree;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// What `mon export` was asked for.
pub struct Options {
    /// A store name from `mon stores`, or a folder.
    pub to: String,
    /// Absolute paths under this folder are written relative to it; default: the `workdir` of the source store.
    pub base: Option<String>,
    /// Remove the tasks from the source store and leave one pointer task.
    pub moving: bool,
}

/// The task and all it contains, by parent.
fn subtree(all: &[Task], root: u32) -> Vec<u32> {
    let mut ids = vec![root];
    let mut at = 0;
    while at < ids.len() {
        let parent = ids[at];
        ids.extend(all.iter().filter(|t| t.parent() == Some(parent)).map(|t| t.id()));
        at += 1;
    }
    ids
}

/// Refuse a tree that is tied to tasks that would stay behind: a task inside that follows or sits under one outside (the top task may,
/// its links are dropped), or, when moving, a task outside that follows or sits under one inside.
fn check_links(all: &[Task], ids: &[u32], root: u32, moving: bool) -> R<()> {
    let inside: HashSet<u32> = ids.iter().copied().collect();
    let mut problems = vec![];
    for t in all.iter().filter(|t| inside.contains(&t.id()) && t.id() != root) {
        let links = t.parent().into_iter().chain(t.after());
        if let Some(out) = links.into_iter().find(|l| !inside.contains(l)) {
            problems.push(format!("{} follows or sits under {out}, outside the tree", t.id()));
        }
    }
    if moving {
        for t in all.iter().filter(|t| !inside.contains(&t.id())) {
            if let Some(into) = t.parent().into_iter().chain(t.after()).find(|l| inside.contains(l)) {
                problems.push(format!("{} (outside) follows or sits under {into}", t.id()));
            }
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(format!("the tree of {root} is tied to other tasks: {}", problems.join("; ")))
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => Path::new(&std::env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(path),
    }
}

/// The folder of the destination: a store name, else a folder (a missing or empty folder becomes a new store).
fn destination(src: &Store, to: &str) -> R<(String, PathBuf)> {
    let named = stores::find(&stores::home(&src.root), to);
    if let Ok(root) = named {
        return Ok((to.to_string(), root));
    }
    if !(to.starts_with('/') || to.starts_with("~/") || to.starts_with('.')) {
        return named.map(|root| (to.to_string(), root));
    }
    let root = expand_home(to);
    let name = root.file_name().map_or_else(|| to.to_string(), |n| n.to_string_lossy().to_string());
    Ok((name, root))
}

fn make_store_if_new(root: &Path) -> R<()> {
    if root.join(".git").exists() {
        return Ok(());
    }
    if root.exists() && std::fs::read_dir(root).map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("{} is a folder with files and no git repository: not a store", root.display()));
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    run_git(root, &["init", "-q", "-b", "main"]).map(|_| ())
}

/// Copy the tree of task `id` into another store, ids kept; with `moving`, remove it here and leave a pointer task.
pub fn run(src: &Store, id: u32, opts: &Options, actor: &Actor, now: &str) -> R<String> {
    if opts.moving && !matches!(actor, Actor::Owner) {
        return Err(Store::deny(actor, "move tasks to another store; copy them, the owner removes the originals"));
    }
    let all = src.load_all()?;
    tree::find(&all, id).ok_or(format!("no task {id}"))?;
    let ids = subtree(&all, id);
    check_links(&all, &ids, id, opts.moving)?;

    let (name, dst_root) = destination(src, &opts.to)?;
    if std::fs::canonicalize(&dst_root).ok() == std::fs::canonicalize(&src.root).ok() {
        return Err("the destination is this store".into());
    }
    make_store_if_new(&dst_root)?;
    let dst = Store::open(&dst_root);
    let _lock = dst.lock()?;
    let clash: Vec<String> = dst.load_all()?.iter().filter(|t| ids.contains(&t.id())).map(|t| t.id().to_string()).collect();
    if !clash.is_empty() {
        return Err(format!("{name} already has task {}; nothing was copied", clash.join(", ")));
    }

    let base = opts.base.clone().or_else(|| Config::load(&src.root).workdir).map(|b| format!("{}/", expand_home(&b).display()));
    std::fs::create_dir_all(dst_root.join("tasks")).map_err(|e| e.to_string())?;
    let mut copied_files = vec![];
    for task in all.iter().filter(|t| ids.contains(&t.id())) {
        let mut text = task.render();
        if let Some(prefix) = &base {
            text = text.replace(prefix.as_str(), "");
        }
        let mut moved = Task::parse(&text)?;
        if task.id() == id {
            moved.set(Field::Parent.as_str(), "");
            moved.set(Field::After.as_str(), "");
            moved.add_log(now, &format!("copied from store {} by {}", crate::stores::list(&stores::home(&src.root))[0].name, actor.name()));
        }
        std::fs::write(dst_root.join(format!("tasks/{:04}.md", task.id())), moved.render()).map_err(|e| e.to_string())?;
        for d in Store::deliverables(&moved).unwrap_or_default() {
            let inside_store = src.root.join(&d.value);
            if !d.value.starts_with('/') && inside_store.is_file() {
                let target = dst_root.join(&d.value);
                std::fs::create_dir_all(target.parent().unwrap_or(&dst_root)).map_err(|e| e.to_string())?;
                std::fs::copy(&inside_store, &target).map_err(|e| e.to_string())?;
                copied_files.push(d.value);
            }
        }
    }
    run_git(&dst_root, &["add", "tasks"])?;
    for f in &copied_files {
        run_git(&dst_root, &["add", f])?;
    }
    run_git(&dst_root, &["commit", "-q", "-m", &format!("add: {} tasks copied from another store (top task {id})", ids.len())])?;

    let mut report = format!("copied {} tasks (top task {id}) to {name}", ids.len());
    let home = std::env::var("HOME").unwrap_or_default();
    let left: usize = ids.iter().filter_map(|i| std::fs::read_to_string(dst_root.join(format!("tasks/{i:04}.md"))).ok()).map(|t| t.matches(&home).count()).sum();
    if left > 0 && !home.is_empty() {
        report.push_str(&format!("; {left} absolute paths under your home folder remain (give --base FOLDER to make them relative)"));
    }
    if base.is_some() && !Config::load(&dst_root).workdir.is_some() {
        report.push_str(&format!("; set `workdir = FOLDER` in {}/agent-monitor.local.conf so relative paths resolve on this machine", dst_root.display()));
    }
    if opts.moving {
        point_to_copy(src, &ids, id, &name, now)?;
        report.push_str("; the originals are removed and the top task is now a pointer");
    }
    Ok(report)
}

/// Remove the copied tasks here, keeping the top task as a pointer so links and notes that name it still lead somewhere.
fn point_to_copy(src: &Store, ids: &[u32], id: u32, name: &str, now: &str) -> R<()> {
    for gone in ids.iter().filter(|i| **i != id) {
        std::fs::remove_file(src.root.join(format!("tasks/{gone:04}.md"))).map_err(|e| e.to_string())?;
    }
    let path = src.root.join(format!("tasks/{id:04}.md"));
    let mut top = Task::parse(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?)?;
    top.fields.retain(|(k, _)| Field::parse(k) != Some(Field::Deliverable));
    top.set(Field::Status.as_str(), Status::Wait.as_str());
    top.set(Field::Tags.as_str(), "pointer");
    top.body = format!("Moved to the store {name}: `mon --store {name} show {id}`.\n");
    top.add_log(now, &format!("moved to store {name}; the tasks under it are no longer here"));
    std::fs::write(&path, top.render()).map_err(|e| e.to_string())?;
    run_git(&src.root, &["add", "-A", "tasks"])?;
    run_git(&src.root, &["commit", "-q", "-m", &format!("move: tasks under {id} to store {name}")]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, parent: Option<u32>, after: &[u32]) -> Task {
        let mut t = Task { fields: vec![], body: String::new() };
        t.set(Field::Id.as_str(), &id.to_string());
        t.set(Field::Parent.as_str(), &parent.map(|p| p.to_string()).unwrap_or_default());
        t.set(Field::After.as_str(), &after.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(","));
        t
    }

    #[test]
    fn the_subtree_is_the_task_and_everything_under_it() {
        let all = [task(1, None, &[]), task(2, Some(1), &[]), task(3, Some(2), &[2]), task(4, None, &[])];
        assert_eq!(subtree(&all, 1), [1, 2, 3]);
    }

    #[test]
    fn a_task_inside_that_follows_one_outside_blocks_the_copy() {
        let all = [task(1, None, &[]), task(2, Some(1), &[9]), task(9, None, &[])];
        let e = check_links(&all, &subtree(&all, 1), 1, false).unwrap_err();
        assert!(e.contains("2 follows or sits under 9"), "{e}");
    }

    #[test]
    fn the_top_task_may_have_links_but_moving_needs_no_outside_task_to_point_in() {
        let all = [task(5, None, &[]), task(1, Some(5), &[5]), task(2, Some(1), &[]), task(7, None, &[2])];
        let ids = subtree(&all, 1);
        assert!(check_links(&all, &ids, 1, false).is_ok());
        assert!(check_links(&all, &ids, 1, true).unwrap_err().contains("7 (outside)"));
    }
}
