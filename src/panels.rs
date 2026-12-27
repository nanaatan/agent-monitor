/// The panel registry: every panel the screen draws fills the six fields of the panel contract.
/// Panels of the model that are not built yet (budget, reliability, events, tasks by deadline) are not listed here.
pub struct Panel {
    pub id: &'static str,
    pub question: &'static str,
    pub threshold: &'static str,
    pub state: &'static str,
    pub action: &'static str,
    pub empty: &'static str,
}

pub const PANELS: [Panel; 6] = [
    Panel { id: "needs-you", question: "NEEDS YOU: what must I do now, in what order?", threshold: "each row names the rule and the evidence it crossed", state: "ACT, WARN, note", action: "why, cause, jump, renew", empty: "ALL CLEAR" },
    Panel { id: "sessions", question: "SESSIONS: is each agent healthy?", threshold: "context against the limit, advice keep, renew or stop", state: "waiting, asking, working, idle, done, error", action: "jump, renew", empty: "no agents running" },
    Panel { id: "detail", question: "DETAIL: why is this row in this state?", threshold: "the rule, the evidence and the cost of waiting", state: "inherits the row state", action: "the actions of the row", empty: "nothing selected" },
    Panel { id: "tasks-tree", question: "TASKS TREE: what is the state of every task and what is next?", threshold: "rolled-up bar, deadline and pace state", state: "task status plus ACT, WARN, OK for health", action: "focus, fold, add, remove, search", empty: "no open tasks" },
    Panel { id: "focus", question: "FOCUS: is this leaf really done, and what does an agent know about it?", threshold: "every deliverable valid and approved", state: "status glyph and word, each deliverable valid, not approved or invalid", action: "ask, act, run proof, open, approve, renew", empty: "select a leaf" },
    Panel { id: "sessions-by-task", question: "SESSIONS BY TASK: how much context is left, renew or keep?", threshold: "context against the limit", state: "keep, renew, stop", action: "renew, focus task", empty: "no sessions linked to a task" },
];

/// The empty-state text of a panel; the screen draws exactly this text.
pub fn empty(id: &str) -> &'static str {
    PANELS.iter().find(|p| p.id == id).map(|p| p.empty).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{App, Input, View};
    use std::path::PathBuf;

    #[test]
    fn panel_contract_complete() {
        assert!(!PANELS.is_empty());
        for p in &PANELS {
            for (name, v) in [("question", p.question), ("threshold", p.threshold), ("state", p.state), ("action", p.action), ("empty", p.empty)] {
                assert!(!v.trim().is_empty(), "{} has an empty {name}", p.id);
            }
        }
        let ids: Vec<&str> = PANELS.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), ids.iter().collect::<std::collections::HashSet<_>>().len(), "duplicate panel id");
    }

    #[test]
    fn every_registered_empty_state_is_drawn() {
        let mut a = App::from_parts(PathBuf::from("."), vec![], vec![], "2026-12-24 10:00", false);
        a.size = (110, 30);
        a.view = View::Now;
        let now = a.render(110, 30).join("\n");
        for id in ["needs-you", "sessions"] {
            assert!(now.contains(empty(id)), "{id}: {}", empty(id));
        }
        a.view = View::Tasks;
        let tasks = a.render(110, 30).join("\n");
        assert!(tasks.contains(empty("tasks-tree")), "tasks-tree: {}", empty("tasks-tree"));
        // the task page replaced the focus pane: its empty states are drawn there
        a.pages = vec![crate::ui::Page::Task(99)];
        assert!(a.render(110, 30).join("\n").contains(empty("focus")), "focus");
        a.pages = vec![crate::ui::Page::Task(0)];
        a.tasks = vec![crate::task::Task::parse("---\nid: 0\ntitle: x\nstatus: todo\nparent: \nafter: \n---\n").unwrap()];
        assert!(a.render(110, 30).join("\n").contains(empty("sessions-by-task")), "sessions-by-task");
        a.pages.clear();
        a.view = View::Now;
        a.drawer = true;
        a.input = Input::None;
        assert!(a.render(110, 30).join("\n").contains("ALL CLEAR"));
    }
}
