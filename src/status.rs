#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Todo,
    Next,
    Doing,
    /// Work stopped mid-task; the next session reads the log and continues.
    Handover,
    Review,
    Wait,
    Done,
    Cancelled,
}

pub const ALL: [Status; 8] = [
    Status::Todo,
    Status::Next,
    Status::Doing,
    Status::Handover,
    Status::Review,
    Status::Wait,
    Status::Done,
    Status::Cancelled,
];

impl Status {
    pub fn parse(s: &str) -> Result<Status, String> {
        ALL.iter()
            .copied()
            .find(|st| st.as_str() == s)
            .ok_or_else(|| format!("unknown status: {s}"))
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Todo => "todo",
            Status::Next => "next",
            Status::Doing => "doing",
            Status::Handover => "handover",
            Status::Review => "review",
            Status::Wait => "wait",
            Status::Done => "done",
            Status::Cancelled => "cancelled",
        }
    }

    /// The word shown to people; cancelled is displayed as removed.
    pub fn display(&self) -> &'static str {
        match self {
            Status::Cancelled => "removed",
            other => other.as_str(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for st in ALL {
            assert_eq!(Status::parse(st.as_str()), Ok(st));
        }
    }

    #[test]
    fn cancelled_displays_as_removed() {
        assert_eq!(Status::Cancelled.display(), "removed");
        assert_eq!(Status::Done.display(), "done");
    }

    #[test]
    fn unknown_is_error() {
        assert!(Status::parse("bogus").is_err());
        assert!(Status::parse("removed").is_err());
    }
}
