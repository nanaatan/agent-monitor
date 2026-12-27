//! A screen with a hundred review tasks that each carry a code deliverable must stay quick: the deliverable checks used to run
//! `git rev-parse` once per deliverable on every reload and redraw (about 90 ms a frame).
use agent_monitor::git::run_git;
use agent_monitor::store::{Actor, Store};
use agent_monitor::ui::App;
use std::path::Path;
use std::time::Instant;

#[test]
fn reload_and_redraw_stay_fast_with_many_code_deliverables() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("perf_deliverables");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    run_git(&dir, &["init", "-q", "-b", "main"]).unwrap();
    let s = Store::open(&dir);
    let o = Actor::Owner;
    let first = s.add(&o, agent_monitor::store::NewTask { title: "root", parent: None, who: agent_monitor::task::Who::Ai, ..Default::default() }, "2026-12-25 10:00").unwrap();
    let commit = run_git(&dir, &["rev-parse", "HEAD"]).unwrap();
    for i in 0..100 {
        let id = s.add(&o, agent_monitor::store::NewTask { title: &format!("task {i}"), parent: Some(first), who: agent_monitor::task::Who::Ai, ..Default::default() }, "2026-12-25 10:00").unwrap();
        s.add_explained(&o, id, agent_monitor::deliverable::Kind::Code, &format!("{}@{}", dir.display(), commit.trim()), "2026-12-25 10:00").unwrap();
        s.record_deliverable(&o, id, 0, "2026-12-25 10:00").unwrap();
        s.set_status(&o, id, agent_monitor::status::Status::Review, "", "2026-12-25 10:00").unwrap();
    }
    let mut a = App::load(dir.clone(), false).unwrap();
    a.size = (200, 50);
    a.reload();
    a.render(200, 50); // warm the checks once
    let t = Instant::now();
    for _ in 0..10 {
        a.reload();
    }
    let reload = t.elapsed().as_millis() / 10;
    let t = Instant::now();
    for _ in 0..10 {
        a.render(200, 50);
    }
    let render = t.elapsed().as_millis() / 10;
    println!("100 review tasks with code deliverables: reload {reload} ms, redraw {render} ms (debug build)");
    assert!(reload < 60 && render < 30, "reload {reload} ms, redraw {render} ms");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The trial: read the task files in parallel threads against the one-thread `load_all`, on many files.
/// `cargo test --test perf read_trial -- --ignored --nocapture`
#[test]
#[ignore]
fn read_trial() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("read_trial");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tasks")).unwrap();
    for i in 1..=20000u32 {
        let body = format!("---\nid: {i}\ntitle: task {i}\nstatus: todo\npriority: C\ntags: a,b\ndeadline: \nscheduled: \neffort: \nrepeat: \nparent: \nafter: \nwho: ai\nby: owner\ncreated: 2026-12-25 10:00\nclosed: \n---\n\n## Log\n- [2026-12-25 10:00] owner: made\n");
        std::fs::write(dir.join(format!("tasks/{i:04}.md")), body).unwrap();
    }
    let s = Store::open(&dir);
    let best = |f: &dyn Fn() -> usize| (0..5).map(|_| { let t = Instant::now(); assert_eq!(f(), 20000); t.elapsed().as_millis() }).min().unwrap();
    let one = best(&|| s.load_all().unwrap().len());
    let paths: Vec<_> = std::fs::read_dir(dir.join("tasks")).unwrap().flatten().map(|e| e.path()).collect();
    for threads in [2, 4, 8] {
        let many = best(&|| {
            let chunk = paths.len().div_ceil(threads);
            std::thread::scope(|sc| {
                let hs: Vec<_> = paths.chunks(chunk).map(|c| sc.spawn(move || c.iter().map(|p| agent_monitor::task::Task::parse(&std::fs::read_to_string(p).unwrap()).unwrap()).collect::<Vec<_>>())).collect();
                hs.into_iter().map(|h| h.join().unwrap().len()).sum()
            })
        });
        println!("20000 task files: one thread {one} ms, {threads} threads {many} ms");
    }
}
