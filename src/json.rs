use crate::store::Store;
use crate::task::{Field, Task};
use crate::tree;
use crate::util::json_str;

fn ids(ts: impl Iterator<Item = u32>) -> String {
    format!("[{}]", ts.map(|i| i.to_string()).collect::<Vec<_>>().join(","))
}

/// Every field plus the computed children, blockers, rolled-up progress and the log tail.
pub fn task_json(all: &[Task], t: &Task) -> String {
    let mut parts: Vec<String> = t.fields.iter().filter(|(k, _)| Field::parse(k) != Some(Field::Deliverable)).map(|(k, v)| format!("{}:{}", json_str(k), json_str(v))).collect();
    let ds = Store::deliverables(t).unwrap_or_default();
    let dj: Vec<String> = ds
        .iter()
        .map(|d| format!("{{\"kind\":{},\"value\":{},\"title\":{},\"hash\":{},\"approved\":{}}}", json_str(d.kind.as_str()), json_str(&d.value), json_str(&d.title), json_str(&d.hash), d.is_approved()))
        .collect();
    parts.push(format!("\"deliverables\":[{}]", dj.join(",")));
    parts.push(format!("\"children\":{}", ids(tree::children(all, t.id()).iter().map(|c| c.id()))));
    parts.push(format!("\"blockers\":{}", ids(tree::blockers(all, t).iter().map(|b| b.id()))));
    let (done, total) = tree::progress(all, t.id());
    parts.push(format!("\"progress\":{{\"done\":{done},\"total\":{total}}}"));
    let log = t.log_lines();
    let tail: Vec<String> = log[log.len().saturating_sub(crate::context::LOG_TAIL)..].iter().map(|l| json_str(l)).collect();
    parts.push(format!("\"log_tail\":[{}]", tail.join(",")));
    format!("{{{}}}", parts.join(","))
}

pub fn list_json(all: &[Task]) -> String {
    format!("[{}]", all.iter().map(|t| task_json(all, t)).collect::<Vec<_>>().join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_has_computed_fields() {
        let a = Task::parse("---\nid: 1\ntitle: A \"q\"\nstatus: doing\nparent: \nafter: \n---\n").unwrap();
        let b = Task::parse("---\nid: 2\ntitle: B\nstatus: done\nparent: 1\nafter: 1\n---\n\n## Log\n- [2026-12-24 09:00] x\n").unwrap();
        let all = [a, b];
        let j = task_json(&all, &all[0]);
        assert!(j.contains("\"title\":\"A \\\"q\\\"\"") && j.contains("\"children\":[2]") && j.contains("\"progress\":{\"done\":1,\"total\":1}"));
        assert!(task_json(&all, &all[1]).contains("\"blockers\":[1]"));
    }
}

/// A parsed JSON value; the object keeps its key order.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn get(&self, k: &str) -> Option<&J> {
        match self {
            J::Obj(o) => o.iter().find(|(x, _)| x == k).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            J::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn arr(&self) -> &[J] {
        match self {
            J::Arr(a) => a,
            _ => &[],
        }
    }
}

/// Parse the output of the task command's `--json` flag. Strict enough to refuse trailing text.
pub fn parse(text: &str) -> Result<J, String> {
    let b: Vec<char> = text.chars().collect();
    let mut i = 0;
    let v = value(&b, &mut i)?;
    ws(&b, &mut i);
    if i != b.len() {
        return Err(format!("trailing text at {i}"));
    }
    Ok(v)
}

fn ws(b: &[char], i: &mut usize) {
    while *i < b.len() && b[*i].is_whitespace() {
        *i += 1;
    }
}

fn value(b: &[char], i: &mut usize) -> Result<J, String> {
    ws(b, i);
    let c = *b.get(*i).ok_or("unexpected end")?;
    match c {
        '{' => {
            *i += 1;
            let mut o = vec![];
            loop {
                ws(b, i);
                if b.get(*i) == Some(&'}') {
                    *i += 1;
                    return Ok(J::Obj(o));
                }
                if !o.is_empty() {
                    if b.get(*i) != Some(&',') {
                        return Err(format!("expected , at {i}"));
                    }
                    *i += 1;
                    ws(b, i);
                }
                let J::Str(k) = value(b, i)? else { return Err("object key must be a string".into()) };
                ws(b, i);
                if b.get(*i) != Some(&':') {
                    return Err(format!("expected : at {i}"));
                }
                *i += 1;
                o.push((k, value(b, i)?));
            }
        }
        '[' => {
            *i += 1;
            let mut a = vec![];
            loop {
                ws(b, i);
                if b.get(*i) == Some(&']') {
                    *i += 1;
                    return Ok(J::Arr(a));
                }
                if !a.is_empty() {
                    if b.get(*i) != Some(&',') {
                        return Err(format!("expected , at {i}"));
                    }
                    *i += 1;
                }
                a.push(value(b, i)?);
            }
        }
        '"' => {
            *i += 1;
            let mut s = String::new();
            while let Some(&c) = b.get(*i) {
                *i += 1;
                match c {
                    '"' => return Ok(J::Str(s)),
                    '\\' => {
                        let e = *b.get(*i).ok_or("bad escape")?;
                        *i += 1;
                        match e {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            'u' => {
                                let h: String = b.get(*i..*i + 4).ok_or("bad \\u")?.iter().collect();
                                *i += 4;
                                s.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('?'));
                            }
                            c => s.push(c),
                        }
                    }
                    c => s.push(c),
                }
            }
            Err("unterminated string".into())
        }
        't' | 'f' | 'n' => {
            for (w, v) in [("true", J::Bool(true)), ("false", J::Bool(false)), ("null", J::Null)] {
                if b[*i..].starts_with(&w.chars().collect::<Vec<_>>()) {
                    *i += w.len();
                    return Ok(v);
                }
            }
            Err(format!("bad literal at {i}"))
        }
        _ => {
            let st = *i;
            while *i < b.len() && (b[*i].is_ascii_digit() || "+-.eE".contains(b[*i])) {
                *i += 1;
            }
            b[st..*i].iter().collect::<String>().parse().map(J::Num).map_err(|_| format!("bad value at {st}"))
        }
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    #[test]
    fn parses_what_the_task_command_prints() {
        let j = parse(r#" [{"id":"1","n":-2.5e1,"ok":true,"x":null,"s":"a\"bé\n","k":[1,[]]}] "#).unwrap();
        let o = &j.arr()[0];
        assert_eq!((o.get("id").and_then(J::str), o.get("n").and_then(J::num)), (Some("1"), Some(-25.0)));
        assert_eq!(o.get("s").and_then(J::str), Some("a\"bé\n"));
        assert!(parse("[1,]").is_err() && parse("{\"a\":1} x").is_err() && parse("{1:2}").is_err());
    }
}
