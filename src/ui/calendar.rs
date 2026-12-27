//! The schedule page: a calendar the owner reads as an agenda. Top: a Gantt-style timeline, one row per task, one cell per
//! day, today first. Below: the same plan day by day with the hours. Every task has its own colour in both. The dates come from
//! `planner::plan_dates`; the owner only gives deadlines.
use super::pages::{Page, PRow, Section, Target};
use super::*;
use crate::planner::{plan_dates, Slot};
use crate::util::{fmt_minutes, minutes};

/// Twelve colours that stay apart on a dark terminal; the next task reuses them in order.
const PALETTE: [u8; 12] = [39, 208, 41, 170, 220, 75, 203, 149, 141, 215, 80, 176];
const LABEL: usize = 30;
const CELL: usize = 4; // three characters and a gap, so two days never touch
const DAY_NAMES: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]; // day 0 of the epoch is a Thursday

fn tint(i: usize) -> Col {
    Col::Tint(PALETTE[i % PALETTE.len()])
}

/// The origin task's colour: bright white, in no palette slot, so no other task can look like it.
const ORIGIN: Col = Col::Tint(231);

fn day_of(m: i64) -> i64 {
    m.div_euclid(1440)
}

fn day_label(d: i64) -> String {
    let s = fmt_minutes(d * 1440);
    format!("{} {}", DAY_NAMES[d.rem_euclid(7) as usize], &s[5..10])
}

fn fit(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= n { format!("{s:<n$}") } else { format!("{}…", c[..n.saturating_sub(1)].iter().collect::<String>()) }
}

impl App {
    /// One link per planned task, in plan order, so Enter and the page keys open the task of the picked row.
    pub(super) fn schedule_doc(&self) -> Vec<Section> {
        let rows = plan_dates(&self.tasks, &self.now).unwrap_or_default().iter().map(|s| PRow { col: Col::Accent, text: s.id.to_string(), link: Some(Target::Go(Page::Task(s.id))) }).collect();
        vec![Section { title: "Schedule".into(), rows }]
    }

    /// The task whose page the Schedule was opened from: the page just below it on the stack.
    pub(super) fn schedule_origin(&self) -> Option<u32> {
        match self.pages.as_slice() {
            [.., Page::Task(id), Page::Schedule] => Some(*id),
            _ => None,
        }
    }

