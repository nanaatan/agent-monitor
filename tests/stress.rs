//! at test size: parallel readers and writers on one store, a corrupt event log tail and a killed reader.
//! The full stress size and rate are in scripts/bench-editor.sh; this runs in a few seconds.
use agent_monitor::json;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_agent-monitor");

fn am(store: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(BIN).args(args).env("AGENT_MONITOR_STORE", store).output().unwrap()
}

fn store(name: &str, tasks: u32) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".devenv/state/tmp").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tasks")).unwrap();
    for a in [&["init", "-q", "-b", "main"][..], &["config", "user.name", "t"], &["config", "user.email", "t@t"]] {
        assert!(Command::new("git").current_dir(&dir).args(a).status().unwrap().success());
    }
    for id in 1..=tasks {
        let parent = if id > 10 { (id % 10 + 1).to_string() } else { String::new() };
        let t = format!("---\nid: {id}\ntitle: task {id}\nstatus: todo\npriority: C\ntags: \ndeadline: \nscheduled: \neffort: 1:00\nrepeat: \nparent: {parent}\nafter: \nwho: ai\nby: owner\ncreated: 2026-12-24 10:00\nclosed: \n---\n\n## Log\n");
        std::fs::write(dir.join(format!("tasks/{id:04}.md")), t).unwrap();
    }
    for a in [&["add", "-A"][..], &["commit", "-q", "-m", "seed"]] {
        assert!(Command::new("git").current_dir(&dir).args(a).status().unwrap().success());
    }
    dir
}

/// Every line of a reader's output is one whole JSON object and the first is the hello row.
fn whole(out: &[u8]) -> usize {
    let text = std::str::from_utf8(out).expect("utf8");
    assert!(text.ends_with('\n'), "output ends at a newline");
    let rows: Vec<json::J> = text.lines().map(|l| json::parse(l).unwrap_or_else(|e| panic!("torn row {l:?}: {e}"))).collect();
    assert_eq!(rows[0].get("t").and_then(|t| t.str()), Some("hello"));
    rows.len()
}

#[test]
fn parallel_readers_and_writers_lose_no_row_and_stale_writes_are_refused() {
    let dir = store("stress_parallel", 500);
    let end = Instant::now() + Duration::from_secs(4);
    let (reads, wrote, stale, other, read_failed) = (AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0));
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| {
                while Instant::now() < end {
                    let o = am(&dir, &["rows"]);
                    // a task file is renamed into place, so a read never fails halfway and never prints a torn row
                    if o.status.success() {
                        assert!(whole(&o.stdout) >= 500);
                        reads.fetch_add(1, Relaxed);
                    } else {
                        eprintln!("read failed: {}", String::from_utf8_lossy(&o.stderr).trim());
                        read_failed.fetch_add(1, Relaxed);
                    }
                }
            });
        }
        for w in 0..6u32 {
            let (dir, wrote, stale, other) = (&dir, &wrote, &stale, &other);
            s.spawn(move || {
                let mut n = 0;
                while Instant::now() < end {
                    let hello = am(dir, &["rows"]);
                    let Some(seq) = std::str::from_utf8(&hello.stdout).ok().and_then(|t| t.lines().next()).and_then(|l| json::parse(l).ok()).and_then(|j| j.get("seq").and_then(|s| s.str().map(String::from))) else { continue };
                    n += 1;
                    let o = am(dir, &["do", &(w * 7 + 1).to_string(), "log", &format!("writer {w} note {n}"), "--expect", &seq]);
                    let err = String::from_utf8_lossy(&o.stderr);
                    match (o.status.success(), err.contains("stale")) {
                        (true, _) => wrote.fetch_add(1, Relaxed),
                        (false, true) => stale.fetch_add(1, Relaxed),
                        _ => other.fetch_add(1, Relaxed),
                    };
                }
            });
        }
    });
    let (r, w, st, ot) = (reads.load(Relaxed), wrote.load(Relaxed), stale.load(Relaxed), other.load(Relaxed));
    println!("reads {r}, reads failed {}, writes accepted {w}, refused as stale {st}, failed for another reason {ot}", read_failed.load(Relaxed));
    assert!(r > 0 && w > 0 && st > 0, "all three outcomes happen under contention");
    assert_eq!((ot, read_failed.load(Relaxed)), (0, 0), "no write fails for another reason and no read meets a half-written task file");
    let commits: u32 = String::from_utf8_lossy(&Command::new("git").current_dir(&dir).args(["rev-list", "--count", "HEAD"]).output().unwrap().stdout).trim().parse().unwrap();
    assert_eq!(commits, 1 + w, "every accepted write is exactly one commit, no write is lost or doubled");
    let logged: usize = (0..6u32).map(|w| std::fs::read_to_string(dir.join(format!("tasks/{:04}.md", w * 7 + 1))).unwrap().matches("note").count()).sum();
    assert_eq!(logged as u32, w, "every accepted note is in a task log");
}

#[test]
fn a_reader_that_goes_away_mid_output_is_not_a_panic() {
    let dir = store("stress_pipe", 500);
    // 500 rows are well over a pipe's buffer, so the write fails once the reader is gone
    let mut c = Command::new(BIN).arg("rows").env("AGENT_MONITOR_STORE", &dir).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&o.stderr).contains("panicked"), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_corrupt_event_tail_and_a_killed_reader_leave_the_store_whole() {
    let dir = store("stress_corrupt", 200);
    std::fs::create_dir_all(dir.join("events")).unwrap();
    let good = "2026-12-24 10:00\th\tclaude\ts1\t\tstart\t.\t\t\n";
    std::fs::write(dir.join("events/h.log"), format!("{good}{good}2026-12-24 10:01\th\tcla")).unwrap(); // the last line is cut off
    let o = am(&dir, &["rows"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    whole(&o.stdout);
    let before = am(&dir, &["rows"]).stdout;
    for ms in [0u64, 1, 2, 5, 10] {
        let mut c = Command::new(BIN).arg("rows").env("AGENT_MONITOR_STORE", &dir).stdout(Stdio::piped()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(ms));
        c.kill().unwrap();
        c.wait().unwrap();
    }
    assert_eq!(am(&dir, &["rows"]).stdout, before, "reading changes nothing, so killing a reader changes nothing");
}
