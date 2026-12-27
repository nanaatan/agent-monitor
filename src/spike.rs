use crate::event::json_get;

/// Seconds since the epoch of `2026-12-24T12:44:01.123Z`.
fn secs(ts: &str) -> Option<i64> {
    let (d, t) = ts.split_once('T')?;
    let m = crate::util::minutes(&format!("{} {}", d, t.get(..5)?))?;
    Some(m * 60 + t.get(6..8)?.parse::<i64>().ok()?)
}

/// Spike: replay one recorded Claude Code session file and print what it says about waits.
/// The transcript has no permission record, so the best a transcript can give is the time every tool call took.
pub fn replay(text: &str, min_gap: i64) -> String {
    let mut open: Vec<(String, String, i64)> = Vec::new();
    let mut gaps: Vec<(i64, String, String)> = Vec::new();
    let (mut calls, mut notifications, mut hook_perm) = (0, 0, 0);
    for l in text.lines() {
        let Some(ts) = json_get(l, "timestamp").and_then(|t| secs(&t)) else { continue };
        if let Some(i) = l.find("\"type\":\"tool_use\"") {
            let sub = &l[i..];
            if let (Some(id), Some(name)) = (json_get(sub, "id"), json_get(sub, "name")) {
                calls += 1;
                open.push((id, name, ts));
            }
        }
        if let Some(id) = json_get(l, "tool_use_id") {
            if let Some(p) = open.iter().position(|o| o.0 == id) {
                let (_, name, t0) = open.remove(p);
                gaps.push((ts - t0, name, id));
            }
        }
        notifications += l.matches("\"permission_prompt\"").count();
        hook_perm += l.matches("\"permissionDecision\"").count();
    }
    gaps.sort_by_key(|g| std::cmp::Reverse(g.0));
    let long: Vec<&(i64, String, String)> = gaps.iter().filter(|g| g.0 >= min_gap).collect();
    let mut o = format!("spike: {calls} tool calls, {} finished, {} still open\n", gaps.len(), open.len());
    o.push_str(&format!("permission_prompt notifications recorded in the file: {notifications}\n"));
    o.push_str(&format!("hook permission decisions recorded in the file: {hook_perm}\n"));
    o.push_str(&format!("calls that took {min_gap} s or more (a wait cannot be told from a slow tool here): {}\n", long.len()));
    for g in long.iter().take(8) {
        o.push_str(&format!("  {:>5} s  {}\n", g.0, g.1));
    }
    o.push_str(if notifications == 0 {
        "verdict: the transcript does not record permission waits; the queue needs the Notification hook (agent-monitor hook-config)\n"
    } else {
        "verdict: permission waits are recorded in the file\n"
    });
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_finds_gaps_and_says_when_waits_are_not_recorded() {
        let t = "{\"timestamp\":\"2026-12-24T10:00:00.000Z\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"Bash\",\"input\":{}}]}}\n\
                 {\"timestamp\":\"2026-12-24T10:01:10.000Z\",\"message\":{\"content\":[{\"tool_use_id\":\"toolu_1\",\"type\":\"tool_result\"}]}}\n\
                 {\"timestamp\":\"2026-12-24T10:02:00.000Z\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_2\",\"name\":\"Read\",\"input\":{}}]}}\n";
        let r = replay(t, 30);
        assert!(r.contains("2 tool calls, 1 finished, 1 still open") && r.contains("70 s  Bash") && r.contains("does not record permission waits"), "{r}");
        let n = "{\"timestamp\":\"2026-12-24T10:00:00.000Z\",\"notification_type\":\"permission_prompt\"}\n";
        assert!(replay(n, 30).contains("waits are recorded"));
    }
}
