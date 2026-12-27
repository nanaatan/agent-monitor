use crate::store::Store;
use crate::task::Task;
use crate::tree;
use crate::util::minutes;

/// Fact values (pack_depth, log_tail_lines, brief_stale_hours, pack_budget_tokens).
pub const DEPTH: usize = 3;
pub const LOG_TAIL: usize = 5;
pub const STALE_HOURS: i64 = 24;
pub const BUDGET_TOKENS: usize = 1500;
/// A brief is limited by size, not by lines: 500 tokens, about 2000 characters, so a context pack stays short.
pub const BRIEF_MAX_TOKENS: usize = 500;

/// shortcut: a token is counted as 4 characters; replace with the real tokenizer when one is chosen.
pub fn tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

fn deliverable_text(t: &Task) -> String {
    Store::deliverables(t).unwrap_or_default().first().map(|d| d.label()).unwrap_or_else(|| "none".into())
}

fn last_update(t: &Task) -> Option<i64> {
    let from_log = t.log_lines().iter().filter_map(|l| l.get(3..19)).filter_map(minutes).max();
    from_log.or_else(|| t.get("created").and_then(minutes))
}

/// The minimum context for one task: its ancestors up to `depth` as title, first description line and
/// deliverable; the leaf in full; its blockers with their deliverables; siblings as title and status. Over the budget
/// the siblings go first, then the farthest ancestors, never the leaf.
pub fn context(all: &[Task], id: u32, depth: usize, now: &str, budget: usize) -> Result<String, String> {
    let t = tree::find(all, id).ok_or(format!("no task {id}"))?;
    let stale = match (minutes(now), last_update(t)) {
        (Some(n), Some(u)) => n - u > STALE_HOURS * 60,
        _ => true,
    };
    let header = format!("context for {id}, generated {now}, {}\n", if stale { "stale" } else { "fresh" });

    let mut anc: Vec<String> = tree::ancestors(all, id)
        .into_iter()
        .take(depth)
        .map(|a| format!("ancestor {}: {} | {} | deliverable: {}\n", a.id(), a.title(), a.description().lines().next().unwrap_or(""), deliverable_text(a)))
        .collect();

    let mut leaf = format!(
        "leaf {id}: {}\nstatus: {}\nwho: {}\ndescription:\n{}\ndeliverables:\n",
        t.title(), t.status()?.display(), t.get("who").unwrap_or(""), t.description()
    );
    for d in Store::deliverables(t)? {
        leaf.push_str(&format!("- {}{}\n", d.label(), if d.title.is_empty() { String::new() } else { format!(" ({} {})", d.kind, d.value) }));
    }
    leaf.push_str("log:\n");
    let log = t.log_lines();
    for l in &log[log.len().saturating_sub(LOG_TAIL)..] {
        leaf.push_str(&format!("{l}\n"));
    }
    leaf.push_str("blockers:\n");
    for b in tree::blockers(all, t) {
        leaf.push_str(&format!("- {} {} [{}]: {}\n", b.id(), b.title(), b.status()?.display(), deliverable_text(b)));
    }

    let mut sib: Vec<String> = match t.parent() {
        Some(p) => tree::children(all, p)
            .into_iter()
            .filter(|s| s.id() != id)
            .map(|s| format!("sibling {}: {} [{}]\n", s.id(), s.title(), s.status().map(|x| x.display()).unwrap_or("?")))
            .collect(),
        None => vec![],
    };

    let build = |anc: &[String], sib: &[String]| format!("{header}{}{leaf}{}", anc.concat(), sib.concat());
    while tokens(&build(&anc, &sib)) > budget && !sib.is_empty() {
        sib.pop();
    }
    while tokens(&build(&anc, &sib)) > budget && !anc.is_empty() {
        anc.pop();
    }
    Ok(build(&anc, &sib))
}

fn is_signature(l: &str) -> bool {
    ["fn ", "pub fn ", "pub(crate) fn ", "async fn ", "pub async fn ", "def ", "async def ", "function ", "export function ", "class ", "pub struct ", "pub enum ", "struct ", "enum "].iter().any(|p| l.starts_with(p))
}

/// The signatures of a source file: its function, class and type lines, without bodies. Only the deliverable files are read, never the whole repository.
pub fn signatures_of(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| is_signature(l)).map(|l| l.trim_end_matches('{').trim().to_string()).collect()
}

