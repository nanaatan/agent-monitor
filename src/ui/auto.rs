//! Arming a chain and running it: the arm and disarm key presses are logged, and an armed chain launches one fresh session
//! per leaf through the same launch as the owner's key, with the detail "armed chain N" so every launch traces to its arming.
use super::*;
use crate::chain;

impl App {
    /// The owner's key press on a chain: one arm event on or off, written to the log and shown at once.
    pub(super) fn set_armed(&mut self, root: u32, on: bool) {
        let e = Event::new(&self.now, &event::hostname(), "agentmon", "owner", Some(root), event::Payload::Arm { arm: if on { event::Arm::On } else { event::Arm::Off } });
        match event::append(&self.root, &e) {
            Ok(()) => {
                self.events.push(e);
                self.derive();
                self.flash(true, if on { format!("chain {root} armed: it runs ai leaves one by one and stops at the first human leaf") } else { format!("chain {root} disarmed: no new session will start; a running one is left alone") });
            }
            Err(er) => self.flash(false, format!("could not record the key press: {er}")),
        }
    }

    /// Arming on a narrow screen shows its plan and waits for y; elsewhere it arms at once.
    pub(crate) fn arm_request(&mut self, root: u32) {
        if class(self.size.0, self.size.1) == Class::Narrow {
            self.input = Input::Plan { id: root, text: format!("arm chain {root}: fresh sessions start one leaf at a time, at most {} leaves, stopping at the first human leaf  (y/n)", chain::MAX_LEAVES), arm: true };
        } else {
            self.set_armed(root, true);
        }
    }

    pub(crate) fn disarm(&mut self, root: u32) {
        self.set_armed(root, false);
    }

    /// Called on every tick: when nothing is running, launch the next leaf of an armed chain, if the rules allow it.
    pub(super) fn chain_step(&mut self) {
        if self.running() || self.chain_busy {
            return;
        }
        let alert = self.items.iter().any(|i| i.sev == ACT);
        for root in chain::armed(&self.events) {
            if let Ok(leaf) = chain::next(&self.tasks, &self.events, root, alert) {
                self.chain_busy = true;
                self.launch_by = format!("armed chain {root}");
                self.launch(leaf, Mode::Act, "");
                self.launch_by = "owner key".into();
                self.chain_busy = false;
                return;
            }
        }
    }

    /// The critical path at risk queue kind: a critical leaf that is waiting, in review or blocked while the leaves after it have no slack.
    pub(super) fn add_critical_items(&mut self) {
        let Ok(nodes) = crate::schedule::plan(&self.tasks, &self.now) else { return };
        for n in nodes.iter().filter(|n| n.critical) {
            let Some(t) = tree::find(&self.tasks, n.id) else { continue };
            let st = t.status().unwrap_or(Status::Todo);
            let blocked = !tree::blockers(&self.tasks, t).is_empty();
            if !(blocked || matches!(st, Status::Wait | Status::Review)) {
                continue;
            }
            let holds = nodes.iter().filter(|m| m.preds.contains(&n.id)).count();
            self.items.push(crate::queue::Item {
                kind: "CRITICAL",
                sev: crate::queue::WARN,
                cost: 2,
                age_min: 0,
                title: t.title().to_string(),
                evidence: format!("critical leaf is {} with slack {:.1} h and {holds} leaves after it", if blocked { "blocked" } else { st.as_str() }, n.slack.unwrap_or(0.0)),
                trigger: "a critical leaf is waiting, blocked or in review",
                action: "unblock or review it first",
                task: Some(n.id),
                session: None,
            });
        }
        self.add_slack_burn(&nodes);
        self.add_unplanned_impact();
        self.items.sort_by(|a, b| b.sev.cmp(&a.sev).then(a.cost.cmp(&b.cost)).then(b.age_min.cmp(&a.age_min)));
    }

    /// The schedule error budget: the smallest slack is sampled, and a row says when it is spent too fast or is negative.
    fn add_slack_burn(&mut self, nodes: &[crate::schedule::Node]) {
        let Some(min) = nodes.iter().filter_map(|n| n.slack).reduce(f64::min) else { return };
        let now = crate::util::minutes(&self.now).unwrap_or(0);
        crate::schedule::sample_slack(&self.root, now, min);
        let horizon = nodes.iter().filter_map(|n| n.lf).reduce(f64::max).unwrap_or(0.0);
        let burn = crate::schedule::slack_burn(&crate::schedule::slack_samples(&self.root), horizon, now);
        let Some(sev) = crate::schedule::burn_severity(Some(min), burn.as_ref()) else { return };
        self.items.push(crate::queue::Item {
            kind: "CRITICAL",
            sev,
            cost: 2,
            age_min: 0,
            title: "the schedule is spending its spare time".into(),
            evidence: match &burn {
                Some(b) => format!("smallest slack {min:.1} h, {:.1} h lost over the window, {:.1} times the even rate", b.lost_h, b.multiple),
                None => format!("smallest slack {min:.1} h"),
            },
            trigger: "negative slack, or slack lost at the burn multiple",
            action: "move a deadline, cut scope or absorb it",
            task: None,
            session: None,
        });
    }

    /// An unplanned task shows what it adds, which leaves lose slack and which become critical, before the owner decides.
    fn add_unplanned_impact(&mut self) {
        for t in self.tasks.iter().filter(|t| t.tags().contains(&"unplanned") && !matches!(t.status().map(|s| s.as_str()), Ok("done") | Ok("cancelled"))) {
            let Ok(i) = crate::schedule::unplanned_impact(&self.tasks, t.id(), &self.now) else { continue };
            let list = |v: &[u32]| if v.is_empty() { "none".to_string() } else { v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ") };
            let text = format!("adds {:.1} h; slack drops on {}; new critical {}", i.effort_h, list(&i.slack_dropped), list(&i.new_critical));
            match self.items.iter_mut().find(|x| x.task == Some(t.id()) && x.kind == "PROPOSED") {
                Some(row) => row.evidence = format!("{}; {text}", row.evidence),
                None => self.items.push(crate::queue::Item { kind: "PROPOSED", sev: crate::queue::INFO, cost: 1, age_min: 0, title: t.title().to_string(), evidence: text, trigger: "an unplanned task entered the plan", action: "absorb, move a deadline or remove", task: Some(t.id()), session: None }),
            }
        }
    }

    /// The plain state of a chain for its page: armed or not, what ran, and why it stopped or what runs next.
    pub(super) fn chain_state(&self, root: u32) -> Vec<String> {
        let armed = chain::armed(&self.events).contains(&root);
        let tried = chain::launched(&self.events, root);
        let alert = self.items.iter().any(|i| i.sev == ACT);
        let verdict = match chain::next(&self.tasks, &self.events, root, alert) {
            Ok(id) => format!("next leaf: {id}"),
            Err(why) => why,
        };
        vec![
            if armed { "ARMED".to_string() } else { "not armed".to_string() },
            format!("{} of {} leaves launched in this run", tried.len(), chain::MAX_LEAVES),
            verdict,
        ]
    }
}
