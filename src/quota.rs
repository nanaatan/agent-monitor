//! Quota state from the usage feeds: used share against elapsed share over a short and a long
//! window, the projected full time against the reset, and a handoff hint naming the harness with most headroom.
use crate::config::Config;
use crate::json::{parse, J};
use crate::queue::{Item, ACT, WARN};

pub const WARN_PCT: f64 = 80.0;
pub const ACT_PCT: f64 = 95.0;
/// ACT needs the projected full time to come this many minutes before the reset.
pub const DRY_MARGIN_MIN: i64 = 15;
pub const BURN_SHORT_MIN: i64 = 15;
pub const BURN_LONG_MIN: i64 = 60;
/// A burn above one spends the window faster than an even spend.
pub const BURN_ACT_RATE: f64 = 1.0;
/// shortcut: only the five hour window; the weekly window needs its own state.
const WINDOW_MIN: f64 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QState {
    Ok,
    Warn,
    Act,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Quota {
    pub name: String,
    pub used: f64,
    pub burn_short: Option<f64>,
    pub burn_long: Option<f64>,
    /// Minutes by which the projected full time comes before the reset, when it does.
    pub dry_gap: Option<i64>,
    pub state: QState,
}

/// Burn over one window from the samples (minute, used) of the current window: used per minute over an even spend per minute.
/// None when the window holds fewer than two samples a minute apart; unknown is not zero.
fn burn(samples: &[(i64, f64)], now: i64, w: i64) -> Option<(f64, f64)> {
    let inside: Vec<&(i64, f64)> = samples.iter().filter(|s| s.0 >= now - w).collect();
    let (a, b) = (inside.first()?, inside.last()?);
    let span = (b.0 - a.0) as f64;
    (span >= 1.0).then(|| {
        let rate = (b.1 - a.1) / span;
        (rate * WINDOW_MIN / 100.0, rate)
    })
}

/// The state of one harness from its feed lines `{"ts":seconds,"five":{"used":pct,"resets_at":seconds}}`.
pub fn state_of(name: &str, feed: &str, now: i64) -> Option<Quota> {
    let mut rows: Vec<(i64, f64, i64)> = feed
        .lines()
        .filter_map(|l| {
            let j = parse(l).ok()?;
            let five = j.get("five")?;
            match (j.get("ts"), five.get("used"), five.get("resets_at")) {
                (Some(J::Num(t)), Some(J::Num(u)), Some(J::Num(r))) => Some((*t as i64 / 60, *u, *r as i64 / 60)),
                _ => None,
            }
        })
        .filter(|r| r.0 <= now)
        .collect();
    rows.sort_by_key(|r| r.0);
    let last = *rows.last()?;
    let samples: Vec<(i64, f64)> = rows.iter().filter(|r| r.2 == last.2).map(|r| (r.0, r.1)).collect();
    let (short, long) = (burn(&samples, now, BURN_SHORT_MIN), burn(&samples, now, BURN_LONG_MIN));
    let dry_gap = short.filter(|s| s.1 > 0.0).map(|s| last.2 - (now + ((100.0 - last.1) / s.1) as i64)).filter(|g| *g > 0);
    let over = |b: Option<(f64, f64)>| b.is_some_and(|x| x.0 > BURN_ACT_RATE);
    let state = if last.1 >= ACT_PCT || (over(short) && over(long) && dry_gap.is_some_and(|g| g > DRY_MARGIN_MIN)) {
        QState::Act
    } else if last.1 >= WARN_PCT || over(short) || over(long) {
        QState::Warn
    } else {
        QState::Ok
    };
    Some(Quota { name: name.into(), used: last.1, burn_short: short.map(|x| x.0), burn_long: long.map(|x| x.0), dry_gap, state })
}

/// Every configured feed that can be read.
pub fn read(cfg: &Config, now: i64) -> Vec<Quota> {
    cfg.usage.iter().filter_map(|(n, p)| state_of(n, &std::fs::read_to_string(p).ok()?, now)).collect()
}

/// The harness other than `from` with most headroom and not itself at ACT, with its call line from the config.
pub fn handoff(qs: &[Quota], cfg: &Config, from: &str) -> Option<String> {
    let best = qs.iter().filter(|q| q.name != from && q.state != QState::Act).max_by(|a, b| (100.0 - a.used).total_cmp(&(100.0 - b.used)))?;
    let call = cfg.agents.iter().find(|(n, _)| *n == best.name).map(|(_, c)| c.clone()).unwrap_or_else(|| format!("no agent.{} line in the config", best.name));
    Some(format!("hand off to {}: {:.0}% free, call: {call}", best.name, 100.0 - best.used))
}

/// Queue rows for the QUOTA kind: one per harness at WARN or ACT, the action being the handoff hint.
pub fn items(qs: &[Quota], cfg: &Config) -> Vec<Item> {
    qs.iter()
        .filter(|q| q.state != QState::Ok)
        .map(|q| Item {
            kind: "QUOTA",
            sev: if q.state == QState::Act { ACT } else { WARN },
            cost: 2,
            age_min: 0,
            title: format!("{} at {:.0}% of the five hour window", q.name, q.used),
            evidence: format!("{}{}", q.dry_gap.map(|g| format!("projected full {g} min before the reset; ")).unwrap_or_default(), handoff(qs, cfg, &q.name).unwrap_or("no other harness has a usage feed".into())),
            trigger: "quota state WARN or ACT by the burn rule",
            action: "handoff hint",
            task: None,
            session: None,
        })
        .collect()
}

/// The OpenTelemetry GenAI names, in one table: the spec is still in development, so nothing else depends on a name.
/// shortcut: the names are from the spec as read, not checked against a live exporter; there is no receiver yet, only this mapping.
pub const OTLP_NAMES: [(&str, &str); 4] = [
    ("invoke_agent", "turn"),
    ("execute_tool", "tool"),
    ("gen_ai.client.operation.duration", "turn"),
    ("gen_ai.client.token.usage", "turn"),
];

pub fn otlp_kind(name: &str) -> Option<&'static str> {
    OTLP_NAMES.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A feed whose usage rises `per_min` points a minute from `start`, one sample a minute, five hour window ending at 300 minutes.
    fn feed(start: f64, per_min: f64, minutes_run: i64) -> String {
        (0..=minutes_run).map(|m| format!("{{\"ts\":{},\"five\":{{\"used\":{},\"resets_at\":{}}}}}\n", m * 60, start + per_min * m as f64, 300 * 60)).collect()
    }

    #[test]
    fn burn_state_boundaries() {
        // even spend: 100 points over 300 minutes is a third of a point a minute, burn 1.0 exactly, not above
        let even = state_of("a", &feed(10.0, 100.0 / 300.0, 90), 90).unwrap();
        assert_eq!(even.state, QState::Ok, "burn {:?}", even.burn_short);
        // twice the even pace over both windows and projected dry well before the reset: ACT
        let fast = state_of("a", &feed(10.0, 0.8, 90), 90).unwrap();
        assert_eq!((fast.state, fast.dry_gap.is_some_and(|g| g > DRY_MARGIN_MIN)), (QState::Act, true));
        // used at the warn line with no burn: WARN; at the act line: ACT
        assert_eq!(state_of("a", "{\"ts\":0,\"five\":{\"used\":80.0,\"resets_at\":18000}}\n", 0).unwrap().state, QState::Warn);
        assert_eq!(state_of("a", "{\"ts\":0,\"five\":{\"used\":95.0,\"resets_at\":18000}}\n", 0).unwrap().state, QState::Act);
        // burn above one on the short window only is WARN: a late burst after a quiet hour
        let f = feed(10.0, 0.0, 45);
        let burst: String = (46..=60).map(|m| format!("{{\"ts\":{},\"five\":{{\"used\":{},\"resets_at\":18000}}}}\n", m * 60, 10.0 + (m - 45) as f64)).collect();
        let s = state_of("a", &(f + &burst), 60).unwrap();
        assert!(s.burn_short.unwrap() > 1.0 && s.burn_long.unwrap() < s.burn_short.unwrap(), "{s:?}");
        assert_eq!(s.state, QState::Warn);
    }

    #[test]
    fn unknown_is_not_zero_for_burn() {
        // one sample: used is known, burn is not
        let q = state_of("a", "{\"ts\":0,\"five\":{\"used\":10.0,\"resets_at\":18000}}\n", 0).unwrap();
        assert_eq!((q.burn_short, q.burn_long, q.state), (None, None, QState::Ok));
        assert!(state_of("a", "not json\n", 0).is_none());
    }

    #[test]
    fn handoff_names_freer_harness() {
        let cfg = Config::parse("agent.codex = codex exec \"$AGENT_MONITOR_PROMPT\"\nagent.gemini = gemini -p \"$AGENT_MONITOR_PROMPT\"");
        let q = |n: &str, used: f64, state| Quota { name: n.into(), used, burn_short: None, burn_long: None, dry_gap: None, state };
        let qs = vec![q("claude", 96.0, QState::Act), q("codex", 30.0, QState::Ok), q("gemini", 60.0, QState::Ok)];
        let h = handoff(&qs, &cfg, "claude").unwrap();
        assert!(h.contains("hand off to codex: 70% free") && h.contains("codex exec"), "{h}");
        // a harness that is itself at ACT is never the hint, and a missing call line is said so
        let qs = vec![q("claude", 96.0, QState::Act), q("codex", 99.0, QState::Act), q("other", 50.0, QState::Ok)];
        assert!(handoff(&qs, &cfg, "claude").unwrap().contains("hand off to other: 50% free, call: no agent.other line"));
        assert_eq!(handoff(&qs[..2], &cfg, "claude"), None);
        // the queue row carries it
        let rows = items(&qs, &cfg);
        assert_eq!((rows.len(), rows[0].kind, rows[0].sev), (2, "QUOTA", ACT));
        assert!(rows[0].evidence.contains("hand off to other"));
    }

    #[test]
    fn otlp_names_map_in_one_table() {
        assert_eq!(otlp_kind("execute_tool"), Some("tool"));
        assert_eq!(otlp_kind("something.new"), None);
    }
}
