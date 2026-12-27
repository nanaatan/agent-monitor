//! Draws a small acyclic graph (the AON network of one chain) as boxes joined by arrows, left to right.
//! Layers are the longest path from a start; an edge that skips layers goes through pass-through rows.
use std::collections::{HashMap, HashSet};

pub struct DagNode {
    pub id: u32,
    pub label: String,
    pub sub: String,
    /// The task the page was opened for: drawn with a double border.
    pub mark: bool,
    pub critical: bool,
    /// One text row and no sub line, narrow: for a chain too big for the tall boxes.
    pub compact: bool,
}

const GAP: usize = 8;
const N: u8 = 1;
const E: u8 = 2;
const S: u8 = 4;
const W: u8 = 8;
const GLYPH: [char; 16] = [' ', '│', '─', '└', '│', '│', '┌', '├', '─', '┘', '─', '┴', '┐', '┤', '┬', '┼'];

struct Item {
    layer: usize,
    y: usize,
    h: usize,
    node: Option<usize>,
}

struct Canvas {
    mask: Vec<Vec<u8>>,
    text: Vec<Vec<char>>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Canvas {
        Canvas { mask: vec![vec![0; w]; h], text: vec![vec![' '; w]; h] }
    }
    fn hline(&mut self, y: usize, x1: usize, x2: usize) {
        for x in x1..=x2 {
            if x < x2 {
                self.mask[y][x] |= E;
            }
            if x > x1 {
                self.mask[y][x] |= W;
            }
        }
    }
    fn vline(&mut self, x: usize, y1: usize, y2: usize) {
        let (a, b) = (y1.min(y2), y1.max(y2));
        for y in a..=b {
            if y < b {
                self.mask[y][x] |= S;
            }
            if y > a {
                self.mask[y][x] |= N;
            }
        }
    }
    fn put(&mut self, x: usize, y: usize, c: char) {
        if y < self.text.len() && x < self.text[y].len() {
            self.text[y][x] = c;
        }
    }
    fn word(&mut self, x: usize, y: usize, s: &str, max: usize) {
        for (i, c) in s.chars().take(max).enumerate() {
            self.put(x + i, y, c);
        }
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>())
    }
}

/// `s` broken at spaces into at most `max_lines` rows of `n` characters, each row with a space in front. A word longer than a row is
/// split, and the last row ends in … when text is left over.
fn wrap(s: &str, n: usize, max_lines: usize) -> Vec<String> {
    let n = n.saturating_sub(1).max(1);
    let mut rows: Vec<String> = vec![];
    let mut cur = String::new();
    for mut word in s.split(' ').filter(|w| !w.is_empty()) {
        while word.chars().count() > n {
            if !cur.is_empty() {
                rows.push(std::mem::take(&mut cur));
            }
            let cut = word.char_indices().nth(n).map_or(word.len(), |(i, _)| i);
            rows.push(word[..cut].to_string());
            word = &word[cut..];
        }
        if cur.is_empty() {
            cur = word.to_string();
        } else if cur.chars().count() + 1 + word.chars().count() <= n {
            cur = format!("{cur} {word}");
        } else {
            rows.push(std::mem::replace(&mut cur, word.to_string()));
        }
    }
    if !cur.is_empty() {
        rows.push(cur);
    }
    if rows.len() > max_lines {
        rows.truncate(max_lines);
        if let Some(l) = rows.last_mut() {
            *l = clip(&format!("{l}…"), n);
        }
    }
    rows.into_iter().map(|r| format!(" {r}")).collect()
}

/// The graph as lines of text, at most `max_w` characters wide. Edges are (from, to) task numbers; unknown numbers are ignored.
pub fn draw(nodes: &[DagNode], edges: &[(u32, u32)], max_w: usize) -> Vec<String> {
    layout(nodes, edges, max_w).0
}