    /// The page lines after the crumb row, and where the task rows are on the screen for clicks.
    pub(super) fn schedule_compose(&self, w: usize, h: usize) -> (Vec<String>, Vec<(usize, usize, usize)>) {
        let title = vec![bold(Col::Accent, " Schedule"), seg(Col::Dim, "  planned by Claude from your deadlines · ▒ effort guessed · ⚑ deadline, red when missed")];
        let slots: Vec<Slot> = match plan_dates(&self.tasks, &self.now) {
            Ok(s) => s,
            Err(e) => return (vec![self.line(title, w, false), self.line(vec![seg(Col::Bad, format!(" the plan is refused: {e}"))], w, false)], vec![]),
        };
        let mut out = vec![self.line(title, w, false)];
        if slots.is_empty() {
            out.push(self.line(vec![seg(Col::Dim, " no open leaf to plan")], w, false));
            return (out, vec![]);
        }
        let now_m = minutes(&self.now).unwrap_or(0);
        let today = day_of(now_m);
        let origin = self.schedule_origin().and_then(|id| slots.iter().position(|s| s.id == id));
        let colour = |i: usize| if Some(i) == origin { ORIGIN } else { tint(i) };
        let guessed = slots.iter().filter(|s| s.guess).count();
        if guessed > 0 {
            out.push(self.line(vec![seg(Col::Warn, format!(" {guessed} of {} bars are guesses: those tasks have no effort set", slots.len()))], w, false));
        }
        if let Some(s) = origin.map(|i| &slots[i]) {
            let title = tree::find(&self.tasks, s.id).map(|t| t.title().to_string()).unwrap_or_default();
            let deadline = s.deadline.map_or("none".to_string(), |d| fmt_minutes(d)[..16].to_string());
            out.push(self.line(vec![bold(ORIGIN, format!(" ★ {} {}", s.id, fit(&title, 40))), seg(Col::Primary, format!("  starts {} · ends {} · deadline {deadline}{}", &fmt_minutes(s.start)[..16], &fmt_minutes(s.end)[..16], if s.guess { " · effort guessed" } else { "" }))], w, false));
        }
        let days = (w.saturating_sub(LABEL + 4) / CELL).clamp(1, 21);
        let sel = self.psel.min(slots.len() - 1);
        let mut hits: Vec<(usize, usize, usize)> = vec![];
        let title_of = |id: u32| tree::find(&self.tasks, id).map(|t| t.title().to_string()).unwrap_or_default();
        let row = |out: &Vec<String>| out.len() + 2; // out holds the lines after the crumb: screen row = index + crumb + one-based
        // the day header: weekday and day of the month, today bold
        let (mut names, mut nums) = (vec![seg(Col::Dim, " ".repeat(LABEL + 2))], vec![seg(Col::Dim, " ".repeat(LABEL + 2))]);
        for d in 0..days as i64 {
            let day = today + d;
            let (n, m) = (DAY_NAMES[day.rem_euclid(7) as usize], &fmt_minutes(day * 1440)[8..10]);
            let now = d == 0;
            names.push(if now { bold(Col::Primary, format!("{n} ")) } else { seg(Col::Dim, format!("{n} ")) });
            nums.push(if now { bold(Col::Primary, format!("{m}  ")) } else { seg(Col::Dim, format!("{m}  ")) });
        }
        out.push(self.line(names, w, false));
        out.push(self.line(nums, w, false));
        // the timeline: a window of rows that keeps the picked task in view
        let room = h.saturating_sub(6);
        let gantt = (room * 3 / 5).clamp(3, slots.len().max(3)).min(slots.len());
        let top = sel.saturating_sub(gantt / 2).min(slots.len() - gantt);
        for (i, s) in slots.iter().enumerate().skip(top).take(gantt) {
            let col = colour(i);
            let mark = if Some(i) == origin { "★ " } else if i == sel { "▸ " } else { "  " };
            let mut segs = vec![if i == sel || Some(i) == origin { bold(col, format!("{mark}{}", fit(&format!("{:<4}{}", s.id, title_of(s.id)), LABEL))) } else { seg(col, format!("{mark}{}", fit(&format!("{:<4}{}", s.id, title_of(s.id)), LABEL))) }, seg(Col::Primary, " ")];
            let (first, last) = (day_of(s.start), day_of((s.end - 1).max(s.start)));
            for d in 0..days as i64 {
                let day = today + d;
                let flag = s.deadline.map(day_of) == Some(day);
                let bar = if s.guess { '▒' } else { '█' };
                let cell: String = if first <= day && day <= last { if flag { format!("{bar}{bar}⚑ ") } else { format!("{} ", bar.to_string().repeat(3)) } } else if flag { " ⚑  ".into() } else if d == 0 { " ·  ".into() } else { "    ".into() };
                let c = if flag && s.late { Col::Bad } else if first <= day && day <= last { col } else if flag { Col::Dim } else { Col::Dim };
                segs.push(seg(c, cell));
            }
            if first > today + days as i64 - 1 {
                segs.push(seg(Col::Dim, format!("→ {}", day_label(first))));
            }
            hits.push((row(&out), 0, i));
            out.push(self.line(segs, w, false));
        }
        if slots.len() > gantt {
            out.push(self.line(vec![seg(Col::Dim, format!(" rows {}–{} of {}: j and k move through the tasks", top + 1, top + gantt, slots.len()))], w, false));
        }
        // the agenda: the same plan day by day, with the hours
        out.push(self.line(vec![bold(Col::Accent, " AGENDA"), seg(Col::Dim, "  day by day, same colours")], w, false));
        let end_row = h.saturating_sub(1);
        // every agenda line first, then a window of them that keeps the picked task in view, like the timeline above
        let mut agenda: Vec<(Vec<Seg>, Option<usize>)> = vec![];
        for d in 0..14 {
            let day = today + d;
            let todays: Vec<(usize, &Slot)> = slots.iter().enumerate().filter(|(_, s)| day_of(s.start) <= day && day_of((s.end - 1).max(s.start)) >= day).collect();
            if todays.is_empty() {
                continue;
            }
            agenda.push((vec![bold(Col::Primary, format!(" {}{}", day_label(day), if d == 0 { "  today" } else { "" }))], None));
            for (i, s) in todays {
                let (a, b) = (s.start.max(day * 1440), s.end.min((day + 1) * 1440));
                let t = |m: i64| fmt_minutes(m.max(day * 1440))[11..16].to_string();
                let line = format!("   {}–{}  {:<4}{}{}", t(a), if b >= (day + 1) * 1440 { "24:00".to_string() } else { t(b) }, s.id, title_of(s.id), if s.guess { "  (effort guessed)" } else { "" });
                let mark = if Some(i) == origin { "★" } else { "▸" };
                agenda.push((vec![if i == sel || Some(i) == origin { bold(colour(i), format!("{mark}{line}")) } else { seg(colour(i), format!(" {line}")) }], Some(i)));
            }
        }
        let room = (end_row + 1).saturating_sub(out.len() + 2);
        let shown = if agenda.len() > room { room.saturating_sub(1) } else { agenda.len() };
        let at = agenda.iter().position(|a| a.1 == Some(sel)).unwrap_or(0);
        let from = at.saturating_sub(shown / 2).min(agenda.len().saturating_sub(shown));
        let total = agenda.len();
        for (segs, hit) in agenda.into_iter().skip(from).take(shown) {
            if let Some(i) = hit {
                hits.push((row(&out), 0, i));
            }
            out.push(self.line(segs, w, false));
        }
        if total > shown {
            out.push(self.line(vec![seg(Col::Dim, format!(" agenda lines {}–{} of {}: j and k move the window", from + 1, from + shown, total))], w, false));
        }
        (out, hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, who: &str, effort: &str, after: &str, deadline: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: Task number {id}\nstatus: todo\npriority: C\ntags: \ndeadline: {deadline}\nscheduled: \neffort: {effort}\nrepeat: \nparent: \nafter: {after}\nwho: {who}\nby: owner\ncreated: 2026-12-25 10:00\nclosed: \n---\n")).unwrap()
    }

    fn app() -> App {
        let tasks = vec![task(1, "human", "4:00", "", ""), task(2, "ai", "6:00", "1", ""), task(3, "human", "", "2", "2026-12-27"), task(4, "human", "30:00", "", "2026-12-26")];
        let mut a = App::from_parts(PathBuf::from("/nonexistent"), tasks, vec![], "2026-12-25 10:00", true);
        a.size = (120, 40);
        a.pages = vec![Page::Schedule];
        a
    }

    #[test]
    fn the_schedule_is_a_timeline_of_days_with_an_agenda_and_a_colour_per_task() {
        let a = app();
        let page = a.page_view(120, 38);
        let text = page.join("\n");
        assert!(text.contains("Fri") && text.contains("Sat") && text.contains("AGENDA") && text.contains("today"), "{text}");
        assert!(text.contains('█') && text.contains('▒') && text.contains('⚑'), "bars, a guessed effort and a deadline flag: {text}");
        let colours: std::collections::HashSet<&str> = ["38;5;39m", "38;5;208m", "38;5;41m", "38;5;170m"].into_iter().filter(|c| text.contains(c)).collect();
        assert_eq!(colours.len(), 4, "four tasks, four colours: {text}");
    }

    #[test]
    fn the_agenda_follows_the_picked_task_and_says_how_much_is_hidden() {
        let mut a = app();
        let small = a.page_view(120, 14).join("\n");
        assert!(small.contains("agenda lines") && small.contains("j and k move the window"), "a short screen cuts the agenda with a line that says so: {small}");
        a.psel = 3;
        let last = a.page_view(120, 14).join("\n");
        assert!(last.contains("▸") && last.contains("Task number 4"), "the picked task's agenda line is in the window: {last}");
    }

    #[test]
    fn opened_from_a_task_the_schedule_starts_on_it_in_a_colour_no_other_task_has() {
        let mut a = app();
        assert!(!a.page_view(120, 38).join("\n").contains('★'), "no origin task when opened from nowhere");
        a.pages = vec![Page::Task(3)];
        a.open_page(Page::Schedule);
        let want = plan_dates(&a.tasks, &a.now).unwrap().iter().position(|s| s.id == 3).unwrap();
        assert_eq!(a.psel, want, "the pick starts on the task it came from");
        let text = a.page_view(120, 38).join("\n");
        assert!(text.contains("★ 3") && text.contains("starts 2026-12-") && text.contains("deadline 2026-12-27") && text.contains("effort guessed"), "{text}");
        assert!(text.contains("1 of 4 bars are guesses"), "{text}");
        assert!(text.matches("38;5;231m").count() >= 2, "bright white marks the origin in the timeline and the agenda: {text}");
        assert!(!PALETTE.contains(&231), "no other task can take that colour");
    }

    #[test]
    fn a_click_on_a_row_picks_it_and_a_second_click_opens_the_task() {
        let mut a = app();
        let hits = a.page_compose(120, 38).1;
        let (row, _, idx) = hits[2];
        a.page_click(10, row);
        assert_eq!(a.psel, idx);
        a.page_click(10, row);
        assert!(matches!(a.pages.last(), Some(Page::Task(_))), "{:?}", a.pages);
    }
}