/// The context text with the signatures of the leaf's source deliverables added, cut so the whole stays within the budget.
pub fn with_signatures(base: String, all: &[Task], id: u32, root: &std::path::Path, budget: usize) -> String {
    let Some(t) = tree::find(all, id) else { return base };
    let mut extra = String::new();
    for d in Store::deliverables(t).unwrap_or_default() {
        if !["rs", "py", "ts", "js", "go"].iter().any(|e| d.value.ends_with(&format!(".{e}"))) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(crate::deliverable::locate(root, &d.value)) else { continue };
        let sigs = signatures_of(&text);
        if sigs.is_empty() {
            continue;
        }
        let mut header = Some(format!("signatures in {}:\n", d.value));
        for s in sigs.into_iter().take(40) {
            let line = format!("{}- {s}\n", header.as_deref().unwrap_or(""));
            if tokens(&format!("{base}{extra}{line}")) > budget {
                return format!("{base}{extra}");
            }
            extra.push_str(&line);
            header = None;
        }
    }
    format!("{base}{extra}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_lists_deliverable_signatures() {
        let dir = std::env::temp_dir().join(format!("agentmon-sig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lib.rs"), "use x;\npub fn plan(a: u32) -> u32 {\n    let hidden = 1;\n}\nstruct Node {\n}\n").unwrap();
        let leaf = Task::parse("---\nid: 1\ntitle: T\nstatus: doing\nparent: \nafter: \nwho: ai\ndeliverable: code|lib.rs|abc|\ncreated: 2026-12-24 08:00\n---\n").unwrap();
        let all = vec![leaf];
        let base = context(&all, 1, 3, "2026-12-24 09:00", BUDGET_TOKENS).unwrap();
        let text = with_signatures(base.clone(), &all, 1, &dir, BUDGET_TOKENS);
        assert!(text.contains("signatures in lib.rs") && text.contains("- pub fn plan(a: u32) -> u32") && text.contains("- struct Node"), "{text}");
        assert!(!text.contains("hidden"), "bodies are not in the context");
        assert!(tokens(&with_signatures(base.clone(), &all, 1, &dir, tokens(&base) + 3)) <= tokens(&base) + 3, "the budget still holds");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn task(id: u32, parent: &str, status: &str, who: &str, after: &str, body: &str) -> Task {
        Task::parse(&format!(
            "---\nid: {id}\ntitle: T{id}\nstatus: {status}\nparent: {parent}\nafter: {after}\nwho: {who}\ncreated: 2026-12-24 08:00\n---\n{body}"
        ))
        .unwrap()
    }

    fn tree3() -> Vec<Task> {
        vec![
            task(1, "", "doing", "human", "", "Goal of the project.\nmore\n\n## Log\n"),
            task(2, "1", "doing", "ai", "", "Part brief.\n\n## Log\n"),
            task(3, "2", "doing", "ai", "4", "Leaf brief line.\n\n## Log\n- [2026-12-24 09:00] started\n"),
            task(4, "2", "review", "ai", "", "\n## Log\n"),
            task(5, "2", "todo", "human", "", "\n## Log\n"),
        ]
    }

    #[test]
    fn context_golden_and_budget() {
        let all = tree3();
        let full = context(&all, 3, 3, "2026-12-24 10:00", BUDGET_TOKENS).unwrap();
        let want = "context for 3, generated 2026-12-24 10:00, fresh\n\
ancestor 2: T2 | Part brief. | deliverable: none\n\
ancestor 1: T1 | Goal of the project. | deliverable: none\n\
leaf 3: T3\nstatus: doing\nwho: ai\ndescription:\nLeaf brief line.\ndeliverables:\nlog:\n- [2026-12-24 09:00] started\n\
blockers:\n- 4 T4 [review]: none\n\
sibling 4: T4 [review]\nsibling 5: T5 [todo]\n";
        assert_eq!(full, want);
        // stale after 24 hours without update
        assert!(context(&all, 3, 3, "2026-12-25 10:00", BUDGET_TOKENS).unwrap().contains("stale"));
        // depth limits the ancestors
        assert!(!context(&all, 3, 1, "2026-12-24 10:00", BUDGET_TOKENS).unwrap().contains("ancestor 1"));
        // a tight budget drops siblings first, then ancestors, and keeps the leaf
        let leaf_only = context(&all, 3, 3, "2026-12-24 10:00", 1).unwrap();
        assert!(leaf_only.contains("leaf 3: T3") && !leaf_only.contains("sibling") && !leaf_only.contains("ancestor"));
        let no_sib = context(&all, 3, 3, "2026-12-24 10:00", tokens(&full) - 1).unwrap();
        assert!(!no_sib.contains("sibling 5") && no_sib.contains("ancestor 1"));
    }
}
