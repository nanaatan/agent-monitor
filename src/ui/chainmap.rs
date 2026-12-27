//! The chain page: the chain of a task is its children drawn as a DAG of boxes and arrows, left is what the right
//! depends on. The arrows are the `after` links between the children. A child that has children of its own is one box with its done count;
//! Enter on it opens its own chain. Nothing to create or name: the parent tree is the chain and the parent's title is its name.
use super::pages::{Page, PRow, Section, Target};
use super::*;
use crate::dag;
use std::collections::{HashMap, HashSet};

/// More boxes than this and the chain page switches to compact boxes, a minimap and the loose list.
const BIG: usize = 20;
const LOOSE_COLS: usize = 3;

/// One colour per status, so a chain reads as finished against unfinished work at a glance.
fn status_col(s: Status) -> Col {
    match s {
        Status::Todo => Col::Primary,
        Status::Next => Col::Accent,
        Status::Doing => Col::Active,
        Status::Handover => Col::Tint(208),
        Status::Review => Col::Review,
        Status::Wait => Col::Warn,
        Status::Done => Col::Ok,
        Status::Cancelled => Col::Dim,
    }
}

impl App {
    /// The boxes of the chain of task `cid`: its children, by id.
    fn chain_children(&self, cid: u32) -> Vec<&Task> {
        let mut v = tree::children(&self.tasks, cid);
        v.sort_by_key(|t| t.id());
        v
    }

    /// The page a box opens: its own chain when it has children, else the task.
    pub(super) fn box_target(&self, id: u32) -> Page {
        if tree::children(&self.tasks, id).is_empty() { Page::Task(id) } else { Page::ChainMap(id) }
    }

    /// The status of every box of the page is the task's own stored status, the same one the task tree and `show` print, parent or leaf
    ///. A parent's done is the owner's act, never derived from its children.
    fn chain_status(&self, cid: u32) -> HashMap<u32, Status> {
        self.chain_children(cid).iter().map(|t| (t.id(), t.status().unwrap_or(Status::Todo))).collect()
    }

    /// The drawn chain and the box of every node, boxes ordered left to right then top to bottom; `focus` gets the double border.
    #[cfg(test)]
    pub(super) fn chain_layout(&self, cid: u32, focus: Option<u32>) -> (Vec<String>, Vec<dag::Rect>) {
        let (lines, rects, _, _) = self.chain_parts(cid, focus);
        (lines, rects)
    }

    /// The arrows of the chain of `cid`: (from box, to box) for every `after` link between two of its boxes, a link to or from a task
    /// inside a box counting for that box.
    fn chain_edges(&self, cid: u32) -> Vec<(u32, u32)> {
        let ids: HashSet<u32> = self.chain_children(cid).iter().map(|t| t.id()).collect();
        let box_of = |t: &Task| -> Option<u32> {
            if ids.contains(&t.id()) {
                return Some(t.id());
            }
            tree::ancestors(&self.tasks, t.id()).iter().map(|a| a.id()).find(|a| ids.contains(a))
        };
        let by_id: HashMap<u32, &Task> = self.tasks.iter().map(|t| (t.id(), t)).collect();
        let mut edges: Vec<(u32, u32)> = vec![];
        for t in &self.tasks {
            let Some(dst) = box_of(t) else { continue };
            for p in t.after() {
                let Some(src) = by_id.get(&p).and_then(|pt| box_of(pt)) else { continue };
                if src != dst && !edges.contains(&(src, dst)) {
                    edges.push((src, dst));
                }
            }
        }
        edges
    }

