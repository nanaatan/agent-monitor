//! Token SLIs: input and output tokens per accepted deliverable, and the re-query rate. The counts come from the
//! agent's own session log (`<dir>/*/<session>.jsonl`, one `message.usage` per assistant message); the monitor records none.
//! A session belongs to a task through the events that name both. A log older than the agent's clean-up period is gone, so
//! its tokens read as zero and `missing` counts it.
use crate::event::Event;
use crate::json::{parse, J};
use crate::status::Status;
use crate::task::Task;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tokens {
    /// New input: plain input plus what was written to the cache.
    pub input: u64,
    /// Input served from the cache.
    pub cached: u64,
    pub output: u64,
}

impl Tokens {
    fn add(&mut self, o: Tokens) {
        self.input += o.input;
        self.cached += o.cached;
        self.output += o.output;
    }
}

fn num(j: Option<&J>) -> u64 {
    match j {
        Some(J::Num(n)) if *n >= 0.0 => *n as u64,
        _ => 0,
    }
}

/// Tokens of one session log. A message streamed in several lines carries one id: the last line of it counts.
pub fn of_log(text: &str) -> Tokens {
    let mut by: HashMap<String, Tokens> = HashMap::new();
    for (i, l) in text.lines().enumerate() {
        let Ok(j) = parse(l) else { continue };
        let Some(m) = j.get("message") else { continue };
        let Some(u) = m.get("usage") else { continue };
        let id = m.get("id").and_then(|s| s.str()).map(String::from).unwrap_or_else(|| format!("line {i}"));
        by.insert(id, Tokens { input: num(u.get("input_tokens")) + num(u.get("cache_creation_input_tokens")), cached: num(u.get("cache_read_input_tokens")), output: num(u.get("output_tokens")) });
    }
    let mut t = Tokens::default();
    by.into_values().for_each(|x| t.add(x));
    t
}

fn log_of(dir: &Path, session: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|d| d.path().join(format!("{session}.jsonl"))).find(|p| p.is_file())
}

/// Tokens per task, and the sessions whose log could not be found.
pub fn per_task(events: &[Event], dir: &Path) -> (BTreeMap<u32, Tokens>, u32) {
    let pairs: BTreeSet<(u32, &str)> = events.iter().filter_map(|e| e.task.map(|t| (t, e.session.as_str()))).collect();
    let (mut out, mut missing) = (BTreeMap::new(), 0);
    for (task, session) in pairs {
        match log_of(dir, session).and_then(|p| std::fs::read_to_string(p).ok()) {
            Some(text) => out.entry(task).or_insert_with(Tokens::default).add(of_log(&text)),
            None => missing += 1,
        }
    }
    (out, missing)
}

/// A task is accepted when it is done and every deliverable is valid and approved.
fn accepted(t: &Task, root: &Path) -> bool {
    t.get("status") == Some("done") && {
        let ds = crate::store::Store::deliverables(t).unwrap_or_default();
        !ds.is_empty() && ds.iter().all(|d| d.check(root).is_ok() && d.is_approved())
    }
}

/// The report: tokens per task that has any, then per accepted deliverable and the re-query rate.
/// Re-query: of all the times a task went to review, the share sent back to doing.
pub fn report(tasks: &[Task], events: &[Event], dir: &Path, root: &Path) -> String {
    let (per, missing) = per_task(events, dir);
    let mut lines: Vec<String> = per.iter().map(|(id, t)| format!("{id} {}  in {} cached {} out {}", tasks.iter().find(|x| x.id() == *id).map(|x| x.title()).unwrap_or("?"), t.input, t.cached, t.output)).collect();
    let ok: Vec<&Task> = tasks.iter().filter(|t| accepted(t, root)).collect();
    // only accepted tasks that a session is linked to: a task with no linked session has no count, not a count of zero
    let (mut sum, mut n) = (Tokens::default(), 0u64);
    for t in ok.iter().filter_map(|t| per.get(&t.id())) {
        sum.add(*t);
        n += 1;
    }
    lines.push(if n == 0 { format!("per accepted deliverable: none of {} accepted tasks has a linked session", ok.len()) } else { format!("per accepted deliverable ({n} of {} accepted have a linked session): in {} out {}", ok.len(), sum.input / n, sum.output / n) });
    let (mut reviews, mut back) = (0u32, 0u32);
    for t in tasks {
        let tr = crate::health::transitions(t);
        reviews += tr.iter().filter(|x| x.2 == Status::Review).count() as u32;
        back += tr.iter().filter(|x| x.1 == Status::Review && x.2 == Status::Doing).count() as u32;
    }
    lines.push(if reviews == 0 { "re-query rate: no task has been in review".into() } else { format!("re-query rate: {back} of {reviews} reviews sent back ({}%)", back * 100 / reviews) });
    lines.push(format!("sessions with no log found: {missing}"));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streamed_message_counts_once_and_other_lines_are_skipped() {
        let log = "{\"type\":\"user\"}\n\
{\"message\":{\"id\":\"a\",\"usage\":{\"input_tokens\":10,\"cache_creation_input_tokens\":5,\"cache_read_input_tokens\":100,\"output_tokens\":1}}}\n\
{\"message\":{\"id\":\"a\",\"usage\":{\"input_tokens\":10,\"cache_creation_input_tokens\":5,\"cache_read_input_tokens\":100,\"output_tokens\":7}}}\n\
{\"message\":{\"id\":\"b\",\"usage\":{\"input_tokens\":2,\"output_tokens\":3}}}\nnot json\n";
        assert_eq!(of_log(log), Tokens { input: 17, cached: 100, output: 10 });
    }

    #[test]
    fn tokens_follow_the_session_to_its_task_and_a_missing_log_is_counted() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(".devenv/state/tokens-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj")).unwrap();
        std::fs::write(dir.join("proj/s1.jsonl"), "{\"message\":{\"id\":\"a\",\"usage\":{\"input_tokens\":4,\"output_tokens\":6}}}\n").unwrap();
        let turn_event = |s: &str, t| Event::new("2026-12-25 10:00", "h", "claude", s, Some(t), crate::event::Payload::parse("turn", ["", "", ""]).unwrap());
        let (per, missing) = per_task(&[turn_event("s1", 7), turn_event("s1", 7), turn_event("gone", 7)], &dir);
        assert_eq!((per[&7], missing), (Tokens { input: 4, cached: 0, output: 6 }, 1));
    }
}