/// Where a node's box sits in the drawn lines: top left corner, width and height in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub id: u32,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// `draw` plus the box of every node, so a screen can colour, focus and click them.
pub fn layout(nodes: &[DagNode], edges: &[(u32, u32)], max_w: usize) -> (Vec<String>, Vec<Rect>) {
    let idx: HashMap<u32, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    let edges: Vec<(usize, usize)> = edges.iter().filter_map(|(a, b)| Some((*idx.get(a)?, *idx.get(b)?))).filter(|(a, b)| a != b).collect::<HashSet<_>>().into_iter().collect();
    let mut edges = edges;
    edges.sort_unstable();
    // layers: longest path from a start, by repeated relaxation (a cycle stops after n rounds)
    let mut layer = vec![0usize; nodes.len()];
    for _ in 0..nodes.len() {
        let mut changed = false;
        for (a, b) in &edges {
            if layer[*b] < layer[*a] + 1 && layer[*a] + 1 < nodes.len() {
                layer[*b] = layer[*a] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let layers = layer.iter().copied().max().map_or(0, |m| m + 1);
    if nodes.is_empty() {
        return (vec![], vec![]);
    }
    // a link that does not go forward can only come from a cycle; it is not drawn
    edges.retain(|(a, b)| layer[*a] < layer[*b]);
    let compact = nodes.iter().any(|n| n.compact);
    let bw = if compact { 22 } else { ((max_w + GAP) / layers.max(1)).saturating_sub(GAP).clamp(14, if max_w >= 1000 { 40 } else { 26 }) }; // a page that pans (huge max_w) gets wider boxes, so titles are cut less
    // items: one box per node, pass-through rows for edges that skip layers; hops join consecutive items
    // the title wraps over up to two rows instead of being cut; the box is as tall as its text
    // a nested chain is drawn as one box whose id is 1_000_000 plus the chain number; it shows as "chain N"
    let shown = |id: u32| if id >= 1_000_000 { format!("chain {}", id - 1_000_000) } else { id.to_string() };
    let texts: Vec<Vec<String>> = nodes.iter().map(|nd| wrap(&format!("{}{} {}", if nd.critical { "◆" } else { " " }, shown(nd.id), nd.label), bw - 2, if compact { 1 } else { 2 })).collect();
    let mut items: Vec<Item> = nodes.iter().enumerate().map(|(i, _)| Item { layer: layer[i], y: 0, h: texts[i].len() + if compact { 2 } else { 3 }, node: Some(i) }).collect();
    let mut hops: Vec<(usize, usize)> = vec![];
    for (a, b) in &edges {
        let mut prev = *a;
        for l in layer[*a] + 1..layer[*b] {
            items.push(Item { layer: l, y: 0, h: 1, node: None });
            hops.push((prev, items.len() - 1));
            prev = items.len() - 1;
        }
        hops.push((prev, *b));
    }
    let mid = |it: &Item| if it.node.is_some() { it.y + 1 } else { it.y };
    let mut free = vec![0usize; layers];
    #[allow(clippy::needless_range_loop)] // l is a layer number used on items and hops too, not only to index free
    for l in 0..layers {
        let mut here: Vec<usize> = (0..items.len()).filter(|i| items[*i].layer == l).collect();
        let want = |i: usize, items: &Vec<Item>| -> usize {
            let ys: Vec<usize> = hops.iter().filter(|h| h.1 == i && items[h.0].layer < l).map(|h| mid(&items[h.0])).collect();
            let m = if ys.is_empty() { None } else { Some(ys.iter().sum::<usize>() / ys.len()) };
            m.map_or(usize::MAX, |m| if items[i].node.is_some() { m.saturating_sub(1) } else { m })
        };
        here.sort_by_key(|i| (want(*i, &items), *i));
        for i in here {
            let w = want(i, &items);
            let y = if w == usize::MAX { free[l] } else { w.max(free[l]) };
            items[i].y = y;
            free[l] = y + items[i].h + usize::from(items[i].node.is_some());
        }
    }
    let width = layers * (bw + GAP) - GAP;
    let height = items.iter().map(|i| i.y + i.h).max().unwrap_or(0);
    let mut cv = Canvas::new(width, height);
    for it in &items {
        let x = it.layer * (bw + GAP);
        match it.node {
            None => cv.hline(it.y, x, x + bw - 1),
            Some(n) => {
                let nd = &nodes[n];
                let (tl, tr, bl, br, hz, vt) = if nd.mark { ('╔', '╗', '╚', '╝', '═', '║') } else { ('┌', '┐', '└', '┘', '─', '│') };
                let bottom = it.y + it.h - 1;
                for dx in 1..bw - 1 {
                    cv.put(x + dx, it.y, hz);
                    cv.put(x + dx, bottom, hz);
                }
                cv.put(x, it.y, tl);
                cv.put(x + bw - 1, it.y, tr);
                cv.put(x, bottom, bl);
                cv.put(x + bw - 1, bottom, br);
                for row in it.y + 1..bottom {
                    cv.put(x, row, vt);
                    cv.put(x + bw - 1, row, vt);
                }
                for (k, line) in texts[n].iter().enumerate() {
                    cv.word(x + 1, it.y + 1 + k, line, bw - 2);
                }
                if !compact {
                    cv.word(x + 1, bottom - 1, &format!(" {}", clip(&nd.sub, bw - 3)), bw - 2);
                }
            }
        }
    }
    let mut slot: HashMap<usize, usize> = HashMap::new();
    for (a, b) in &hops {
        let (ia, ib) = (&items[*a], &items[*b]);
        let (ya, yb) = (mid(ia), mid(ib));
        let g0 = ia.layer * (bw + GAP) + bw;
        let xb = ib.layer * (bw + GAP);
        let k = slot.entry(ia.layer).or_insert(0);
        let xm = g0 + 1 + (*k % (GAP - 3));
        *k += 1;
        cv.hline(ya, g0, xm);
        if ya != yb {
            cv.vline(xm, ya, yb);
        }
        if ib.node.is_some() {
            cv.hline(yb, xm, xb - 1);
            cv.put(xb - 1, yb, '▶');
        } else {
            cv.hline(yb, xm, xb);
        }
    }
    let rects = items.iter().filter_map(|it| it.node.map(|n| Rect { id: nodes[n].id, x: it.layer * (bw + GAP), y: it.y, w: bw, h: it.h })).collect();
    let lines = (0..height)
        .map(|y| {
            let s: String = (0..width).map(|x| if cv.text[y][x] != ' ' { cv.text[y][x] } else { GLYPH[cv.mask[y][x] as usize] }).collect();
            clip(s.trim_end(), max_w)
        })
        .collect();
    (lines, rects)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u32, mark: bool) -> DagNode {
        DagNode { id, label: format!("task {id}"), sub: "ai todo".into(), mark, critical: id == 1, compact: false }
    }

    #[test]
    fn layers_run_left_to_right_and_a_long_edge_passes_through() {
        // 1 -> 2 -> 3 and 1 -> 3 (skips a layer)
        let g = draw(&[node(1, false), node(2, true), node(3, false)], &[(1, 2), (2, 3), (1, 3)], 120);
        let text = g.join("\n");
        let col = |needle: &str| g.iter().find_map(|l| l.find(needle).map(|b| l[..b].chars().count())).unwrap_or(usize::MAX);
        assert!(col("1 task 1") < col("2 task 2") && col("2 task 2") < col("3 task 3"), "{text}");
        assert!(text.matches('▶').count() >= 2, "an arrow enters every box that has a predecessor: {text}");
        assert!(text.contains('╔') && text.contains('┌'), "the marked task has a double border: {text}");
        assert!(text.contains('◆'), "{text}");
        assert!(g.iter().all(|l| l.chars().count() <= 120));
    }

    #[test]
    fn a_long_title_wraps_over_two_rows_in_a_taller_box_and_the_rest_ends_in_an_ellipsis() {
        assert_eq!(wrap("Chain storage: chain records", 16, 2), vec![" Chain storage:".to_string(), " chain records".to_string()]);
        assert_eq!(wrap("aaaa bbbb cccc dddd eeee", 10, 2), vec![" aaaa bbbb".to_string(), " cccc ddd…".to_string()]);
        let long = DagNode { id: 5, label: "Chain storage: chain records in chains/, task chain field".into(), sub: "ai review".into(), mark: false, critical: false, compact: false };
        let (lines, rects) = layout(&[long, node(6, false)], &[(5, 6)], 100_000);
        let text = lines.join("\n");
        assert!(text.contains("Chain storage: chain records in") && text.contains("chains/, task chain field"), "the whole title is drawn: {text}");
        assert_eq!((rects[0].h, rects[1].h), (5, 4), "a wrapped title makes a taller box: {text}");
    }

    #[test]
    fn a_nested_chain_box_shows_chain_and_its_number_not_the_internal_id() {
        let inner = DagNode { id: 1_000_002, label: "Inner chain".into(), sub: "0/2 done".into(), mark: false, critical: false, compact: false };
        let text = draw(&[node(1, false), inner], &[(1, 1_000_002)], 100_000).join("\n");
        assert!(text.contains("chain 2 Inner chain") && !text.contains("1000002"), "{text}");
    }

    #[test]
    fn parallel_branches_get_their_own_rows_and_a_cycle_does_not_hang() {
        let g = draw(&[node(1, false), node(2, false), node(3, false), node(4, false)], &[(1, 2), (1, 3), (2, 4), (3, 4)], 100);
        let rows_with = |s: &str| g.iter().filter(|l| l.contains(s)).count();
        assert_eq!((rows_with("task 2"), rows_with("task 3")), (1, 1));
        let y2 = g.iter().position(|l| l.contains("task 2")).unwrap();
        let y3 = g.iter().position(|l| l.contains("task 3")).unwrap();
        assert_ne!(y2, y3, "two branches do not share a row");
        let cyc = draw(&[node(1, false), node(2, false)], &[(1, 2), (2, 1)], 60);
        assert!(!cyc.is_empty());
        assert!(draw(&[], &[], 60).is_empty());
        assert!(draw(&[node(1, false)], &[], 10).iter().all(|l| l.chars().count() <= 10), "clipped to the width");
    }
}
