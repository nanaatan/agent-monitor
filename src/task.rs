use crate::status::Status;

crate::word_enum!(
    /// Who does a task: the agent or the owner (the `who` field).
    Who { Ai => "ai", Human => "human" }
);

crate::word_enum!(
    /// A front-matter key of a task file. Other keys may exist and stay plain text.
    Field {
        Id => "id", Title => "title", Status => "status", Priority => "priority", Tags => "tags", Deadline => "deadline",
        Scheduled => "scheduled", Effort => "effort", Repeat => "repeat", Parent => "parent", After => "after", Who => "who",
        By => "by", Created => "created", Closed => "closed", Dir => "dir", Chain => "chain", Baseline => "baseline",
        Deliverable => "deliverable", Summary => "summary", Pic => "pic",
    }
);

impl Field {
    /// Keys the system sets itself; `update` refuses them.
    pub fn is_updatable(self) -> bool {
        !matches!(self, Field::Id | Field::Status | Field::By | Field::Closed | Field::Deliverable | Field::Summary)
    }
}

/// A task file: `---` front matter of `key: value` lines, `---`, then the body.
/// Fields keep their order and the body is kept verbatim, so `render` returns the input unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub fields: Vec<(String, String)>,
    pub body: String,
}

impl Task {
    pub fn parse(text: &str) -> Result<Task, String> {
        let rest = text.strip_prefix("---\n").ok_or("missing opening ---")?;
        let end = rest.find("\n---\n").ok_or("missing closing ---")?;
        let (head, body) = (&rest[..end], &rest[end + 5..]);
        let mut fields = Vec::new();
        for line in head.lines() {
            let (k, v) = line.split_once(':').ok_or_else(|| format!("bad field line: {line}"))?;
            fields.push((k.to_string(), v.strip_prefix(' ').unwrap_or(v).to_string()));
        }
        Ok(Task { fields, body: body.to_string() })
    }

    pub fn render(&self) -> String {
        let mut out = String::from("---\n");
        for (k, v) in &self.fields {
            // task files use "key: value", and "key: " (trailing space) for an empty value
            out.push_str(&format!("{k}: {v}\n"));
        }
        out.push_str("---\n");
        out.push_str(&self.body);
        out
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn get_all(&self, key: &str) -> Vec<&str> {
        self.fields.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    /// Replace the first field with this key, or append it.
    pub fn set(&mut self, key: &str, value: &str) {
        match self.fields.iter_mut().find(|(k, _)| k == key) {
            Some(f) => f.1 = value.to_string(),
            None => self.fields.push((key.to_string(), value.to_string())),
        }
    }

    pub fn status(&self) -> Result<Status, String> {
        Status::parse(self.get("status").ok_or("no status field")?)
    }

    pub fn id(&self) -> u32 {
        self.get("id").and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    }

    pub fn title(&self) -> &str {
        self.get("title").unwrap_or("")
    }

    pub fn parent(&self) -> Option<u32> {
        self.get("parent").and_then(|v| v.trim().parse().ok())
    }

    /// Ids in the `after` field, separated by commas or spaces.
    pub fn after(&self) -> Vec<u32> {
        self.get("after").unwrap_or("").split([',', ' ']).filter_map(|x| x.trim().parse().ok()).collect()
    }

    pub fn tags(&self) -> Vec<&str> {
        self.get("tags").unwrap_or("").split([',', ' ']).filter(|x| !x.is_empty()).collect()
    }

    /// Who does the task; None when the field is missing or empty (an old task).
    pub fn who(&self) -> Option<Who> {
        self.get("who").and_then(Who::parse)
    }

    /// A task with no `who` counts as the agent's, as it always did.
    pub fn who_or_ai(&self) -> Who {
        self.who().unwrap_or(Who::Ai)
    }

    pub fn is_human(&self) -> bool {
        self.who() == Some(Who::Human)
    }

    /// Effort in minutes from `h:mm`.
    pub fn effort_minutes(&self) -> Option<u32> {
        let (h, m) = self.get("effort")?.trim().split_once(':')?;
        Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?)
    }

    /// The brief: the body before the `## Log` heading, without surrounding blank lines.
    pub fn description(&self) -> &str {
        let end = self.body.find("## Log").unwrap_or(self.body.len());
        self.body[..end].trim()
    }

    /// Log lines as written, oldest first.
    pub fn log_lines(&self) -> Vec<&str> {
        match self.body.find("## Log") {
            Some(i) => self.body[i..].lines().skip(1).filter(|l| l.starts_with("- [")).collect(),
            None => vec![],
        }
    }

    pub fn add_log(&mut self, now: &str, text: &str) {
        if !self.body.contains("## Log") {
            self.body.push_str("\n## Log\n");
        }
        if !self.body.ends_with('\n') {
            self.body.push('\n');
        }
        self.body.push_str(&format!("- [{now}] {text}\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = include_str!("../tests/fixtures/0374.md");
    const BIG: &str = include_str!("../tests/fixtures/0371.md");

    #[test]
    fn round_trip_fixture_tasks() {
        for text in [SMALL, BIG] {
            assert_eq!(Task::parse(text).unwrap().render(), text);
        }
    }

    #[test]
    fn reads_fields() {
        let t = Task::parse(SMALL).unwrap();
        assert_eq!(t.get("id"), Some("374"));
        assert_eq!(t.id(), 374);
        assert_eq!(t.get("tags"), Some("monitoring"));
        assert_eq!(t.get("deadline"), Some(""));
        assert_eq!(t.status(), Ok(Status::Todo));
    }

    #[test]
    fn log_and_description() {
        let mut t = Task::parse(BIG).unwrap();
        let n = t.log_lines().len();
        t.add_log("2026-12-24 15:00", "hello");
        assert_eq!(t.log_lines().len(), n + 1);
        assert_eq!(t.log_lines().last().unwrap(), &"- [2026-12-24 15:00] hello");
        assert!(!t.description().contains("## Log"));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Task::parse("no front matter").is_err());
        assert!(Task::parse("---\nid: 1\n").is_err());
        assert!(Task::parse("---\nnocolon\n---\n").is_err());
    }
}