    /// The drawing, its boxes, the tasks left out of it, and whether the chain is big. Past `BIG` boxes the tasks with no `after` link at
    /// all are not drawn (they would stack in one tall column): they come back as the loose list, and the boxes that are drawn are compact.
    fn chain_parts(&self, cid: u32, focus: Option<u32>) -> (Vec<String>, Vec<dag::Rect>, Vec<u32>, bool) {
        let kids = self.chain_children(cid);
        let big = kids.len() > BIG;
        let status = |s: Option<Status>| s.map(|s| s.display()).unwrap_or("?");
        let nodes_for = |focus: Option<u32>, keep: &dyn Fn(u32) -> bool| -> Vec<dag::DagNode> {
            kids.iter()
                .filter(|t| keep(t.id()))
                .map(|t| {
                    let (done, total) = tree::progress(&self.tasks, t.id());
                    let sub = if total > 1 || !tree::children(&self.tasks, t.id()).is_empty() { format!("{done}/{total} done") } else { status(t.status().ok()).to_string() };
                    dag::DagNode { id: t.id(), label: t.title().to_string(), sub, mark: Some(t.id()) == focus, critical: false, compact: big }
                })
                .collect()
        };
        let edges = self.chain_edges(cid);
        let linked: HashSet<u32> = edges.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let loose: Vec<u32> = kids.iter().map(|t| t.id()).filter(|id| !linked.contains(id)).collect();
        let (lines, mut rects) = dag::layout(&nodes_for(focus, &|id| linked.contains(&id)), &edges, 100_000);
        rects.sort_by_key(|r| (r.x, r.y));
        (lines, rects, loose, big)
    }

    /// The task ids in the order of the focus index: the drawn boxes left to right, then the loose list.
    pub(super) fn chain_order(&self, cid: u32) -> Vec<u32> {
        let (_, rects, loose, _) = self.chain_parts(cid, None);
        rects.iter().map(|r| r.id).chain(loose).collect()
    }

