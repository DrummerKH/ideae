//! A project's insights without the window: what ideae saw happen in its
//! tasks (events.rs), what its agents used (tokens.rs), and where each
//! project's files of them are kept. The tab is task/insights.rs; reading
//! them, workspace/insights.rs.

pub mod allow;
pub mod events;
pub mod tokens;

use std::path::{Path, PathBuf};

/// A project's files beside the state, named by a hash of its path.
pub struct Files {
    /// Keys of the findings you hid, a line each.
    pub hidden: PathBuf,
    /// Keys of the findings shown when the tab was last opened.
    pub seen: PathBuf,
    pub events: PathBuf,
    pub tokens: PathBuf,
}

pub fn files(project: &Path) -> Files {
    let name = format!("{:016x}", ideae_core::sessions::hash(project.to_string_lossy().as_bytes()));
    let dir = crate::state::state_dir().join("insights");
    Files {
        hidden: dir.join(format!("{name}.hidden")),
        seen: dir.join(format!("{name}.seen")),
        events: dir.join(format!("{name}.events.jsonl")),
        tokens: dir.join(format!("{name}.tokens.json")),
    }
}

/// A file of keys, a line each. Not for the UI thread.
pub fn keys(file: &Path) -> std::collections::BTreeSet<String> {
    std::fs::read_to_string(file).map(|t| t.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// `event` of the project at `project`, written in its log off the UI thread.
pub fn note(project: &Path, event: events::Event) {
    let file = files(project).events;
    std::thread::spawn(move || events::append(&file, event));
}

/// A finding as its card shows it: with the tasks it was seen in.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub finding: ideae_core::sessions::Finding,
    /// What it cost: a session finding's weight is the tokens it lost.
    pub cost: events::Cost,
    pub tasks: Vec<(PathBuf, String)>,
}

/// What the tab shows, read in the background.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub cards: Vec<Card>,
    /// Transcripts read.
    pub sessions: usize,
    pub charts: tokens::Charts,
    /// What the problems listed cost in all.
    pub lost: events::Cost,
    /// A project on another machine: no transcripts here.
    pub remote: bool,
}

/// The findings of the sessions and ideae's own, the costliest first,
/// those you hid and those with nothing to do left out.
pub fn cards(sessions: Vec<ideae_core::sessions::Finding>, own: Vec<events::Own>, hidden: &std::collections::BTreeSet<String>) -> Vec<Card> {
    let mut cards: Vec<Card> = own.into_iter().map(|o| Card { finding: o.finding, cost: o.cost, tasks: o.tasks }).collect();
    for finding in sessions {
        // The same problem seen by ideae and in the transcripts (a permission waited for): one card, its
        // evidence both's, its cost the larger, not both added.
        if let Some(card) = cards.iter_mut().find(|c| c.finding.key == finding.key) {
            card.cost.tokens = card.cost.tokens.max(finding.weight.into());
            card.finding.lines.extend(finding.lines.into_iter().skip(1));
            continue;
        }
        cards.push(Card { cost: events::Cost { tokens: finding.weight.into(), ..Default::default() }, finding, tasks: Vec::new() });
    }
    cards.retain(|c| !c.finding.actions.is_empty() && !hidden.contains(&c.finding.key));
    cards.sort_by(|a, b| b.cost.score().cmp(&a.cost.score()).then(a.finding.key.cmp(&b.finding.key)));
    cards
}

/// What the cards' problems cost in all.
pub fn lost(cards: &[Card]) -> events::Cost {
    let mut all = events::Cost::default();
    for c in cards {
        all.add(&c.cost);
    }
    all
}

/// Of `keys`, those not among `seen`: the new ones.
pub fn new_since(keys: &[String], seen: &std::collections::BTreeSet<String>) -> usize {
    keys.iter().filter(|k| !seen.contains(*k)).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ideae_core::sessions::{Action, Finding};

    fn finding(key: &str, weight: u64, actions: Vec<Action>) -> Finding {
        Finding { key: key.into(), title: key.into(), lines: Vec::new(), actions, weight, heuristic: false }
    }

    #[test]
    fn cards_go_by_what_they_cost_those_hidden_or_with_nothing_to_do_left_out() {
        let task = || vec![Action::Task { title: "t".into(), prompt: "p".into() }];
        let sessions = vec![finding("cmd:x", 180_000, task()), finding("none", 900_000, Vec::new()), finding("hid", 1, task())];
        let own = vec![events::Own { finding: finding("allow:Bash", 0, vec![Action::Allow { rule: "Bash".into() }]), cost: events::Cost { minutes: 30, ..Default::default() }, tasks: Vec::new() }];
        let mut sessions = sessions;
        sessions.push(finding("allow:Bash", 5_000, vec![Action::Allow { rule: "Bash".into() }]));
        let hidden = ["hid".to_string()].into();
        let cards = cards(sessions, own, &hidden);
        let keys: Vec<&str> = cards.iter().map(|c| c.finding.key.as_str()).collect();
        assert_eq!(keys, ["allow:Bash", "cmd:x"], "30 min waiting weighs more than 180k tokens; the same allow from the transcripts, one card");
        assert_eq!(lost(&cards).label(), "≈185k tokens' worth · 30 min waiting for you");
        assert_eq!(new_since(&["a".into(), "b".into()], &["a".to_string()].into()), 1);
    }
}
