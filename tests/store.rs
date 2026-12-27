use agent_monitor::git::run_git;
use agent_monitor::status::Status;
use agent_monitor::store::{Actor, Store, REVIEW_LIMIT_LINES};
use std::path::{Path, PathBuf};

const NOW: &str = "2026-12-24 10:00";

/// A fresh folder under the project's target dir (cargo's CARGO_TARGET_TMPDIR), never /tmp.
fn fresh(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn repo(name: &str) -> Store {
    let d = fresh(name);
    run_git(&d, &["init", "-q", "-b", "main"]).unwrap();
    Store::open(d)
}

fn agent(assigned: u32) -> Actor {
    Actor::Agent { name: "bot".into(), assigned }
}

fn add(s: &Store, who: &Actor, title: &str, parent: Option<u32>) -> u32 {
    s.add(who, agent_monitor::store::NewTask { title: title, parent: parent, who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap()
}

/// Explain deliverable `index` of a task, as the input guard demands before anything else changes the task.
fn explain(s: &Store, id: u32, index: usize) {
    let parts: Vec<String> = ["what", "why", "look", "not", "current"].iter().map(|p| p.to_string()).collect();
    s.set_deliverable_explanation(&Actor::Owner, id, index, &parts, NOW).unwrap();
}

/// Put an old, unexplained deliverable line into a task file, the way data from before the explanation looks.
fn old_deliverable(s: &Store, id: u32, line: &str) {
    let p = s.root.join(format!("tasks/{id:04}.md"));
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, text.replacen("\ntitle:", &format!("\ndeliverable: {line}\ntitle:"), 1)).unwrap();
}

/// Add a document deliverable whose file exists, and approve it as the owner.
fn proven(s: &Store, id: u32, file: &str) {
    std::fs::write(s.root.join(file), "result").unwrap();
    s.add_explained(&Actor::Owner, id, agent_monitor::deliverable::Kind::Document, file, NOW).unwrap();
    s.approve(&Actor::Owner, id, 0, NOW).unwrap();
}

#[test]
fn done_refused_unless_every_deliverable_valid() {
    let s = repo("done_gate");
    let o = Actor::Owner;
    let parent = add(&s, &o, "container", None);
    let leaf = add(&s, &o, "leaf", Some(parent));

    // leaf: no deliverable
    let e = s.set_status(&o, leaf, Status::Done, "", NOW).unwrap_err();
    assert!(e.contains("no deliverable"), "{e}");
    // listed but the file does not exist yet
    s.add_explained(&o, leaf, agent_monitor::deliverable::Kind::Document, "out.md", NOW).unwrap();
    assert!(s.set_status(&o, leaf, Status::Done, "", NOW).unwrap_err().contains("out.md"));
    // exists and recorded, but not approved
    std::fs::write(s.root.join("out.md"), "v1").unwrap();
    s.record_deliverable(&o, leaf, 0, NOW).unwrap();
    assert!(s.set_status(&o, leaf, Status::Done, "", NOW).unwrap_err().contains("not approved"));
    // approved, then the file changes: no longer valid
    s.approve(&o, leaf, 0, NOW).unwrap();
    std::fs::write(s.root.join("out.md"), "v2").unwrap();
    assert!(s.set_status(&o, leaf, Status::Done, "", NOW).unwrap_err().contains("changed"));
    // record again: the old approval no longer matches
    s.record_deliverable(&o, leaf, 0, NOW).unwrap();
    assert!(s.set_status(&o, leaf, Status::Done, "", NOW).unwrap_err().contains("not approved"));
    s.approve(&o, leaf, 0, NOW).unwrap();
    s.set_status(&o, leaf, Status::Done, "", NOW).unwrap();

    // container: it needs no deliverable of its own, the leaf's below it counts; it still waits for the child
    s.set_status(&o, leaf, Status::Doing, "child changed", NOW).unwrap(); // owner reopens the child, a note is required
    assert!(s.set_status(&o, parent, Status::Done, "", NOW).unwrap_err().contains("child"));
    s.set_status(&o, leaf, Status::Done, "", NOW).unwrap(); // its approved deliverable is still valid
    s.set_status(&o, parent, Status::Done, "", NOW).unwrap();
}

#[test]
fn remove_keeps_file_and_reason() {
    let s = repo("removed");
    let id = add(&s, &Actor::Owner, "x", None);
    assert!(s.set_status(&Actor::Owner, id, Status::Cancelled, "", NOW).is_err());
    s.set_status(&Actor::Owner, id, Status::Cancelled, "duplicate", NOW).unwrap();
    let t = s.get(id).unwrap();
    assert_eq!(t.status(), Ok(Status::Cancelled));
    assert!(s.root.join(format!("tasks/{id:04}.md")).is_file(), "the file stays");
    assert!(t.log_lines().last().unwrap().contains("removed (duplicate)"));
}

#[test]
fn review_needs_a_recorded_valid_deliverable_first_for_the_owner_and_for_agents() {
    let s = repo("review_gate");
    let o = Actor::Owner;
    let id = add(&s, &o, "work", None);
    let a = agent(id);
    // no deliverable at all: refused for the owner and for the agent that works on it
    let e = s.set_status(&o, id, Status::Review, "", NOW).unwrap_err();
    assert!(e.contains("no deliverable") && e.contains("review"), "{e}");
    assert!(s.set_status(&a, id, Status::Review, "", NOW).is_err());
    // a deliverable whose file does not exist yet stays unrecorded: still refused
    s.add_explained(&a, id, agent_monitor::deliverable::Kind::Document, "later.md", NOW).unwrap();
    let e = s.set_status(&a, id, Status::Review, "", NOW).unwrap_err();
    assert!(e.contains("later.md"), "{e}");
    // the file appears and is recorded: review works
    std::fs::write(s.root.join("later.md"), "x").unwrap();
    s.record_deliverable(&a, id, 0, NOW).unwrap();
    s.set_status(&a, id, Status::Review, "", NOW).unwrap();
    // a file changed after it was recorded is refused when the task goes back to review
    s.set_status(&a, id, Status::Doing, "", NOW).unwrap();
    std::fs::write(s.root.join("later.md"), "changed").unwrap();
    assert!(s.set_status(&a, id, Status::Review, "", NOW).unwrap_err().contains("changed since"));
    // doing and todo are not gated
    s.set_status(&o, id, Status::Todo, "", NOW).unwrap();
}

#[test]
fn agent_write_rule_refuses() {
    let s = repo("agent_rule");
    let o = Actor::Owner;
    let mine = add(&s, &o, "assigned", None);
    let other = add(&s, &o, "someone else's", None);
    let a = agent(mine);

    // allowed: child under the assigned task (gets the proposed tag), log, deliverable, doing, review
    let child = s.add(&a, agent_monitor::store::NewTask { title: "sub", parent: Some(mine), who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap();
    assert!(s.get(child).unwrap().tags().contains(&"proposed"));
    s.log(&a, mine, "started", NOW).unwrap();
    std::fs::write(s.root.join("a.md"), "x").unwrap();
    s.add_explained(&a, mine, agent_monitor::deliverable::Kind::Document, "a.md", NOW).unwrap();
    s.set_status(&a, mine, Status::Doing, "", NOW).unwrap();
    s.set_status(&a, mine, Status::Review, "", NOW).unwrap();
    // allowed: edit and soft-remove its own proposed task
    s.update(&a, child, "title", "sub renamed").unwrap();
    assert!(s.update(&a, child, "tags", "").is_err(), "an agent cannot accept its own proposed task");
    s.update(&a, child, "tags", "proposed,x").unwrap();
    s.set_status(&a, child, Status::Cancelled, "not needed", NOW).unwrap();

    // refused
    assert!(s.set_status(&a, mine, Status::Done, "", NOW).is_err());
    assert!(s.set_status(&a, mine, Status::Cancelled, "x", NOW).is_err());
    assert!(s.set_status(&a, other, Status::Doing, "", NOW).is_err());
    assert!(s.log(&a, other, "hi", NOW).is_err());
    let outside = s.add(&a, agent_monitor::store::NewTask { title: "outside", parent: Some(other), who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).expect("any agent may add under any task");
    s.set_status(&a, outside, Status::Cancelled, "test", NOW).unwrap(); // its own task, and it must not block `other` below
    assert!(s.add(&a, agent_monitor::store::NewTask { title: "no parent", parent: None, who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).is_err());
    s.update(&a, mine, "title", "renamed").unwrap(); // any agent may edit any task
    assert!(s.approve(&a, mine, 0, NOW).is_err());
    // an agent may not reopen a done task: the owner finishes it first
    proven(&s, other, "b.md");
    s.set_status(&o, other, Status::Done, "", NOW).unwrap();
    assert!(s.set_status(&agent(other), other, Status::Doing, "", NOW).is_err());
    // the proposed tag stays until the owner accepts: here it was removed by the agent only for its own
    assert!(s.set_status(&a, mine, Status::Cancelled, "x", NOW).is_err());
}

#[test]
fn a_task_cannot_be_approved_or_done_before_what_it_follows_but_work_goes_on() {
    let s = repo("blockers");
    let o = Actor::Owner;
    let (a, b, c) = (add(&s, &o, "a", None), add(&s, &o, "b", None), add(&s, &o, "c", None));
    s.update(&o, c, "after", &format!("{a},{b}")).unwrap();
    // work on c goes on while a and b wait for review
    s.set_status(&o, c, Status::Doing, "", NOW).unwrap();
    std::fs::write(s.root.join("c.md"), "x").unwrap();
    s.add_explained(&o, c, agent_monitor::deliverable::Kind::Document, "c.md", NOW).unwrap();
    s.set_status(&o, c, Status::Review, "", NOW).unwrap();
    // but it is neither approved nor done, not even by the owner
    let e = s.approve(&o, c, 0, NOW).unwrap_err();
    assert!(e.contains("before what it follows is done") && e.contains("a (todo)") && e.contains("b (todo)"), "{e}");
    assert!(s.set_status(&o, c, Status::Done, "", NOW).is_err());
    proven(&s, a, "a.md");
    s.set_status(&o, a, Status::Done, "", NOW).unwrap();
    assert!(s.approve(&o, c, 0, NOW).unwrap_err().contains("b (todo)"), "b is still open");
    proven(&s, b, "b.md");
    s.set_status(&o, b, Status::Done, "", NOW).unwrap();
    s.approve(&o, c, 0, NOW).unwrap();
    assert!(s.approve(&o, c, 0, NOW).unwrap_err().contains("already approved"), "an approved deliverable is not approved a second time");
    s.set_status(&o, c, Status::Done, "", NOW).unwrap();
}

#[test]
fn store_add_status_sync_roundtrip_with_local_bare_remote() {
    let base = fresh("sync");
    let bare = base.join("remote.git");
    run_git(&base, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]).unwrap();
    let (a, b) = (base.join("a"), base.join("b"));
    for d in [&a, &b] {
        std::fs::create_dir_all(d).unwrap();
        run_git(d, &["init", "-q", "-b", "main"]).unwrap();
        run_git(d, &["remote", "add", "origin", bare.to_str().unwrap()]).unwrap();
    }
    let (sa, sb) = (Store::open(&a), Store::open(&b));
    let o = Actor::Owner;

    // A adds and pushes to the empty remote; B pulls it, changes it, pushes; A pulls the change
    let id = add(&sa, &o, "first", None);
    sa.sync().unwrap();
    sb.sync().unwrap();
    assert_eq!(sb.get(id).unwrap().title(), "first");
    sb.set_status(&o, id, Status::Doing, "", NOW).unwrap();
    sb.log(&o, id, "from b", NOW).unwrap();
    sb.sync().unwrap();
    sa.sync().unwrap();
    let t = sa.get(id).unwrap();
    assert_eq!(t.status(), Ok(Status::Doing));
    assert!(t.log_lines().last().unwrap().contains("from b"));
    // every change is a commit
    assert!(run_git(&a, &["log", "--oneline"]).unwrap().lines().count() >= 3);

    // diverged histories: the pull is not a fast-forward, nothing is merged, writes stop
    add(&sa, &o, "only on a", None);
    add(&sb, &o, "only on b", None);
    sa.sync().unwrap();
    let before = run_git(&b, &["rev-parse", "HEAD"]).unwrap();
    let e = sb.sync().unwrap_err();
    assert!(e.contains("writes stopped"), "{e}");
    assert_eq!(run_git(&b, &["rev-parse", "HEAD"]).unwrap(), before, "no merge, no rebase");
    assert!(sb.log(&o, id, "blocked", NOW).unwrap_err().contains("writes are stopped"));
    // another remote is never touched: sync names only the configured one
    assert!(run_git(&b, &["config", "agentmon.remote", "nowhere"]).is_ok());
    assert!(sb.sync().unwrap_err().contains("no remote named nowhere"));
}

#[test]
fn diff_over_review_limit_warns_and_does_not_block() {
    let s = repo("diff_limit");
    let code = fresh("diff_limit_code");
    run_git(&code, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(code.join("base.txt"), "one\n").unwrap();
    run_git(&code, &["add", "."]).unwrap();
    run_git(&code, &["commit", "-q", "-m", "base"]).unwrap();
    let head = run_git(&code, &["rev-parse", "HEAD"]).unwrap();

    let o = Actor::Owner;
    let id = add(&s, &o, "big change", None);

    // small change, untracked file included, no warning
    std::fs::write(code.join("new.txt"), "a\nb\n").unwrap();
    let (files, lines, warn) = s.snapshot_code(&o, id, &code, NOW).unwrap();
    explain(&s, id, 0); // the guard refuses the next change to the task until the snapshot is explained
    assert_eq!((files, lines, warn), (1, 2, None));
    // no branch moved, the real index and work tree are untouched
    assert_eq!(run_git(&code, &["rev-parse", "HEAD"]).unwrap(), head);
    assert!(run_git(&code, &["status", "--porcelain"]).unwrap().contains("?? new.txt"));

    // over the limit: a warning, and approval still works
    let big: String = (0..REVIEW_LIMIT_LINES + 1).map(|i| format!("line {i}\n")).collect();
    std::fs::write(code.join("big.txt"), big).unwrap();
    let (_, lines, warn) = s.snapshot_code(&o, id, &code, NOW).unwrap();
    assert!(lines > REVIEW_LIMIT_LINES);
    assert!(warn.unwrap().contains("over the review limit"));
    let n = Store::deliverables(&s.get(id).unwrap()).unwrap().len();
    assert_eq!(n, 1, "the same snapshot deliverable is refreshed, not duplicated");
    s.approve(&o, id, 0, NOW).unwrap();
    // after approval the approved commit is the new base: only later changes show
    let (_, lines, warn) = s.snapshot_code(&o, id, &code, NOW).unwrap();
    assert_eq!((lines, warn), (0, None));
}

#[test]
fn deliverables_the_monitor_makes_or_edits_do_not_lock_the_task() {
    use agent_monitor::deliverable::Kind;
    let s = repo("no_lock");
    let code = fresh("no_lock_code");
    run_git(&code, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(code.join("f"), "x").unwrap();
    run_git(&code, &["add", "."]).unwrap();
    run_git(&code, &["commit", "-q", "-m", "c"]).unwrap();
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);

    s.proof_run(&o, id, &code, "echo hi", NOW).unwrap();
    s.update(&o, id, "title", "renamed").unwrap();
    assert!(Store::deliverables(&s.get(id).unwrap()).unwrap()[0].title.starts_with("Command output: echo hi"));

    std::fs::write(s.root.join("a.md"), "a").unwrap();
    std::fs::write(s.root.join("b.md"), "b").unwrap();
    s.add_explained(&o, id, Kind::Document, "a.md", NOW).unwrap();
    s.edit_deliverable(&o, id, 1, "b.md", NOW).unwrap();
    s.update(&o, id, "title", "again").unwrap();

    assert!(s.update(&o, id, "deliverables", "x").unwrap_err().contains("not changed with update"));
    std::fs::write(code.join("g"), "y").unwrap();
    s.snapshot_code(&o, id, &code, NOW).unwrap();
    s.update(&o, id, "title", "after the snapshot").unwrap();
}

#[test]
fn export_copies_a_tree_with_ids_and_relative_paths_and_a_move_leaves_a_pointer() {
    use agent_monitor::deliverable::Kind;
    use agent_monitor::export::{run as export, Options};
    let s = repo("export_src");
    let work = fresh("export_work");
    std::fs::write(work.join("a.md"), "a").unwrap();
    let o = Actor::Owner;
    let top = add(&s, &o, "top", None);
    let kid = add(&s, &o, "kid", Some(top));
    s.add_explained(&o, kid, Kind::Document, &format!("{}/a.md", work.display()), NOW).unwrap();
    let options = |to: &Path, moving: bool| Options { to: to.display().to_string(), base: Some(work.display().to_string()), moving };

    let copy = fresh("export_dst").join("new-store");
    let said = export(&s, top, &options(&copy, false), &o, NOW).unwrap();
    assert!(said.contains("copied 2 tasks"), "{said}");
    let copied = Store::open(&copy);
    assert_eq!(copied.get(kid).unwrap().parent(), Some(top), "ids and links inside the tree are kept");
    let line = std::fs::read_to_string(copy.join(format!("tasks/{kid:04}.md"))).unwrap();
    assert!(line.contains("document|a.md|") && !line.contains(&work.display().to_string()), "{line}");
    assert_eq!(run_git(&copy, &["rev-list", "--count", "HEAD"]).unwrap().trim(), "1");
    assert!(s.get(kid).is_ok(), "a copy leaves the original");
    assert!(export(&s, top, &options(&copy, false), &o, NOW).unwrap_err().contains("already has task"));
    assert!(export(&s, top, &options(&fresh("export_agent").join("x"), true), &agent(top), NOW).is_err(), "an agent may not move");

    export(&s, top, &options(&fresh("export_moved").join("y"), true), &o, NOW).unwrap();
    assert!(s.get(kid).is_err(), "the children are gone here");
    assert_eq!(s.get(top).unwrap().status().unwrap().as_str(), "wait", "the top task stays as a pointer");
}

#[test]
fn relative_deliverables_resolve_under_the_workdir_of_this_machine() {
    use agent_monitor::deliverable::Kind;
    let s = repo("workdir");
    let work = fresh("workdir_files");
    std::fs::create_dir_all(work.join("docs")).unwrap();
    std::fs::write(work.join("docs/a.md"), "first").unwrap();
    std::fs::write(s.root.join("agent-monitor.local.conf"), format!("workdir = {}\n", work.display())).unwrap();
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);

    s.add_explained(&o, id, Kind::Document, "docs/a.md", NOW).unwrap();
    s.record_deliverable(&o, id, 0, NOW).unwrap();
    let d = &Store::deliverables(&s.get(id).unwrap()).unwrap()[0];
    assert!(d.check(&s.root).is_ok(), "found under the workdir");
    std::fs::write(work.join("docs/a.md"), "second").unwrap();
    assert!(d.check(&s.root).unwrap_err().contains("changed"), "a change under the workdir is seen");

    s.add_explained(&o, id, Kind::Document, "docs/none.md", NOW).unwrap();
    assert!(s.record_deliverable(&o, id, 1, NOW).unwrap_err().contains("none.md"), "a file in neither place is refused by name");
}

#[test]
fn proof_run_records_output_and_exit() {
    let s = repo("proof");
    let code = fresh("proof_code");
    run_git(&code, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(code.join("f"), "x").unwrap();
    run_git(&code, &["add", "."]).unwrap();
    run_git(&code, &["commit", "-q", "-m", "c"]).unwrap();
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);

    assert_eq!(s.proof_run(&o, id, &code, "echo hello", NOW).unwrap(), 0);
    explain(&s, id, 0);
    let text = std::fs::read_to_string(s.root.join("proofs/0001-1.txt")).unwrap();
    assert!(text.contains("exit: 0") && text.contains("utc: 2026-12-24 10:00") && text.contains("hello") && text.contains("commit: "));
    s.approve(&o, id, 0, NOW).unwrap();
    s.set_status(&o, id, Status::Done, "", NOW).unwrap();

    // a failing command is stored but is not a valid deliverable
    let id2 = add(&s, &o, "t2", None);
    assert_eq!(s.proof_run(&o, id2, &code, "echo bad; exit 3", NOW).unwrap(), 3);
    explain(&s, id2, 0);
    assert!(s.approve(&o, id2, 0, NOW).unwrap_err().contains("did not exit 0"));
}

#[test]
fn check_warns_about_missing_who_deliverable_and_unpacked_ai_leaf() {
    let s = repo("check");
    let o = Actor::Owner;
    let p = add(&s, &o, "parent", None);
    s.add(&o, agent_monitor::store::NewTask { title: "h1", parent: Some(p), who: agent_monitor::task::Who::Human, ..Default::default() }, NOW).unwrap();
    s.add(&o, agent_monitor::store::NewTask { title: "ai", parent: Some(p), who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap();
    s.add(&o, agent_monitor::store::NewTask { title: "h2", parent: Some(p), who: agent_monitor::task::Who::Human, ..Default::default() }, NOW).unwrap();
    let w = s.check().unwrap().join("\n");
    assert!(w.contains("has no deliverable") && w.contains("could be packed"), "{w}");
}

#[test]
fn rereview_after_rejection_diffs_against_last_approved_base() {
    let s = repo("rereview");
    let code = fresh("rereview_code");
    run_git(&code, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(code.join("base.txt"), "base\n").unwrap();
    run_git(&code, &["add", "."]).unwrap();
    run_git(&code, &["commit", "-q", "-m", "base"]).unwrap();
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);

    std::fs::write(code.join("a.txt"), "1\n2\n3\n").unwrap();
    assert_eq!(s.snapshot_code(&o, id, &code, NOW).unwrap().1, 3);
    explain(&s, id, 0);
    // a rejection is no approval: the base does not move, so the next review shows the first three lines and the new two
    std::fs::write(code.join("a.txt"), "1\n2\n3\n4\n5\n").unwrap();
    assert_eq!(s.snapshot_code(&o, id, &code, NOW).unwrap().1, 5);
    // after approval only the change since the approved commit shows
    s.approve(&o, id, 0, NOW).unwrap();
    std::fs::write(code.join("a.txt"), "1\n2\n3\n4\n5\n6\n").unwrap();
    assert_eq!(s.snapshot_code(&o, id, &code, NOW).unwrap().1, 1);
}

#[test]
fn open_deliverable_by_type_and_pinned_diff_survives_gc() {
    use agent_monitor::config::Config;
    let cfg = Config::parse("open.md = emacsclient\nopen.pdf = zathura\nopen.https = firefox");
    assert_eq!(cfg.opener("doc/plan.md"), Some("emacsclient"));
    assert_eq!(cfg.opener("https://github.com/x/pull/1"), Some("firefox"));
    assert_eq!(cfg.opener("data.csv"), None, "a type with no opener is reported, not guessed");

    let s = repo("gc_store");
    let code = fresh("gc_code");
    run_git(&code, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(code.join("f"), "x\n").unwrap();
    run_git(&code, &["add", "."]).unwrap();
    run_git(&code, &["commit", "-q", "-m", "c"]).unwrap();
    let id = add(&s, &Actor::Owner, "t", None);
    std::fs::write(code.join("new"), "n\n").unwrap();
    s.snapshot_code(&Actor::Owner, id, &code, NOW).unwrap();
    let pinned = run_git(&code, &["rev-parse", &format!("refs/agentmon/{id}/result")]).unwrap();
    // an unpinned commit made the same way is collected, the pinned one survives
    let tree = run_git(&code, &["write-tree"]).unwrap();
    let loose = run_git(&code, &["commit-tree", &tree, "-m", "loose"]).unwrap();
    run_git(&code, &["reflog", "expire", "--expire=now", "--all"]).unwrap();
    run_git(&code, &["gc", "-q", "--prune=now"]).unwrap();
    assert!(run_git(&code, &["cat-file", "-e", &loose]).is_err(), "the unpinned commit was collected");
    assert_eq!(run_git(&code, &["cat-file", "-t", &pinned]).unwrap(), "commit");
    let ds = Store::deliverables(&s.get(id).unwrap()).unwrap();
    ds[0].check(&s.root).unwrap();
    // opening records nothing about approval
    assert!(!ds[0].is_approved());
}

#[test]
fn no_hex_colour_in_source() {
    // colours are terminal palette names; the owner's colour source is applied by the terminal theme
    let re = |s: &str| s.as_bytes().windows(7).any(|w| w[0] == b'#' && w[1..].iter().all(|c| c.is_ascii_hexdigit()));
    fn walk(dir: &std::path::Path, re: &dyn Fn(&str) -> bool) {
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            if f.path().is_dir() {
                walk(&f.path(), re);
            } else {
                let text = std::fs::read_to_string(f.path()).unwrap();
                assert!(!re(&text), "{:?} contains a hex colour", f.path());
            }
        }
    }
    walk(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &re);
}

#[test]
fn tree_from_json_and_no_direct_write() {
    use agent_monitor::cli;
    use agent_monitor::json::{parse, J};
    let s = repo("json_tree");
    let o = Actor::Owner;
    let a = add(&s, &o, "root", None);
    let b = add(&s, &o, "child one", Some(a));
    let c = add(&s, &o, "child \"two\"", Some(a));
    s.update(&o, c, "after", &b.to_string()).unwrap();
    proven(&s, b, "b.md");
    s.set_status(&o, b, Status::Done, "", NOW).unwrap();

    let run = |args: &[&str]| cli::run(args.iter().map(|x| x.to_string()).collect(), &s, &o, NOW).unwrap();
    let j = parse(&run(&["list", "--json"])).unwrap();
    let rows = j.arr();
    assert_eq!(rows.len(), 3);
    // the tree the screen needs (parent, children, blockers, progress, title, status) comes out of the json alone
    let by = |id: u32| rows.iter().find(|r| r.get("id").and_then(J::str) == Some(&id.to_string())).unwrap();
    let ids = |r: &J, k: &str| r.get(k).unwrap().arr().iter().map(|x| x.num().unwrap() as u32).collect::<Vec<_>>();
    assert_eq!(ids(by(a), "children"), [b, c]);
    assert_eq!(by(c).get("parent").and_then(J::str), Some(a.to_string().as_str()));
    assert_eq!(by(c).get("title").and_then(J::str), Some("child \"two\""));
    assert_eq!(ids(by(c), "blockers"), Vec::<u32>::new(), "its blocker is done");
    let p = by(a).get("progress").unwrap();
    assert_eq!((p.get("done").and_then(J::num), p.get("total").and_then(J::num)), (Some(1.0), Some(2.0)));
    // one task, one json object, same keys as the file
    assert_eq!(parse(&run(&["show", &b.to_string(), "--json"])).unwrap().get("status").and_then(J::str), Some("done"));

    // no code path of the screen writes under the task folder: it changes tasks only through the task command
    for f in ["ui.rs", "term.rs", "panels.rs"] {
        let text = std::fs::read_to_string(format!("{}/src/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let body = text.split("#[cfg(test)]").next().unwrap();
        for bad in ["fs::write", "File::create", "fs::remove", "fs::rename", "fs::copy", "Task::render", "store.write(", ".write(&t"] {
            assert!(!body.contains(bad), "{f} contains {bad}");
        }
    }
}

#[test]
fn index_rebuild_same_screen_and_one_file_reread() {
    use agent_monitor::store::Loader;
    use agent_monitor::ui::App;
    let s = repo("index");
    let o = Actor::Owner;
    let ids: Vec<u32> = (0..5).map(|i| add(&s, &o, &format!("task {i}"), None)).collect();

    let mut l = Loader::default();
    let first = l.load(&s.root).unwrap();
    assert_eq!((first.len(), l.reads), (5, 5));
    assert_eq!(l.load(&s.root).unwrap(), first);
    assert_eq!(l.reads, 5, "an unchanged folder re-reads nothing");

    // touching one task file re-reads only that file
    s.log(&o, ids[2], "a change", NOW).unwrap();
    let again = l.load(&s.root).unwrap();
    assert_eq!(l.reads, 6);
    assert!(again[2].log_lines().last().unwrap().contains("a change"));

    // deleting the cache and starting over gives the same tasks and the identical screen
    let mut fresh = Loader::default();
    assert_eq!(fresh.load(&s.root).unwrap(), again);
    let screen = |tasks| App::from_parts(s.root.clone(), tasks, vec![], NOW, false).render(100, 30);
    assert_eq!(screen(again.clone()), screen(fresh.load(&s.root).unwrap()));
    // a removed file leaves the cache
    std::fs::remove_file(s.root.join("tasks/0001.md")).unwrap();
    assert_eq!(l.load(&s.root).unwrap().len(), 4);
}

fn commits(s: &Store) -> usize {
    run_git(&s.root, &["rev-list", "--count", "HEAD"]).unwrap().parse().unwrap()
}

#[test]
fn edit_any_field_writes_the_file_in_one_commit() {
    let s = repo("edit_fields");
    let o = Actor::Owner;
    let id = add(&s, &o, "old title", None);
    for (k, v) in [("title", "new title"), ("priority", "A"), ("tags", "x,y"), ("deadline", "2027-01-05"), ("scheduled", "2027-01-01"), ("effort", "2:30"), ("who", "human"), ("after", "7")] {
        let before = commits(&s);
        s.update(&o, id, k, v).unwrap();
        assert_eq!(commits(&s), before + 1, "{k}: exactly one commit");
        assert_eq!(s.get(id).unwrap().get(k), Some(v), "{k}");
    }
    let before = commits(&s);
    s.update(&o, id, "after", "7").unwrap();
    assert_eq!(commits(&s), before, "setting a field to the value it has makes no commit");
    assert!(s.update(&o, id, "status", "done").is_err(), "status has its own command");
}

#[test]
fn describe_replaces_the_brief_and_keeps_the_log() {
    let s = repo("describe");
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);
    s.log(&o, id, "first step", NOW).unwrap();
    s.set_description(&o, id, "line one\nline two", NOW).unwrap();
    let t = s.get(id).unwrap();
    assert_eq!(t.description(), "line one\nline two");
    assert!(t.log_lines().iter().any(|l| l.contains("first step")) && t.log_lines().last().unwrap().contains("brief edited"));
    s.set_description(&o, id, "", NOW).unwrap();
    assert_eq!(s.get(id).unwrap().description(), "");
    // the limit is size, not lines: 40 short lines fit, 2100 characters do not
    s.set_description(&o, id, &"x\n".repeat(40), NOW).unwrap();
    let err = s.set_description(&o, id, &"x".repeat(2100), NOW).unwrap_err();
    assert!(err.contains("tokens") && err.contains("500"), "over the brief limit: {err}");
    s.set_description(&agent(id), id, "mine", NOW).unwrap(); // any agent may edit any task
}

#[test]
fn baseline_is_written_once_for_scheduled_leaves() {
    use agent_monitor::cli;
    let s = repo("baseline");
    let run = |a: &[&str]| cli::run(a.iter().map(|x| x.to_string()).collect(), &s, &Actor::Owner, NOW);
    run(&["add", "scheduled", "--who", "ai", "--effort", "2:00", "--root", "--no-brief"]).unwrap();
    run(&["add", "no effort", "--who", "ai", "--root", "--no-brief"]).unwrap();
    assert_eq!(run(&["baseline"]).unwrap(), "1 baselines written", "a leaf with no effort has no forecast and gets none");
    let b = s.get(1).unwrap().get("baseline").unwrap().to_string();
    assert!(!b.is_empty() && s.get(2).unwrap().get("baseline").is_none());
    assert_eq!(run(&["baseline"]).unwrap(), "0 baselines written");
    assert!(run(&["update", "1", "baseline", "2030-01-01 00:00"]).unwrap_err().contains("written once"));
    assert_eq!(s.get(1).unwrap().get("baseline"), Some(b.as_str()));
}

#[test]
fn sign_verify_and_lineage_through_the_task_command() {
    use agent_monitor::cli;
    let s = repo("signcli");
    let owner = |a: &[&str]| cli::run(a.iter().map(|x| x.to_string()).collect(), &s, &Actor::Owner, NOW);
    owner(&["add", "report", "--who", "ai", "--root", "--no-brief"]).unwrap();
    std::fs::write(s.root.join("r.md"), "draft").unwrap();
    assert!(owner(&["deliverable", "add", "1", "document", "r.md"]).unwrap_err().contains("--title"), "a deliverable needs a title");
    assert!(owner(&["deliverable", "add", "1", "document", "r.md", "--title", "Code: wrong role"]).unwrap_err().contains("Role: what"), "a title of the wrong role is refused and nothing is added");
    let e = owner(&["deliverable", "add", "1", "document", "r.md", "--title", "Document: the draft report"]).unwrap_err();
    assert!(e.contains("--explain"), "a deliverable needs its five-part explanation: {e}");
    assert!(owner(&["deliverable", "add", "1", "document", "r.md", "--title", "Document: the draft report", "--explain", "a|b|c|d|old"]).unwrap_err().contains("status starts with"), "a bad part is refused");
    assert!(owner(&["show", "1"]).unwrap().contains("deliverable") == false, "a refused add writes nothing");
    owner(&["deliverable", "add", "1", "document", "r.md", "--title", "Document: the draft report", "--explain", "a draft|so the owner can read it|the first page|no figures|current"]).unwrap();
    assert!(owner(&["show", "1"]).unwrap().contains("deliverable: Document: the draft report [document r.md]"), "show names the deliverable by its title");
    owner(&["deliverable", "record", "1", "0"]).unwrap();
    let agent = Actor::Agent { name: "claude".into(), assigned: 1 };
    let other = Actor::Agent { name: "codex".into(), assigned: 2 };
    let as_agent = |who: &Actor, a: &[&str]| cli::run(a.iter().map(|x| x.to_string()).collect(), &s, who, NOW);
    assert!(as_agent(&other, &["sign", "1", "0", "made-by"]).is_err(), "an agent assigned elsewhere cannot sign it");
    assert!(as_agent(&agent, &["sign", "1", "0", "seen-by"]).is_err(), "only the owner signs seen-by");
    as_agent(&agent, &["sign", "1", "0", "made-by"]).unwrap();
    let v = owner(&["verify", "1", "0"]).unwrap();
    assert!(v.contains("made-by: Valid(\"claude\")") && v.contains("seen-by: Missing"), "{v}");
    assert!(owner(&["sign", "1", "0", "seen-by"]).unwrap_err().contains("not opened"));
    assert!(owner(&["lineage", "nobody"]).unwrap().is_empty());
}

#[test]
fn graph_tool_is_read_only_and_named_in_the_prompt() {
    use agent_monitor::{cli, launch, task::Task};
    let s = repo("graph");
    let run = |a: &[&str]| cli::run(a.iter().map(|x| x.to_string()).collect(), &s, &Actor::Owner, NOW);
    run(&["add", "root", "--who", "ai", "--root", "--no-brief"]).unwrap();
    run(&["add", "mid", "--who", "ai", "--parent", "1", "--no-brief"]).unwrap();
    run(&["add", "leaf", "--who", "ai", "--parent", "2", "--no-brief"]).unwrap();
    run(&["add", "later", "--who", "ai", "--parent", "1", "--no-brief"]).unwrap();
    run(&["update", "4", "after", "3"]).unwrap();
    let (head, before) = (run_git(&s.root, &["rev-parse", "HEAD"]).unwrap(), launch::fingerprint(std::slice::from_ref(&s.root)));
    let out = run(&["graph", "3"]).unwrap();
    assert!(out.contains("ancestor: 2") && out.contains("ancestor: 1") && out.contains("blocks: 4"), "{out}");
    assert!(run(&["graph", "2"]).unwrap().contains("child: 3"));
    // it writes nothing: no file changed and no commit was made
    assert_eq!((run_git(&s.root, &["rev-parse", "HEAD"]).unwrap(), launch::fingerprint(std::slice::from_ref(&s.root))), (head, before));
    assert!(run(&["graph", "99"]).is_err());
    // an agent identity may call it, and the launch prompt names it
    let all: Vec<Task> = s.load_all().unwrap();
    assert!(launch::prompt(&all, 3, launch::Mode::Ask, "q", NOW).unwrap().contains("`graph 3`"));
}

#[test]
fn create_sibling_and_root_and_move_refuses_a_cycle() {
    use agent_monitor::cli;
    let s = repo("move");
    let o = Actor::Owner;
    let run = |a: &[&str]| cli::run(a.iter().map(|x| x.to_string()).collect(), &s, &o, NOW);
    run(&["add", "root one", "--who", "ai", "--root", "--no-brief"]).unwrap();
    run(&["add", "child", "--who", "ai", "--parent", "1", "--no-brief"]).unwrap();
    run(&["add", "sibling of child", "--who", "human", "--parent", "1", "--effort", "1:00", "--deadline", "2027-02-01", "--no-brief"]).unwrap();
    run(&["add", "second root", "--who", "ai", "--root", "--no-brief"]).unwrap();
    assert!(run(&["add", "placed by accident", "--who", "ai", "--no-brief"]).unwrap_err().contains("--parent ID"), "add without --parent or --root is refused");
    assert!(run(&["add", "no brief", "--who", "ai", "--root"]).unwrap_err().contains("--brief"), "add without a brief is refused");
    let n = run(&["add", "after two", "--who", "ai", "--parent", "1", "--after", "2,3", "--brief", "Needs the child and its sibling first."]).unwrap();
    assert!(n.contains("after 2,3"), "{n}");
    let id: u32 = n.split_whitespace().nth(1).unwrap().trim_end_matches(',').parse().unwrap();
    assert_eq!(s.get(id).unwrap().description(), "Needs the child and its sibling first.", "the brief is written with the task");
    assert!(run(&["add", "bad link", "--who", "ai", "--parent", "1", "--after", "99", "--brief", "x"]).unwrap_err().contains("no task 99"), "a bad link adds nothing");
    assert!(run(&["where", "child"]).unwrap().contains("root one"), "the chain with a matching word is suggested");
    assert!(run(&["where", "zebra"]).unwrap().contains("no chain matches"));
    let all = s.load_all().unwrap();
    assert_eq!((all[2].parent(), all[3].parent()), (Some(1), None));
    assert_eq!(all[2].get("effort"), Some("1:00"));
    // a task moves under another task, and back to the root
    run(&["update", "2", "parent", "4"]).unwrap();
    assert_eq!(s.get(2).unwrap().parent(), Some(4));
    run(&["update", "2", "parent", ""]).unwrap();
    assert_eq!(s.get(2).unwrap().parent(), None);
    // under itself, under its own descendant and under a task that does not exist are refused
    run(&["update", "2", "parent", "1"]).unwrap();
    assert!(run(&["update", "1", "parent", "1"]).unwrap_err().contains("itself"));
    assert!(run(&["update", "1", "parent", "2"]).unwrap_err().contains("descendants"));
    assert!(run(&["update", "1", "parent", "99"]).unwrap_err().contains("no task"));
    assert!(run(&["update", "1", "parent", "abc"]).is_err());
    assert_eq!(s.get(1).unwrap().parent(), None);
}

#[test]
fn remove_deliverable_clears_approval_and_is_logged() {
    let s = repo("del_remove");
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);
    proven(&s, id, "a.md");
    std::fs::write(s.root.join("b.md"), "b").unwrap();
    s.add_explained(&o, id, agent_monitor::deliverable::Kind::Document, "b.md", NOW).unwrap();
    s.remove_deliverable(&o, id, 0, NOW).unwrap();
    let ds = Store::deliverables(&s.get(id).unwrap()).unwrap();
    assert_eq!((ds.len(), ds[0].value.as_str(), ds[0].is_approved()), (1, "b.md", false));
    assert!(s.get(id).unwrap().log_lines().last().unwrap().contains("removed deliverable document a.md"));
    assert!(s.remove_deliverable(&agent(id), id, 0, NOW).is_err(), "only the owner removes");
    assert!(s.remove_deliverable(&o, id, 5, NOW).is_err());
    // editing a value clears the approval and records the new file
    proven(&s, id, "c.md");
    std::fs::write(s.root.join("d.md"), "d").unwrap();
    s.edit_deliverable(&o, id, 1, "d.md", NOW).unwrap();
    let ds = Store::deliverables(&s.get(id).unwrap()).unwrap();
    assert_eq!((ds[1].value.as_str(), ds[1].is_approved(), ds[1].hash.is_empty()), ("d.md", false, false));
}

#[test]
fn undo_reverts_only_own_last_commit_and_history_lists_changes() {
    let s = repo("undo");
    let o = Actor::Owner;
    let id = add(&s, &o, "t", None);
    s.set_status(&o, id, Status::Doing, "", NOW).unwrap();
    assert!(s.history(id).unwrap().lines().count() >= 2);
    assert!(s.history(id).unwrap().contains("agent-monitor status: 1 doing"));
    let msg = s.undo().unwrap();
    assert!(msg.contains("status: 1 doing"), "{msg}");
    assert_eq!(s.get(id).unwrap().status(), Ok(Status::Todo));
    // undoing the undo is a redo
    s.undo().unwrap();
    assert_eq!(s.get(id).unwrap().status(), Ok(Status::Doing));
    // uncommitted changes in tasks block it
    std::fs::write(s.root.join("tasks/0001.md"), "---\nid: 1\n---\n").unwrap();
    assert!(s.undo().unwrap_err().contains("uncommitted"));
    run_git(&s.root, &["checkout", "--", "tasks"]).unwrap();
    // a commit by someone else is never reverted
    std::fs::write(s.root.join("note.txt"), "x").unwrap();
    run_git(&s.root, &["add", "."]).unwrap();
    run_git(&s.root, &["-c", "user.name=someone", "commit", "-q", "-m", "not ours", "--author=someone <s@x>"]).unwrap();
    let e = s.undo().unwrap_err();
    assert!(e.contains("someone") && e.contains("only reverts agent-monitor"), "{e}");
}

#[test]
fn title_limit_is_eighty_characters_on_add_and_update() {
    let s = repo("title_limit");
    let o = Actor::Owner;
    let ok = "x".repeat(80);
    let id = s.add(&o, agent_monitor::store::NewTask { title: &ok, parent: None, who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap();
    let e = s.add(&o, agent_monitor::store::NewTask { title: &"x".repeat(81), parent: None, who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap_err();
    assert!(e.contains("81 characters") && e.contains("limit is 80"), "{e}");
    assert!(s.update(&o, id, "title", &"y".repeat(81)).is_err());
    s.update(&o, id, "title", "short").unwrap();
    assert_eq!(s.get(id).unwrap().title(), "short");
}

#[test]
fn live_update_stamp_changes_when_a_task_is_added_or_rewritten() {
    use agent_monitor::term::stamp;
    let s = repo("live_stamp");
    let o = Actor::Owner;
    let id = add(&s, &o, "one", None);
    let a = stamp(&s.root);
    assert!(a[0].is_some(), "the tasks folder exists after the first add");
    std::thread::sleep(std::time::Duration::from_millis(30));
    // a rewrite by the store (temp file, then rename) must change the folder's time
    s.update(&o, id, "title", "two").unwrap();
    let b = stamp(&s.root);
    assert_ne!(a, b, "a rewritten task is seen");
    std::thread::sleep(std::time::Duration::from_millis(30));
    add(&s, &o, "three", None);
    assert_ne!(b, stamp(&s.root), "a new task is seen");
}

#[test]
fn search_filters_pages_and_hides_closed_tasks_by_default() {
    use agent_monitor::rows::{search, SearchOpts};
    let s = repo("search_api");
    let o = Actor::Owner;
    let root = add(&s, &o, "Alpha root", None);
    let a = add(&s, &o, "Find the needle here", Some(root));
    let b = add(&s, &o, "Another needle", Some(root));
    let c = add(&s, &o, "Unrelated", None);
    s.log(&o, c, "a needle in the log", NOW).unwrap();
    s.set_status(&o, b, Status::Doing, "", NOW).unwrap();
    s.set_status(&o, c, Status::Cancelled, "not needed", NOW).unwrap();
    let ids = |out: &str| out.lines().filter(|l| l.contains("\"t\":\"hit\"")).map(|l| l.split("\"id\":").nth(1).unwrap().split(',').next().unwrap().parse::<u32>().unwrap()).collect::<Vec<_>>();
    let base = || SearchOpts { words: vec!["needle".into()], limit: 20, ..Default::default() };
    assert_eq!(ids(&search(&s, &base()).unwrap()), vec![a, b], "the removed task is hidden by default");
    assert_eq!(ids(&search(&s, &SearchOpts { all: true, ..base() }).unwrap()), vec![a, b, c], "--all brings it back, matched through its log");
    assert_eq!(ids(&search(&s, &SearchOpts { status: Some("doing".into()), ..base() }).unwrap()), vec![b]);
    assert_eq!(ids(&search(&s, &SearchOpts { parent: Some(root), ..base() }).unwrap()), vec![a, b]);
    // paging: one hit per page, the page row says where the next one starts
    let p1 = search(&s, &SearchOpts { limit: 1, ..base() }).unwrap();
    assert_eq!(ids(&p1), vec![a]);
    assert!(p1.contains(&format!("\"after\":{a}")), "{p1}");
    let p2 = search(&s, &SearchOpts { limit: 1, after: a, ..base() }).unwrap();
    assert_eq!(ids(&p2), vec![b]);
    assert!(p2.lines().last().unwrap().contains("\"after\":null"), "{p2}");
    assert!(p1.lines().next().unwrap().contains("\"seq\":"), "every answer carries the seq");
}

#[test]
fn search_by_directory_and_ranked() {
    use agent_monitor::rows::{search, SearchOpts};
    let s = repo("search_dir_rank");
    let o = Actor::Owner;
    let root = add(&s, &o, "Project A", None);
    let kid = add(&s, &o, "plain note", Some(root));
    let other = add(&s, &o, "plain note elsewhere", None);
    s.update(&o, root, "dir", "/work/a").unwrap();
    s.update(&o, other, "dir", "/work/b").unwrap();
    let ids = |out: &str| out.lines().filter(|l| l.contains("\"t\":\"hit\"")).map(|l| l.split("\"id\":").nth(1).unwrap().split(',').next().unwrap().parse::<u32>().unwrap()).collect::<Vec<_>>();
    let base = || SearchOpts { words: vec!["note".into()], limit: 20, ..Default::default() };
    assert_eq!(ids(&search(&s, &SearchOpts { dir: Some("/work/a".into()), ..base() }).unwrap()), vec![kid], "a child takes its parent's directory");
    assert_eq!(ids(&search(&s, &SearchOpts { dir: Some("/work".into()), ..base() }).unwrap()), vec![kid, other], "a parent directory matches both");
    assert!(ids(&search(&s, &SearchOpts { dir: Some("/wor".into()), ..base() }).unwrap()).is_empty(), "a path prefix must end at a folder boundary");
    // ranking: the title counts more than the brief
    let brief_only = add(&s, &o, "unrelated words", None);
    s.set_description(&o, brief_only, "needle needle needle", NOW).unwrap();
    let title_hit = add(&s, &o, "needle in the title", None);
    let r = |rank| search(&s, &SearchOpts { words: vec!["needle".into()], limit: 20, rank, ..Default::default() }).unwrap();
    assert_eq!(ids(&r(false)), vec![brief_only, title_hit], "task order without rank");
    assert_eq!(ids(&r(true)), vec![brief_only, title_hit], "three brief hits (6) beat one title hit (3)");
    let p = search(&s, &SearchOpts { words: vec!["needle".into()], limit: 1, rank: true, after: 1, ..Default::default() }).unwrap();
    assert_eq!(ids(&p), vec![title_hit], "after is a count of hits to skip when ranked");
}

#[test]
fn search_says_how_many_closed_hits_it_left_out() {
    use agent_monitor::rows::{search, SearchOpts};
    let s = repo("search_hidden");
    let o = Actor::Owner;
    add(&s, &o, "invoice open", None);
    let gone = add(&s, &o, "invoice removed", None);
    s.set_status(&o, gone, agent_monitor::status::Status::Cancelled, "dup", NOW).unwrap();
    let q = |all| search(&s, &SearchOpts { words: vec!["invoice".into()], limit: 20, all, ..Default::default() }).unwrap();
    let last = q(false).lines().last().unwrap().to_string();
    assert!(last.contains("\"hidden\":1") && last.contains("add --all"), "the page row names the one closed hit that was left out and the flag that shows it");
    assert!(!q(true).contains("hidden"), "with --all nothing is left out, so nothing is said");
}

#[test]
fn a_deliverable_is_explained_in_five_parts_kept_with_it_and_outside_its_hash() {
    let s = repo("explain");
    let o = Actor::Owner;
    let id = add(&s, &o, "the work", None);
    old_deliverable(&s, id, "link|https://example.org/a|-|");
    old_deliverable(&s, id, "link|https://example.org/b|-|");
    let parts: Vec<String> = ["a link", "shows the claim", "the first line", "anything else", "current"].iter().map(|p| p.to_string()).collect();
    let before = Store::deliverables(&s.get(id).unwrap()).unwrap();
    s.set_deliverable_explanation(&o, id, 1, &parts, NOW).unwrap();
    let after = Store::deliverables(&s.get(id).unwrap()).unwrap();
    assert_eq!(after[1].explanation, parts);
    assert!(after[0].explanation.is_empty(), "only the named deliverable is explained");
    assert_eq!((&after[1].hash, &after[1].approved), (&before[1].hash, &before[1].approved), "the explanation is not in the hash");
    assert!(s.set_deliverable_explanation(&o, id, 5, &parts, NOW).unwrap_err().contains("no such deliverable"));
    assert!(s.set_deliverable_explanation(&o, id, 0, &parts[..4], NOW).is_err());
    assert!(Store::deliverables(&s.get(id).unwrap()).unwrap()[0].explanation.is_empty(), "a refused explanation writes nothing");
    s.remove_deliverable(&o, id, 0, NOW).unwrap();
    assert_eq!(Store::deliverables(&s.get(id).unwrap()).unwrap()[0].explanation, parts, "the explanation moves with its deliverable");
}

#[test]
fn a_task_lists_its_own_and_every_descendants_deliverables_flat_unapproved_first_and_paged() {
    let s = repo("parent_view");
    let o = Actor::Owner;
    let parts: Vec<String> = ["a link", "why", "look", "not", "current"].iter().map(|p| p.to_string()).collect();
    let parent = add(&s, &o, "parent", None);
    let c1 = add(&s, &o, "child one", Some(parent));
    let c2 = add(&s, &o, "child two", Some(parent));
    let c3 = add(&s, &o, "child three, no deliverable", Some(parent));
    let grand = add(&s, &o, "grandchild", Some(c1));
    let great = add(&s, &o, "great-grandchild", Some(grand));
    for (task, link) in [(parent, "p"), (c1, "a"), (c2, "b"), (c2, "c"), (grand, "g"), (great, "h")] {
        old_deliverable(&s, task, &format!("link|https://example.org/{link}|-|"));
    }
    s.set_deliverable_explanation(&o, c2, 0, &parts, NOW).unwrap();
    let all = s.load_all().unwrap();
    let v = Store::review_list(&all, parent, 0, 100).unwrap();
    let got: Vec<(u32, usize, usize)> = v.entries.iter().map(|e| (e.task, e.index, e.depth)).collect();
    assert_eq!(got, vec![(parent, 0, 0), (c1, 0, 1), (grand, 0, 2), (great, 0, 3), (c2, 0, 1), (c2, 1, 1)], "one flat list, tree order: the task, then each descendant and everything under it, with its depth");
    assert_eq!((v.total, v.approved, v.unexplained), (6, 0, 5), "totals cover the whole list; c2's first deliverable is explained");
    assert_eq!(v.entries[1].title, "child one", "each entry names its task");
    // an approved deliverable moves behind those still to review
    assert!(s.approve(&o, c1, 0, NOW).unwrap_err().contains("no explanation"), "the input guard refuses approval of an unexplained deliverable");
    explain(&s, c1, 0);
    s.approve(&o, c1, 0, NOW).unwrap();
    let all = s.load_all().unwrap();
    let v = Store::review_list(&all, parent, 0, 100).unwrap();
    let got: Vec<u32> = v.entries.iter().map(|e| e.task).collect();
    assert_eq!(got, vec![parent, grand, great, c2, c2, c1], "to review first (tree order kept), the approved one last");
    assert_eq!((v.total, v.approved), (6, 1));
    // a page skips and caps the entries, the totals stay
    let page = Store::review_list(&all, parent, 4, 1).unwrap();
    assert_eq!((page.entries.len(), page.entries[0].task, page.entries[0].index, page.total), (1, c2, 1, 6));
    assert!(Store::review_list(&all, 999, 0, 10).is_err());
    assert!(Store::review_list(&all, c3, 0, 10).unwrap().entries.is_empty(), "a task with nothing below and nothing of its own lists nothing");
}

#[test]
fn the_input_guard_refuses_changes_while_a_deliverable_has_no_explanation_and_exempts_the_way_out() {
    let s = repo("guard");
    let o = Actor::Owner;
    let id = add(&s, &o, "old work", None);
    old_deliverable(&s, id, "link|https://example.org/a|-|");
    old_deliverable(&s, id, "link|https://example.org/b|-|");
    // guarded: update, status, describe, add, title, record, edit, approve; each names the deliverable numbers
    let e = s.update(&o, id, "title", "new").unwrap_err();
    assert!(e.contains("deliverable 0, 1 with no explanation"), "{e}");
    assert!(s.set_status(&o, id, Status::Doing, "", NOW).is_err());
    assert!(s.set_description(&o, id, "text", NOW).is_err());
    assert!(s.add_deliverable(&o, id, agent_monitor::deliverable::Kind::Link, "https://example.org/c", NOW).is_err());
    assert!(s.set_deliverable_title(&o, id, 0, "Link: a", NOW).is_err());
    assert!(s.record_deliverable(&o, id, 0, NOW).is_err());
    assert!(s.edit_deliverable(&o, id, 0, "https://example.org/z", NOW).is_err());
    assert!(s.approve(&o, id, 0, NOW).is_err());
    // exempt: log, summary, explain, remove
    s.log(&o, id, "still allowed", NOW).unwrap();
    let six: Vec<String> = ["g", "d", "r", "c", "s", "x"].iter().map(|p| p.to_string()).collect();
    s.set_summary(&o, id, &six, NOW).unwrap();
    explain(&s, id, 0);
    assert!(s.update(&o, id, "title", "new").unwrap_err().contains("deliverable 1 "), "only the unexplained one is named");
    s.remove_deliverable(&o, id, 1, NOW).unwrap();
    s.update(&o, id, "title", "new").unwrap();
    // a program deliverable is explained like any other
    std::fs::write(s.root.join("steps.md"), "1. run it: it prints hello\n").unwrap();
    s.add_explained(&o, id, agent_monitor::deliverable::Kind::Program, "steps.md", NOW).unwrap();
    s.update(&o, id, "title", "newer").unwrap();
}

#[test]
fn a_parent_needs_no_deliverable_of_its_own_when_deliverables_exist_below_it() {
    let s = repo("rollup");
    let o = Actor::Owner;
    let parent = add(&s, &o, "parent", None);
    let child = add(&s, &o, "child", Some(parent));
    let e = s.set_status(&o, parent, Status::Review, "", NOW).unwrap_err();
    assert!(e.contains("of its own or below it"), "nothing anywhere: refused: {e}");
    s.add_explained(&o, child, agent_monitor::deliverable::Kind::Link, "https://example.org/c", NOW).unwrap();
    s.set_status(&o, parent, Status::Review, "", NOW).unwrap(); // none of its own, but one below it
    assert!(s.set_status(&o, parent, Status::Done, "", NOW).unwrap_err().contains("child"), "done still waits for the children");
    s.approve(&o, child, 0, NOW).unwrap();
    s.set_status(&o, child, Status::Done, "", NOW).unwrap();
    s.set_status(&o, parent, Status::Done, "", NOW).unwrap();
    // a parent with deliverables of its own still has them checked
    let p2 = add(&s, &o, "parent two", None);
    let c2 = add(&s, &o, "child two", Some(p2));
    s.add_explained(&o, c2, agent_monitor::deliverable::Kind::Link, "https://example.org/d", NOW).unwrap();
    std::fs::write(s.root.join("own.md"), "x").unwrap();
    s.add_explained(&o, p2, agent_monitor::deliverable::Kind::Document, "own.md", NOW).unwrap();
    std::fs::write(s.root.join("own.md"), "changed").unwrap();
    assert!(s.set_status(&o, p2, Status::Review, "", NOW).unwrap_err().contains("changed since it was recorded"), "its own deliverable is still checked");
}

#[test]
fn a_task_summary_is_six_lines_in_its_own_field_and_describe_keeps_its_meaning() {
    let s = repo("summary");
    let o = Actor::Owner;
    let id = add(&s, &o, "the work", None);
    s.set_description(&o, id, "the brief", NOW).unwrap();
    let six: Vec<String> = ["goal text", "did text", "result text", "caveat text", "surprise text", "decide text"].iter().map(|p| p.to_string()).collect();
    assert!(Store::summary(&s.get(id).unwrap()).is_empty(), "no summary yet");
    s.set_summary(&o, id, &six, NOW).unwrap();
    let t = s.get(id).unwrap();
    assert_eq!(Store::summary(&t), six);
    assert!(t.body.contains("the brief") && !t.body.contains("goal text"), "the summary is not the brief, and writing it leaves the brief alone");
    assert!(s.set_summary(&o, id, &six[..5], NOW).unwrap_err().contains("not 5"));
    let mut bad = six.clone();
    bad[3] = "a|b".into();
    assert!(s.set_summary(&o, id, &bad, NOW).unwrap_err().starts_with("caveat"));
    assert_eq!(Store::summary(&s.get(id).unwrap()), six, "a refused summary changes nothing");
    assert!(s.update(&o, id, "summary", "x").unwrap_err().contains("not changed with update"));
}

#[test]
fn an_agent_can_reopen_a_done_task_with_a_note_but_cannot_close_or_reopen_a_removed_one() {
    let s = repo("agent_reopen");
    let o = Actor::Owner;
    let bot = agent(1); // assigned to another task: it did not make task `done_id`
    let root = add(&s, &o, "root", None);
    let done_id = add(&s, &o, "approved work", Some(root));
    proven(&s, done_id, "a.md");
    s.set_status(&o, done_id, Status::Done, "", NOW).unwrap();
    // without a note: refused by the reopening rule
    let e = s.set_status(&bot, done_id, Status::Doing, "", NOW).unwrap_err();
    assert!(e.contains("reopening needs a note"), "{e}");
    // with a note: allowed, to doing, review and todo
    s.set_status(&bot, done_id, Status::Doing, "owner approved but wants the title shortened", NOW).unwrap();
    assert_eq!(s.get(done_id).unwrap().status(), Ok(Status::Doing));
    assert!(s.get(done_id).unwrap().log_lines().iter().any(|l| l.contains("bot: status done -> doing") && l.contains("shortened")));
    // it cannot close the task again, or reopen a removed one
    assert!(s.set_status(&bot, done_id, Status::Done, "", NOW).is_err(), "done stays the owner's");
    let gone = add(&s, &o, "removed work", Some(root));
    s.set_status(&o, gone, Status::Cancelled, "not needed", NOW).unwrap();
    assert!(s.set_status(&bot, gone, Status::Todo, "again", NOW).is_err());
    // todo is only for reopening: a task that is not done cannot be set to todo by an agent
    assert!(s.set_status(&bot, done_id, Status::Todo, "x", NOW).is_err());
}

#[test]
fn ask_waits_in_the_inbox_the_hook_shows_it_once_to_the_linked_session_and_reply_lands_in_the_log() {
    use agent_monitor::cli::{deliver_inbox, run};
    use agent_monitor::event::{append, Event};
    let s = repo("ask_inbox");
    let o = Actor::Owner;
    let id = add(&s, &o, "the work", None);
    let other = add(&s, &o, "other work", None);
    // a session working on the task (the start event links it by task)
    let start = Event::new(NOW, "h", "claude", "sessA", Some(id), agent_monitor::event::Payload::parse("start", ["/work", "", ""]).unwrap());
    append(&s.root, &start).unwrap();
    let r = |args: &[&str], actor: &Actor| run(args.iter().map(|a| a.to_string()).collect(), &s, actor, NOW);
    assert!(r(&["ask", &id.to_string(), "wrong", "x"], &o).is_err(), "unknown mode refused");
    r(&["ask", &id.to_string(), "ask", "why", "is", "it", "slow?"], &o).unwrap();
    assert!(s.get(id).unwrap().log_lines().iter().any(|l| l.contains("owner asked [ask]: why is it slow?")));
    let hook = |name: &str| format!("{{\"hook_event_name\":\"{name}\",\"session_id\":\"sessA\"}}");
    // events that cannot carry context get nothing, and keep the message
    assert!(deliver_inbox(&s, &hook("Stop"), std::slice::from_ref(&start), None).is_none());
    let out = deliver_inbox(&s, &hook("UserPromptSubmit"), std::slice::from_ref(&start), None).expect("the message is shown");
    assert!(out.contains("hookSpecificOutput") && out.contains("additionalContext") && out.contains("why is it slow?") && out.contains("answer only"), "{out}");
    assert!(deliver_inbox(&s, &hook("UserPromptSubmit"), std::slice::from_ref(&start), None).is_none(), "shown once");
    // a message for another task is not shown to this session
    r(&["ask", &other.to_string(), "act", "do", "it"], &o).unwrap();
    assert!(deliver_inbox(&s, &hook("PostToolUse"), std::slice::from_ref(&start), None).is_none());
    // the agent answers on its own task; the log carries the reply
    r(&["reply", &id.to_string(), "it", "scans", "every", "file"], &agent(id)).unwrap();
    assert!(s.get(id).unwrap().log_lines().iter().any(|l| l.contains("bot: reply: it scans every file")));
    assert!(r(&["reply", &other.to_string(), "no"], &agent(id)).is_err(), "an agent answers only on its own task");
}

#[test]
fn a_message_to_a_chosen_session_goes_to_that_session_whatever_task_it_works_on() {
    use agent_monitor::cli::{deliver_inbox, run};
    use agent_monitor::event::{append, Event};
    let s = repo("ask_session");
    let o = Actor::Owner;
    let (t15, t60) = (add(&s, &o, "fifteen", None), add(&s, &o, "sixty", None));
    let (a, b) = (Event::new(NOW, "h", "claude", "sessA", Some(t15), agent_monitor::event::Payload::parse("start", ["/a", "", ""]).unwrap()), Event::new(NOW, "h", "claude", "sessB", Some(t60), agent_monitor::event::Payload::parse("start", ["/b", "", ""]).unwrap()));
    append(&s.root, &a).unwrap();
    append(&s.root, &b).unwrap();
    let r = |args: &[&str], actor: &Actor| run(args.iter().map(|x| x.to_string()).collect(), &s, actor, NOW);
    // a question about task 15, picked to go to the session that works on task 60
    r(&["ask", &t15.to_string(), "ask", "status?", "--session", "sessB"], &o).unwrap();
    let hook = |sid: &str| format!("{{\"hook_event_name\":\"UserPromptSubmit\",\"session_id\":\"{sid}\"}}");
    assert!(deliver_inbox(&s, &hook("sessA"), std::slice::from_ref(&a), None).is_none(), "the session of task 15 was not picked");
    let out = deliver_inbox(&s, &hook("sessB"), std::slice::from_ref(&b), None).expect("the picked session sees it");
    assert!(out.contains("status?") && out.contains(&format!("about task {t15}")) && out.contains("--session sessB"), "{out}");
    assert!(deliver_inbox(&s, &hook("sessB"), std::slice::from_ref(&b), None).is_none(), "shown once");
    // the text tells the agent to answer as <name>:15, the task the message is about
    r(&["reply", &t15.to_string(), "fine", "--session", "sessB"], &agent(t15)).unwrap();
    assert!(s.get(t15).unwrap().log_lines().iter().any(|l| l.contains("reply (session sessB): fine")));
}

#[test]
fn next_names_one_open_ai_leaf_without_an_open_predecessor_doing_first() {
    use agent_monitor::cli::run;
    let s = repo("next_cmd");
    let o = Actor::Owner;
    let root = add(&s, &o, "root", None);
    let human = s.add(&o, agent_monitor::store::NewTask { title: "a human step", parent: Some(root), who: agent_monitor::task::Who::Human, ..Default::default() }, NOW).unwrap();
    let first = s.add(&o, agent_monitor::store::NewTask { title: "first ai leaf", parent: Some(root), who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap();
    let second = s.add(&o, agent_monitor::store::NewTask { title: "second ai leaf", parent: Some(root), who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap();
    s.update(&o, second, "after", &first.to_string()).unwrap();
    let other = s.add(&o, agent_monitor::store::NewTask { title: "outside", parent: None, who: agent_monitor::task::Who::Ai, ..Default::default() }, NOW).unwrap();
    let r = |args: &[&str]| run(args.iter().map(|x| x.to_string()).collect(), &s, &o, NOW);
    let id_of = |out: &str| out.lines().nth(1).unwrap().to_string();
    let n = id_of(&r(&["next"]).unwrap());
    assert!(n.contains(&format!("\"id\":{first},")) && n.contains("first open leaf"), "{n}: lowest ai leaf with nothing before it; the human leaf {human} and the blocked {second} are skipped");
    s.set_status(&o, other, agent_monitor::status::Status::Doing, "", NOW).unwrap();
    let n = id_of(&r(&["next"]).unwrap());
    assert!(n.contains(&format!("\"id\":{other},")) && n.contains("already doing"), "{n}: a leaf in progress comes first");
    let n = id_of(&r(&["next", "--parent", &root.to_string()]).unwrap());
    assert!(n.contains(&format!("\"id\":{first},")), "{n}: --parent keeps the answer inside that subtree");
    s.set_status(&o, first, agent_monitor::status::Status::Cancelled, "not needed", NOW).unwrap();
    let n = id_of(&r(&["next", "--parent", &root.to_string()]).unwrap());
    assert!(n.contains(&format!("\"id\":{second},")), "{n}: the blocked leaf is free once its predecessor is done");
    s.set_status(&o, second, agent_monitor::status::Status::Cancelled, "not needed", NOW).unwrap();
    assert!(id_of(&r(&["next", "--parent", &root.to_string()]).unwrap()).contains("\"t\":\"none\""));
}

#[test]
fn ask_to_a_session_with_a_socket_is_posted_there_and_otherwise_falls_back_to_the_inbox() {
    use agent_monitor::cli::run;
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    let s = repo("ask_socket");
    let o = Actor::Owner;
    let id = add(&s, &o, "the work", None);
    let r = |args: &[&str]| run(args.iter().map(|x| x.to_string()).collect(), &s, &o, NOW);
    let ids = id.to_string();
    // no socket known: inbox, and it says why
    let out = r(&["ask", &ids, "ask", "hi", "--session", "nosock"]).unwrap();
    assert!(out.contains("queued in the inbox") && out.contains("no socket known"), "{out}");
    // a socket that is listening gets the typed block as one user-message line
    // a socket path must stay under 108 bytes, so it cannot live under a deep checkout path
    let sock_dir = std::env::temp_dir().join(format!("agent-monitor-ask-{}", std::process::id()));
    std::fs::create_dir_all(&sock_dir).unwrap();
    let path = sock_dir.join("s.sock");
    let l = UnixListener::bind(&path).unwrap();
    let t = std::thread::spawn(move || {
        let (mut c, _) = l.accept().unwrap();
        let mut got = String::new();
        c.read_to_string(&mut got).unwrap();
        got
    });
    agent_monitor::inbox::set_socket(&s.root, "sessS", &path.to_string_lossy()).unwrap();
    let out = r(&["ask", &ids, "act", "shorten", "the", "title", "--session", "sessS"]).unwrap();
    assert!(out.contains("through its socket"), "{out}");
    let got = t.join().unwrap();
    let _ = std::fs::remove_dir_all(&sock_dir);
    assert!(got.starts_with("{\"type\":\"user\"") && got.contains(&format!("task {id}: shorten the title")) && got.contains("you may change") && got.contains(&format!(" context {id}")) && !got.contains("token"), "{got}");
    assert!(s.get(id).unwrap().log_lines().iter().any(|l| l.contains("(session sessS, socket): shorten the title")));
    assert_eq!(agent_monitor::inbox::pending(&s.root, &agent_monitor::inbox::session_key("sessS")), 0, "nothing waits in the inbox when the socket took it");
    // the socket cannot be reached (a stale path, not a socket): the message is not lost, it waits in the inbox.
    // A closed listener is not used here: a git child forked by a parallel test can hold its descriptor for a moment.
    let stale = s.root.join("stale.sock");
    std::fs::write(&stale, "x").unwrap();
    agent_monitor::inbox::set_socket(&s.root, "sessS", &stale.to_string_lossy()).unwrap();
    let out = r(&["ask", &ids, "ask", "again", "--session", "sessS"]).unwrap();
    assert!(out.contains("queued in the inbox") && out.contains("socket failed"), "{out}");
    assert_eq!(agent_monitor::inbox::pending(&s.root, &agent_monitor::inbox::session_key("sessS")), 1);
}

#[test]
fn a_hook_without_a_task_is_linked_by_work_then_by_dir_and_an_agent_that_starts_a_task_links_its_folder() {
    use agent_monitor::cli::{hook_task, run};
    let s = repo("hook_link");
    let o = Actor::Owner;
    let a = add(&s, &o, "task a", None);
    let b = add(&s, &o, "task b", None);
    let payload = |cwd: &str| format!("{{\"hook_event_name\":\"Stop\",\"session_id\":\"s1\",\"cwd\":\"{cwd}\"}}");
    assert_eq!(hook_task(&s, &payload("/w/x"), None), None, "nothing links it yet");
    assert_eq!(hook_task(&s, &payload("/w/x"), Some(a)), Some(a), "a named task wins");
    // a task whose dir holds the folder
    s.update(&o, b, "dir", "/w").unwrap();
    assert_eq!(hook_task(&s, &payload("/w/x"), None), Some(b));
    // `work` is explicit and beats the dir
    agent_monitor::inbox::link(&s.root, "/w/x", Some(a)).unwrap();
    assert_eq!(hook_task(&s, &payload("/w/x"), None), Some(a));
    assert_eq!(hook_task(&s, &payload("/w/y"), None), Some(b), "another folder still follows the dir");
    // an agent marking a task doing links the folder the command runs in
    let cwd = std::env::current_dir().unwrap().to_string_lossy().to_string();
    let bot = Actor::Agent { name: "bot".into(), assigned: a };
    run(["status", &a.to_string(), "doing"].map(String::from).to_vec(), &s, &bot, NOW).unwrap();
    assert_eq!(agent_monitor::inbox::linked(&s.root, &cwd), Some(a));
}

#[test]
fn chains_are_records_and_a_task_joins_one() {
    let s = repo("chains");
    let o = Actor::Owner;
    let t = add(&s, &o, "task", None);
    let c = s.add_chain(&o, "LoD 3 repro", None, NOW).unwrap();
    let child = s.add_chain(&o, "Stage 1 to 5", Some(c), NOW).unwrap();
    assert_eq!((c, child), (1, 2));
    assert!(s.add_chain(&o, "orphan", Some(9), NOW).is_err());
    assert!(s.update(&o, t, "chain", "9").is_err());
    s.update(&o, t, "chain", "2").unwrap();
    assert_eq!(s.get(t).unwrap().get("chain"), Some("2"));
    assert_eq!(s.load_chains().unwrap().len(), 2);
}