    /// The chain page as plain text for `mon chain show ID`: the boxes left to right with what each follows, then the loose tasks.
    pub fn chain_text(&self, cid: u32) -> Result<String, String> {
        let parent = tree::find(&self.tasks, cid).ok_or(format!("no task {cid}"))?;
        let (_, rects, loose, _) = self.chain_parts(cid, None);
        let status = self.chain_status(cid);
        let (done, total) = tree::progress(&self.tasks, cid);
        let row = |id: u32, with_after: bool| {
            let Some(t) = tree::find(&self.tasks, id) else { return String::new() };
            let st = status.get(&id).map_or("?", |s| s.display());
            let after = if with_after { format!("  after: {}", if t.after().is_empty() { "-".to_string() } else { t.after().iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",") }) } else { String::new() };
            let kids = if tree::children(&self.tasks, id).is_empty() { String::new() } else { "  [has subtasks: mon chain show it]".to_string() };
            format!("{id:>4} {st:<9} {}{after}{kids}", t.title())
        };
        let mut out = vec![format!("chain of {cid} {}: {done} of {total} done, {} subtasks", parent.title(), rects.len() + loose.len())];
        out.push(format!("LINKED ({}), left to right:", rects.len()));
        out.extend(rects.iter().map(|r| row(r.id, true)));
        out.push(format!("NOT LINKED YET ({}):", loose.len()));
        out.extend(loose.iter().map(|id| row(*id, false)));
        Ok(out.join("\n"))
    }

    /// The chain list: every top-level task that has children, with how much of it is done; Enter opens its chain.
    pub(super) fn chain_index_doc(&self) -> Vec<Section> {
        let mut roots: Vec<&Task> = self.tasks.iter().filter(|t| tree::ancestors(&self.tasks, t.id()).is_empty() && !tree::children(&self.tasks, t.id()).is_empty()).collect();
        roots.sort_by_key(|t| t.id());
        let rows: Vec<PRow> = roots
            .iter()
            .map(|t| {
                let (done, total) = tree::progress(&self.tasks, t.id());
                PRow { col: Col::Accent, text: format!("{:<4} {}  {done}/{total} done", t.id(), t.title()), link: Some(Target::Go(Page::ChainMap(t.id()))) }
            })
            .collect();
        vec![Section { title: "CHAINS: A TASK AND ITS SUBTASKS, OPEN ONE TO SEE HOW THEY CONNECT".into(), rows: if rows.is_empty() { vec![PRow { col: Col::Dim, text: "no task has subtasks yet".into(), link: None }] } else { rows } }]
    }

    /// One link per box, in focus order, so Enter and the shared page keys work; the page itself is drawn by `chain_compose`.
    pub(super) fn chain_map_doc(&self, cid: u32) -> Vec<Section> {
        let rows = self.chain_order(cid).into_iter().map(|id| PRow { col: Col::Accent, text: format!("{id}"), link: Some(Target::Go(self.box_target(id))) }).collect();
        vec![Section { title: tree::find(&self.tasks, cid).map(|t| t.title().to_string()).unwrap_or_default(), rows }]
    }

    /// How far the drawing is shifted: (columns, rows). The view stays where it was and only slides when the focused box comes within a
    /// few cells of an edge, so a held arrow moves the focus along the screen instead of re-centring the whole drawing at every key.
    fn chain_follow(&self, rects: &[dag::Rect], focus: Option<usize>, w: usize, rows: usize) -> (usize, usize) {
        let (tw, th) = (rects.iter().map(|r| r.x + r.w).max().unwrap_or(0) + 2, rects.iter().map(|r| r.y + r.h).max().unwrap_or(0));
        let slide = |o: usize, a: usize, b: usize, room: usize, total: usize| {
            let m = 3.min(room / 4);
            let o = if a < o + m { a.saturating_sub(m) } else if b + m > o + room { b + m - room } else { o };
            o.min(total.saturating_sub(room))
        };
        let (mut xo, mut yo) = self.cscroll.get();
        if let Some(r) = focus.and_then(|f| rects.get(f)) {
            (xo, yo) = (slide(xo, r.x, r.x + r.w, w, tw), slide(yo, r.y, r.y + r.h, rows, th));
        }
        let at = (xo.min(tw.saturating_sub(w)), yo.min(th.saturating_sub(rows)));
        self.cscroll.set(at);
        at
    }

    /// The double border of the focused box, drawn onto the finished drawing.
    fn mark_box(lines: &mut [String], r: &dag::Rect) {
        for y in r.y..(r.y + r.h).min(lines.len()) {
            let mut cs: Vec<char> = lines[y].chars().collect();
            let edge = y == r.y || y + 1 == r.y + r.h;
            for x in [r.x, r.x + r.w - 1] {
                if let Some(c) = cs.get_mut(x) {
                    *c = match *c { '┌' => '╔', '┐' => '╗', '└' => '╚', '┘' => '╝', '│' => '║', o => o };
                }
            }
            if edge {
                for c in cs.iter_mut().take(r.x + r.w - 1).skip(r.x + 1) {
                    *c = if *c == '─' { '═' } else { *c };
                }
            }
            lines[y] = cs.into_iter().collect();
        }
    }

    pub(super) fn chain_compose(&self, cid: u32, w: usize, h: usize) -> Vec<String> {
        self.chain_frame(cid, w, h).0
    }

    /// The page below the crumb row, and where things are on it: (line, first column, end column, focus index) per clickable cell.
    pub(super) fn chain_frame(&self, cid: u32, w: usize, h: usize) -> (Vec<String>, Vec<(usize, usize, usize, usize)>) {
        let (mut lines, rects, loose, big) = self.chain_parts(cid, None); // one layout per redraw: the focus border is put on afterwards
        let order: Vec<u32> = rects.iter().map(|r| r.id).chain(loose.iter().copied()).collect();
        let sel = self.psel.min(order.len().saturating_sub(1));
        if let Some(r) = rects.get(sel) {
            Self::mark_box(&mut lines, r);
        }
        let mut hits: Vec<(usize, usize, usize, usize)> = vec![];
        let (done, total) = tree::progress(&self.tasks, cid);
        let title = tree::find(&self.tasks, cid).map(|t| format!("{} {}", t.id(), t.title())).unwrap_or_else(|| format!("task {cid}"));
        let mut head = vec![bold(Col::Accent, format!(" {title}")), seg(Col::Primary, format!("   {done} of {total} done")), seg(Col::Dim, "   o: open this task")];
        if let Some(p) = tree::ancestors(&self.tasks, cid).first() {
            head.push(seg(Col::Dim, format!("   u: up to chain {} {}", p.id(), p.title())));
        }
        let mut out = vec![self.line(head, w, false)];
        if order.is_empty() {
            out.push(self.line(vec![seg(Col::Dim, format!(" task {cid} has no subtasks: give a task parent {cid} to put it in this chain"))], w, false));
            return (out, hits);
        }
        let mut rows = h.saturating_sub(3); // the crumb row, this header and the key line are the other three
        let status = self.chain_status(cid);
        let col_of = |id: u32| status.get(&id).copied().map_or(Col::Primary, status_col);
        let in_graph = sel < rects.len();
        let (xo, yo);
        let list_rows = loose.len().div_ceil(LOOSE_COLS);
        let mut list_show = 0;
        if big {
            out.push(self.line(vec![seg(Col::Warn, format!(" ⚠ {} subtasks. Past {BIG}, group them under phases: in the Tasks tab v marks tasks and M moves them under a parent.", order.len()))], w, false));
            rows = rows.saturating_sub(1);
            if !rects.is_empty() {
                rows = rows.saturating_sub(1); // the minimap
            }
        }
        if !loose.is_empty() {
            list_show = list_rows.min(if rects.is_empty() { rows.saturating_sub(1) } else { (rows / 4).max(1) });
            rows = rows.saturating_sub(list_show + 1);
        }
        let graph_rows = if rects.is_empty() { 0 } else { rows };
        (xo, yo) = self.chain_follow(&rects, if in_graph { Some(sel) } else { None }, w.saturating_sub(2), graph_rows);
        if big && !rects.is_empty() {
            // the minimap: one cell per drawn box in focus order; bold cells are on screen, the focused one is the dot
            let (vw, vh) = (w.saturating_sub(2), graph_rows);
            let mut segs = vec![seg(Col::Primary, " ")];
            for (i, r) in rects.iter().enumerate().take(vw) {
                let on = r.x + r.w > xo && r.x < xo + vw && r.y + r.h > yo && r.y < yo + vh;
                segs.push(Seg(col_of(r.id), on, if in_graph && i == sel { "◉" } else { "■" }.to_string()));
                hits.push((out.len(), 1 + i, 2 + i, i));
            }
            out.push(self.line(segs, w, false));
        }
        for (y, text) in lines.iter().enumerate().skip(yo).take(graph_rows) {
            for (i, r) in rects.iter().enumerate().filter(|(_, r)| y >= r.y && y < r.y + r.h) {
                let (a, b) = ((1 + r.x).saturating_sub(xo).max(1), (1 + r.x + r.w).saturating_sub(xo).min(w.saturating_sub(1)));
                if b > a {
                    hits.push((out.len(), a, b, i));
                }
            }
            let mut segs = vec![seg(Col::Primary, " ")];
            let mut run: Option<(Col, bool, String)> = None;
            for (x, ch) in text.chars().enumerate().skip(xo).take(w.saturating_sub(2)) {
                let hit = rects.iter().position(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h);
                let (col, b) = match hit {
                    Some(i) => (status.get(&rects[i].id).copied().map_or(Col::Primary, status_col), i == sel),
                    None => (Col::Dim, false),
                };
                match &mut run {
                    Some((c, bb, s)) if *c == col && *bb == b => s.push(ch),
                    _ => {
                        if let Some((c, bb, s)) = run.take() {
                            segs.push(Seg(c, bb, s));
                        }
                        run = Some((col, b, ch.to_string()));
                    }
                }
            }
            if let Some((c, bb, s)) = run {
                segs.push(Seg(c, bb, s));
            }
            out.push(self.line(segs, w, false));
        }
        if list_show > 0 {
            out.push(self.line(vec![bold(Col::Warn, format!(" NOT LINKED YET ({})", loose.len())), seg(Col::Dim, "  no after links: not part of the diagram · j k move · Enter opens the task")], w, false));
            let cw = (w.saturating_sub(2) / LOOSE_COLS).max(8);
            let li = sel.checked_sub(rects.len());
            let first = li.map_or(0, |l| (l / LOOSE_COLS + 1).saturating_sub(list_show));
            let by_id: HashMap<u32, &Task> = self.tasks.iter().map(|t| (t.id(), t)).collect();
            for row in first..(first + list_show).min(list_rows) {
                let mut segs = vec![seg(Col::Primary, " ")];
                for c in 0..LOOSE_COLS {
                    let n = row * LOOSE_COLS + c;
                    let Some(id) = loose.get(n).copied() else { break };
                    let focused = li == Some(n);
                    let title = by_id.get(&id).map_or("", |t| t.title());
                    let text: String = format!("{}{:<3} {}", if focused { "▸" } else { " " }, id, title).chars().take(cw - 1).collect();
                    segs.push(Seg(col_of(id), focused, format!("{text:<cw$}")));
                    hits.push((out.len(), 1 + c * cw, 1 + (c + 1) * cw, rects.len() + n));
                }
                out.push(self.line(segs, w, false));
            }
        }
        out.push(self.line(vec![seg(Col::Dim, " arrows or h j k l move along the chain · Enter opens a box (its own chain if it has subtasks) · u up to the parent · Esc back")], w, false));
        (out, hits)
    }

    /// Move the focus along the arrows: right to a task that comes after this one, left to one it comes after, up and down within the column.
    pub(super) fn chain_move(&mut self, cid: u32, key: Key) {
        let (_, rects, loose, _) = self.chain_parts(cid, None);
        let n = rects.len();
        if self.psel >= n && !loose.is_empty() {
            // in the loose list: h l along a row, j k by row; k off the top goes back to the drawing
            let li = (self.psel - n).min(loose.len() - 1);
            let next = match key {
                Key::Left | Key::Char('h') => li.checked_sub(1).map(|l| n + l),
                Key::Right | Key::Char('l') => (li + 1 < loose.len()).then_some(n + li + 1),
                Key::Down | Key::Char('j') => (li + LOOSE_COLS < loose.len()).then_some(n + li + LOOSE_COLS),
                _ => li.checked_sub(LOOSE_COLS).map(|l| n + l).or(n.checked_sub(1)),
            };
            self.psel = next.unwrap_or(self.psel);
            return;
        }
        let Some(cur) = rects.get(self.psel.min(rects.len().saturating_sub(1))).copied() else { return };
        let by_id = |id: u32| rects.iter().position(|r| r.id == id);
        // a box follows another when an arrow runs from the other to it
        let edges = self.chain_edges(cid);
        let follows = |later: u32, earlier: u32| edges.contains(&(earlier, later));
        let nearest = |ids: Vec<usize>| ids.into_iter().min_by_key(|i| rects[*i].y.abs_diff(cur.y));
        let next = match key {
            Key::Right | Key::Char('l') => {
                let succ: Vec<usize> = rects.iter().enumerate().filter(|(_, r)| r.id != cur.id && follows(r.id, cur.id)).map(|(i, _)| i).collect();
                nearest(succ).or_else(|| nearest((0..rects.len()).filter(|i| rects[*i].x > cur.x).collect()))
            }
            Key::Left | Key::Char('h') => {
                let pred: Vec<usize> = rects.iter().filter(|r| r.id != cur.id && follows(cur.id, r.id)).filter_map(|r| by_id(r.id)).collect();
                nearest(pred).or_else(|| nearest((0..rects.len()).filter(|i| rects[*i].x < cur.x).collect()))
            }
            Key::Down | Key::Char('j') => (0..rects.len()).filter(|i| rects[*i].x == cur.x && rects[*i].y > cur.y).min_by_key(|i| rects[*i].y),
            _ => (0..rects.len()).filter(|i| rects[*i].x == cur.x && rects[*i].y < cur.y).max_by_key(|i| rects[*i].y),
        };
        if let Some(i) = next {
            self.psel = i;
        } else if matches!(key, Key::Down | Key::Char('j')) && !loose.is_empty() {
            self.psel = n; // nothing below in the drawing: on into the loose list
        }
    }

    /// A click on a box selects it; a second click on the selected box opens it: its own chain when it has subtasks, else the task.
    pub(super) fn chain_click(&mut self, cid: u32, x: usize, y: usize) -> bool {
        let (w, h) = self.size;
        let order = self.chain_order(cid);
        let sel = self.psel.min(order.len().saturating_sub(1));
        // the screen's row 0 is the crumb row and column 0 the border, so frame line = y - 3 and frame column = x - 1 (same as the drawing)
        let (line, col) = (y.saturating_sub(3), x.saturating_sub(1));
        let hits = self.chain_frame(cid, w, h.saturating_sub(2)).1;
        let Some(&(_, _, _, i)) = hits.iter().find(|(l, a, b, _)| *l == line && col >= *a && col < *b) else { return true };
        if i == sel && self.psel == i {
            return self.follow(Target::Go(self.box_target(order[i])));
        }
        self.psel = i;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u32, status: &str, after: &str, parent: &str) -> Task {
        Task::parse(&format!("---\nid: {id}\ntitle: step {id}\nstatus: {status}\npriority: C\ntags: \ndeadline: \nscheduled: \neffort: \nrepeat: \nparent: {parent}\nafter: {after}\nwho: ai\nby: owner\ncreated: 2026-12-25 10:00\nclosed: \n---\n\n## Log\n")).unwrap()
    }

    /// Task 100 holds 1 2 3 4: 1 -> 2 -> 4 and 1 -> 3 -> 4, task 1 done, 2 doing.
    fn app() -> App {
        let tasks = vec![task(100, "todo", "", ""), task(1, "done", "", "100"), task(2, "doing", "1", "100"), task(3, "todo", "1", "100"), task(4, "todo", "2,3", "100")];
        let mut a = App::from_parts(PathBuf::from("/nonexistent"), tasks, vec![], "2026-12-25 10:00", false);
        a.size = (120, 30);
        a.pages = vec![Page::ChainMap(100)];
        a
    }

    #[test]
    fn the_chain_of_a_task_is_its_children_drawn_with_the_focused_one_double_bordered() {
        let a = app();
        let page = a.page_view(120, 28).join("\n");
        for n in ["step 1", "step 2", "step 3", "step 4"] {
            assert!(page.contains(n), "{n}: {page}");
        }
        assert!(page.contains("step 100") && page.contains("1 of 4 done") && page.contains('▶') && page.contains('╔'), "named after the task, with its count: {page}");
    }

    #[test]
    fn arrows_follow_the_dependencies_and_a_click_selects_a_box() {
        let mut a = app();
        assert_eq!(a.chain_order(100), vec![1, 2, 3, 4]);
        a.chain_move(100, Key::Right);
        assert_eq!(a.chain_order(100)[a.psel], 2, "right goes to a task that comes after 1");
        a.chain_move(100, Key::Down);
        assert_eq!(a.chain_order(100)[a.psel], 3, "down stays in the column");
        a.chain_move(100, Key::Right);
        assert_eq!(a.chain_order(100)[a.psel], 4);
        a.chain_move(100, Key::Left);
        assert_eq!(a.chain_order(100)[a.psel], 2, "left goes to the predecessor nearest in height");
        let (_, rects) = a.chain_layout(100, None);
        let r = rects.iter().find(|r| r.id == 4).unwrap();
        a.chain_click(100, r.x + 3, r.y + 4 + 1); // screen: x one-based plus the leading space, y after crumb, header and the drawing's own rows
        assert_eq!(a.chain_order(100)[a.psel], 4);
    }

    #[test]
    fn the_status_colours_are_all_different() {
        let all = [Status::Todo, Status::Next, Status::Doing, Status::Handover, Status::Review, Status::Wait, Status::Done, Status::Cancelled];
        let cols: Vec<_> = all.iter().map(|s| format!("{:?}", status_col(*s))).collect();
        assert_eq!(cols.iter().collect::<std::collections::HashSet<_>>().len(), all.len(), "{cols:?}");
    }

    #[test]
    fn a_child_with_children_is_one_box_that_opens_its_own_chain() {
        // a(100) holds b(1) c(2) d(3); b holds e(11) f(12) run_git(13); links: b -> c -> d, and e -> f -> g inside b; d comes after f (a task inside b)
        let tasks = vec![
            task(100, "todo", "", ""),
            task(1, "doing", "", "100"),
            task(2, "todo", "1", "100"),
            task(3, "todo", "2,12", "100"),
            task(11, "done", "", "1"),
            task(12, "doing", "11", "1"),
            task(13, "todo", "12", "1"),
        ];
        let mut a = App::from_parts(PathBuf::from("/nonexistent"), tasks, vec![], "2026-12-25 10:00", false);
        a.size = (140, 30);
        a.pages = vec![Page::ChainMap(100)];
        assert_eq!(a.chain_order(100), vec![1, 2, 3], "a shows b c d connected to each other");
        let page = a.page_view(140, 28).join("\n");
        assert!(page.contains("1/3 done") && page.contains("step 100"), "b shows how much of it is done: {page}");
        assert_eq!(a.page_links(&Page::ChainMap(100))[0], Target::Go(Page::ChainMap(1)), "Enter on b opens b's chain");
        assert_eq!(a.page_links(&Page::ChainMap(100))[1], Target::Go(Page::Task(2)), "Enter on a task without subtasks opens the task");
        // b is stored "doing" and its leaf e is done: the box shows b's own status, never one derived from below
        a.tasks[1].set("status", "review");
        assert_eq!(a.chain_status(100)[&1], Status::Review, "a parent's box is its own stored status, whatever its leaves say");
        a.pages = vec![Page::ChainMap(100), Page::ChainMap(1)];
        assert_eq!(a.chain_order(1), vec![11, 12, 13], "b shows e f g connected to each other");
        a.psel = 1;
        a.pages = vec![Page::ChainMap(100)];
        a.chain_move(100, Key::Right);
        assert_eq!(a.chain_order(100)[a.psel], 3, "d follows b through a task inside b (f): the arrow is drawn from b to d");
        // o opens the chain's own task, O the focused box's task (here a leaf)
        a.psel = 0;
        a.key(Key::Char('o'));
        assert_eq!(a.pages.last(), Some(&Page::Task(100)), "o opens the task the chain belongs to");
        a.key(Key::Esc);
        let focus = a.chain_order(100)[0];
        a.key(Key::Char('O'));
        assert_eq!(a.pages.last(), Some(&Page::Task(focus)), "O opens the focused box's task");
    }

    #[test]
    fn a_chain_past_twenty_boxes_draws_the_linked_ones_compact_and_lists_the_rest_with_every_key_and_click_agreeing() {
        // parent 100 with 25 children: 1 -> 2 -> 3 are linked, 4..25 are not
        let mut tasks = vec![task(100, "todo", "", "")];
        for id in 1..=25u32 {
            tasks.push(task(id, "todo", &if (2..=3).contains(&id) { (id - 1).to_string() } else { String::new() }, "100"));
        }
        let mut a = App::from_parts(PathBuf::from("/nonexistent"), tasks, vec![], "2026-12-25 10:00", false);
        a.size = (120, 30);
        a.pages = vec![Page::ChainMap(100)];
        let order = a.chain_order(100);
        assert_eq!(order[..4], [1, 2, 3, 4], "the drawn boxes first, then the loose list in id order");
        assert_eq!(order.len(), 25);
        let page = a.page_view(120, 28).join("\n");
        assert!(page.contains("25 subtasks") && page.contains("NOT LINKED YET (22)"), "{page}");
        assert!(!page.contains("task 4\n") && page.contains("step 4"), "a loose task is a row of the list, not a box: {page}");
        assert!(page.contains("◉"), "the minimap marks the focused box: {page}");
        // j from the last drawn box goes into the list, then moves by row (3 columns) and back up
        a.psel = 2;
        a.chain_move(100, Key::Char('j'));
        assert_eq!(order[a.psel], 4);
        a.chain_move(100, Key::Char('j'));
        assert_eq!(order[a.psel], 7);
        a.chain_move(100, Key::Char('l'));
        assert_eq!(order[a.psel], 8);
        a.chain_move(100, Key::Char('k'));
        a.chain_move(100, Key::Char('k'));
        assert_eq!(order[a.psel], 3, "k off the top of the list returns to the drawing");
        // a click on a list cell selects it, and a second click opens that task
        let (hits, _) = (a.chain_frame(100, 120, 28).1, ());
        let (line, x0, _, idx) = *hits.iter().find(|h| h.3 == 5).expect("a cell for task 6");
        a.psel = 0;
        assert!(a.chain_click(100, x0 + 2, line + 3));
        assert_eq!(a.psel, idx, "the click lands on the cell it hit");
        a.chain_click(100, x0 + 2, line + 3);
        assert_eq!(a.pages.last(), Some(&Page::Task(order[idx])));
    }

    #[test]
    fn holding_right_slides_the_view_one_step_at_a_time_and_never_back_or_while_the_focus_is_inside() {
        let mut tasks = vec![task(100, "todo", "", "")];
        for id in 1..=12u32 {
            tasks.push(task(id, "todo", &if id > 1 { (id - 1).to_string() } else { String::new() }, "100"));
        }
        let mut a = App::from_parts(PathBuf::from("/nonexistent"), tasks, vec![], "2026-12-25 10:00", false);
        a.size = (100, 30);
        a.pages = vec![Page::ChainMap(100)];
        let mut seen = vec![];
        for _ in 0..11 {
            let _ = a.page_view(100, 28);
            seen.push(a.cscroll.get().0);
            a.chain_move(100, Key::Right);
        }
        assert_eq!(seen[0], 0, "the first box is at the left edge");
        assert!(seen.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] <= 50), "never back, and at most about one box a key: {seen:?}");
        assert!(seen.iter().filter(|x| **x == 0).count() >= 2, "no shift while the focus is still on the screen: {seen:?}");
        let page = a.page_view(100, 28).join("\n");
        assert!(page.contains('╔'), "the focused box keeps its double border after the redraw: {page}");
    }

    #[test]
    fn chain_show_prints_the_boxes_with_what_each_follows_and_the_unlinked_ones() {
        let a = app();
        let text = a.chain_text(100).unwrap();
        assert!(text.contains("LINKED (4)") && text.contains("NOT LINKED YET (0)"), "{text}");
        assert!(text.contains("   4 todo      step 4  after: 2,3"), "{text}");
        let lone = App::from_parts(PathBuf::from("/nonexistent"), vec![task(100, "todo", "", ""), task(1, "todo", "", "100")], vec![], "2026-12-25 10:00", false);
        assert!(lone.chain_text(100).unwrap().contains("NOT LINKED YET (1):\n   1 todo      step 1"));
        assert!(a.chain_text(999).is_err());
    }

    #[test]
    fn going_up_from_a_chain_lands_on_the_box_you_came_from() {
        // a(100) holds b(1) -> c(2) -> d(3); c holds e(21) -> f(22)
        let tasks = vec![task(100, "todo", "", ""), task(1, "done", "", "100"), task(2, "doing", "1", "100"), task(3, "todo", "2", "100"), task(21, "doing", "", "2"), task(22, "todo", "21", "2")];
        let mut a = App::from_parts(PathBuf::from("/nonexistent"), tasks, vec![], "2026-12-25 10:00", false);
        a.size = (140, 30);
        a.pages = vec![Page::ChainMap(100)];
        a.psel = 1; // c is focused
        a.key(Key::Enter);
        assert_eq!(a.pages.last(), Some(&Page::ChainMap(2)), "Enter on c opens c's chain");
        assert_eq!(a.chain_order(2)[a.psel], 21, "e is focused");
        a.key(Key::Char('u'));
        assert_eq!(a.pages, vec![Page::ChainMap(100)], "u goes up to a's chain, it does not stack another page");
        assert_eq!(a.chain_order(100)[a.psel], 2, "with c focused");
        a.key(Key::Enter);
        a.key(Key::Esc);
        assert_eq!(a.chain_order(100)[a.psel], 2, "Esc comes back to the same focus");
        // opened straight on c's chain (from c's task page), u still finds the parent
        a.pages = vec![Page::ChainMap(2)];
        a.key(Key::Char('u'));
        assert_eq!((a.pages.clone(), a.chain_order(100)[a.psel]), (vec![Page::ChainMap(100)], 2));
        a.key(Key::Char('u'));
        assert!(matches!(&a.msg, Some((false, m)) if m.contains("top of the tree")), "{:?}", a.msg);
    }
}
