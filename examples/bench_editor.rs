//! Editor API benchmark: `bench_editor gen DIR N` builds a store of N tasks in one commit;
//! `bench_editor run DIR BIN RUNS` runs `BIN rows` RUNS times as fresh processes and prints the latency percentiles.
use std::process::Command;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("gen") => gen(&a[2], a[3].parse().expect("N")),
        Some("run") => run(&a[2], &a[3], a[4].parse().expect("RUNS")),
        _ => eprintln!("usage: bench_editor gen DIR N | run DIR BIN RUNS"),
    }
}

fn git(dir: &str, args: &[&str]) {
    assert!(Command::new("git").current_dir(dir).args(args).status().expect("git").success());
}

fn gen(dir: &str, n: u32) {
    std::fs::create_dir_all(format!("{dir}/tasks")).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    for id in 1..=n {
        let parent = if id % 100 == 1 { String::new() } else { (id - (id - 1) % 100).to_string() };
        let who = if id % 3 == 0 { "human" } else { "ai" };
        let status = ["todo", "doing", "review", "wait", "done"][id as usize % 5];
        let t = format!("---\nid: {id}\ntitle: Task number {id} with a title of a usual length\nstatus: {status}\npriority: C\ntags: stress\ndeadline: \nscheduled: \neffort: 1:00\nrepeat: \nparent: {parent}\nafter: \nwho: {who}\nby: owner\ncreated: 2026-12-24 10:00\nclosed: \n---\n\n## Log\n- [2026-12-24 10:00] owner: made for the stress run\n");
        std::fs::write(format!("{dir}/tasks/{id:04}.md"), t).unwrap();
    }
    git(dir, &["add", "-A"]);
    git(dir, &["-c", "user.name=bench", "-c", "user.email=b@b", "commit", "-q", "-m", "stress store"]);
}

fn run(dir: &str, bin: &str, runs: usize) {
    let mut ms = vec![];
    let mut bytes = 0;
    for _ in 0..runs {
        let t = Instant::now();
        let out = Command::new(bin).arg("rows").env("AGENT_MONITOR_STORE", dir).output().expect("run");
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        bytes = out.stdout.len();
    }
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |p: f64| ms[((ms.len() as f64 * p).ceil() as usize).clamp(1, ms.len()) - 1];
    println!("runs {runs}  bytes {bytes}  p50 {:.1} ms  p99 {:.1} ms  max {:.1} ms", at(0.5), at(0.99), ms[ms.len() - 1]);
}
