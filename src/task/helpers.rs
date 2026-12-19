//! Small things the task's files share: a URL's origin, what became of a message, a size in words.

/// `http://localhost:3100` of `http://localhost:3100/users?page=2`.
pub(super) fn origin(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |at| at + 3);
    let end = url[after_scheme..].find(['/', '?', '#']).map_or(url.len(), |at| after_scheme + at);
    &url[..end]
}

/// What became of a message to an agent.
#[derive(Clone, Copy, PartialEq)]
pub enum Told {
    Now,
    /// When its turn ends.
    Later,
    /// It is not up.
    Not,
}

impl Told {
    /// Of a message handed over by a button ([`super::TaskView::hand_to_agent`]).
    pub(crate) fn said(self) -> &'static str {
        match self {
            Told::Now => "sent to the agent",
            Told::Later => "sent to the agent when it is ready",
            Told::Not => "not sent: the agent is not running",
        }
    }
}

pub(crate) fn human_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}
