//! A conversation as the model is given it: a file of records, only ever
//! added to. What was said is never changed, so the model's cache and its
//! own thoughts hold; a summary stands for what was before it, going back
//! to a prompt leaves out what came after, and both are records too.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::api::{CallResult, Msg, Picture, Said, Spec, Used};
use super::catalogue::Model;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "r", rename_all = "snake_case")]
pub enum Record {
    /// What it is told first and the tools it has: the same until a summary.
    Begin { system: String, tools: Vec<Spec> },
    /// The model asked from here on.
    Model {
        #[serde(default)]
        provider: String,
        model: String,
        effort: String,
    },
    User {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<Picture>,
        /// The chat's entry it is of; None: said by ideae itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry: Option<u64>,
    },
    Said(Said),
    Results { results: Vec<CallResult> },
    /// Stands for all before it. `used`: what making it took.
    Summary {
        text: String,
        used: Used,
        #[serde(default)]
        entry: Option<u64>,
    },
    /// Back to before the chat's entry `entry`.
    Back { entry: u64 },
    /// Of an answer that broke off with nothing to keep: what it took.
    Spent { used: Used },
}

pub struct History {
    /// None: of a question that leaves nothing behind.
    file: Option<PathBuf>,
    /// Those that hold: what was gone back from is not among them.
    records: Vec<Record>,
    /// All it cost and took, what was gone back from too.
    pub cost: Option<f64>,
    pub priced: bool,
    pub total: Used,
}

/// The conversation as it is asked.
#[derive(Default, Debug, PartialEq)]
pub struct State<'a> {
    pub system: &'a str,
    pub tools: &'a [Spec],
    pub msgs: Vec<Msg>,
    /// Whose, its name, how hard it thinks.
    pub model: Option<(&'a str, &'a str, &'a str)>,
}

/// Before a summary's words: whose they are.
const SUMMARY: &str = "This conversation went on from an earlier part that no longer fits. What it came to, as you summed it up yourself:\n\n";

impl History {
    pub fn file(dir: &Path, session: &str) -> PathBuf {
        let name: String = session.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
        dir.join(format!("own-{name}.jsonl"))
    }

    pub fn open(file: PathBuf) -> History {
        History::open_priced(file, |_, _| None)
    }

    /// `price`: of a provider's model, for what is kept with no cost.
    pub fn open_priced(file: PathBuf, price: impl Fn(&str, &str) -> Option<Model>) -> History {
        let mut history = History::scratch();
        let mut asked = None;
        for mut record in crate::jsonl::read::<Record>(&file) {
            match &mut record {
                Record::Model { provider, model, .. } => asked = price(provider, model),
                Record::Said(Said { used, .. }) | Record::Summary { used, .. } | Record::Spent { used } if used.cost.is_none() => {
                    if let Some(model) = &asked {
                        *used = used.priced(model);
                    }
                }
                _ => {}
            }
            history.take(record);
        }
        // A last line cut short by a crash: the next is not written onto it.
        if std::fs::read(&file).is_ok_and(|b| b.last().is_some_and(|b| *b != b'\n')) {
            let _ = std::fs::OpenOptions::new().append(true).open(&file).and_then(|mut f| std::io::Write::write_all(&mut f, b"\n"));
        }
        history.file = Some(file);
        history.mend();
        history
    }

    pub fn scratch() -> History {
        History { records: Vec::new(), cost: None, priced: true, total: Used::default(), file: None }
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    pub fn add(&mut self, record: Record) -> std::io::Result<()> {
        // No API takes a conversation with a call left open.
        if matches!(record, Record::User { .. } | Record::Said(_)) {
            self.mend();
        }
        // On disk first: what is asked with it is there after a crash.
        if let Some(file) = &self.file {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            private(file);
            crate::jsonl::append(file, &record)?;
        }
        self.take(record);
        Ok(())
    }

    fn take(&mut self, record: Record) {
        match &record {
            Record::Said(Said { used, .. }) | Record::Summary { used, .. } | Record::Spent { used } => self.count(*used),
            _ => {}
        }
        match record {
            Record::Spent { .. } => {}
            Record::Back { entry } => {
                let at = self.records.iter().position(|r| matches!(r, Record::User { entry: Some(e), .. } | Record::Summary { entry: Some(e), .. } if *e >= entry));
                self.records.truncate(at.unwrap_or(self.records.len()));
            }
            record => self.records.push(record),
        }
    }

    fn count(&mut self, used: Used) {
        let t = &mut self.total;
        (t.input, t.cached, t.kept, t.output) = (t.input + used.input, t.cached + used.cached, t.kept + used.kept, t.output + used.output);
        match used.cost {
            Some(cost) => self.cost = Some(self.cost.unwrap_or(0.0) + cost),
            // Part of it has no price: the sum is less than it was.
            None if used != Used::default() => self.priced = false,
            None => {}
        }
    }

    /// Calls that have no result (the run ended with them under way, or it
    /// could not be written) are told so.
    fn mend(&mut self) {
        let Some(Record::Said(said)) = self.records.iter().rev().find(|r| !matches!(r, Record::Model { .. } | Record::Spent { .. })) else { return };
        if said.calls.is_empty() {
            return;
        }
        let _ = self.add(Record::Results { results: cut_off(said) });
    }

    pub fn state(&self) -> State<'_> {
        state(&self.records)
    }

    /// The tokens it took of the model when it last answered; None: not
    /// known since (nothing said yet, or summed up), or never told.
    pub fn held(&self) -> Option<u64> {
        self.records.iter().rev().take_while(|r| !matches!(r, Record::Summary { .. })).find_map(|r| match r {
            Record::Said(said) if said.used.held() > 0 => Some(said.used.held()),
            _ => None,
        })
    }

    /// Roughly the tokens added since the model last answered.
    pub fn since(&self) -> u64 {
        let mut sum = 0;
        for record in self.records.iter().rev() {
            match record {
                Record::Said(said) if said.used.held() > 0 => break,
                // What it stands for is asked no more.
                Record::Summary { .. } => return sum + size(record),
                record => sum += size(record),
            }
        }
        sum
    }

    /// What at its end the model has not used yet: prompts no answer
    /// followed, results it was not shown with the calls they are of. A
    /// summary does not stand for these: they follow it, as they were.
    pub fn unused(&self) -> Vec<Record> {
        let mut last: Vec<Record> = Vec::new();
        for record in self.records.iter().rev() {
            match record {
                Record::Model { .. } | Record::Spent { .. } => {}
                Record::User { .. } => last.push(record.clone()),
                Record::Results { .. } if !last.iter().any(|r| matches!(r, Record::Results { .. })) => last.push(record.clone()),
                Record::Said(said) if matches!(last.last(), Some(Record::Results { .. })) => {
                    // Its tokens are counted already.
                    last.push(Record::Said(Said { used: Used::default(), ..said.clone() }));
                    break;
                }
                _ => break,
            }
        }
        // Results of nobody's: they are what is before them.
        if matches!(last.last(), Some(Record::Results { .. })) {
            last.pop();
        }
        last.reverse();
        last
    }

    /// Roughly the tokens a summary could stand for: all since the one
    /// before, that one too, but for what is not used yet.
    pub fn foldable(&self) -> u64 {
        let messages = self.records.iter().rev().take_while(|r| !matches!(r, Record::Summary { .. })).filter(|r| !matches!(r, Record::Begin { .. }));
        let summary = self.records.iter().rev().find(|r| matches!(r, Record::Summary { .. })).map_or(0, size);
        (messages.map(size).sum::<u64>() + summary).saturating_sub(self.unused().iter().map(size).sum())
    }
}

fn cut_off(said: &Said) -> Vec<CallResult> {
    said.calls.iter().map(|c| CallResult { id: c.id.clone(), text: "It was cut off before its result was known (the agent ended): it may have been done, in part or whole. Look before you do it again.".into(), failed: true, images: Vec::new() }).collect()
}

/// Roughly how many tokens a text is: four Latin letters, one or two of others.
pub fn tokens(text: &str) -> u64 {
    let (mut ascii, mut other) = (0u64, 0u64);
    text.chars().for_each(|c| if c.is_ascii() { ascii += 1 } else { other += 1 });
    ascii / 4 + other * 2 / 3 + 1
}

fn size(record: &Record) -> u64 {
    match record {
        Record::Begin { system, tools } => tokens(system) + tools.iter().map(|t| tokens(&t.about) + tokens(&t.takes.to_string())).sum::<u64>(),
        Record::User { text, images, .. } => tokens(text) + 1500 * images.len() as u64,
        Record::Said(said) => tokens(&said.raw.to_string()).max(tokens(&said.text)),
        Record::Results { results } => results.iter().map(|r| tokens(&r.text) + 1500 * r.images.len() as u64).sum(),
        Record::Summary { text, .. } => tokens(text),
        Record::Model { .. } | Record::Back { .. } | Record::Spent { .. } => 0,
    }
}

pub fn state(records: &[Record]) -> State<'_> {
    let mut state = State::default();
    for record in records {
        // One left open by a run of before, with more said after it.
        if let (Record::User { .. } | Record::Said(_), Some(Msg::Said(said))) = (record, state.msgs.last()) {
            if !said.calls.is_empty() {
                let results = cut_off(said);
                state.msgs.push(Msg::Results(results));
            }
        }
        match record {
            Record::Begin { system, tools } => (state.system, state.tools) = (system, tools),
            Record::Model { provider, model, effort } => state.model = Some((provider, model, effort)),
            Record::User { text, images, .. } => state.msgs.push(Msg::User { text: text.clone(), images: images.clone() }),
            Record::Said(said) => {
                if !said.text.is_empty() || !said.calls.is_empty() {
                    state.msgs.push(Msg::Said(said.clone()));
                }
            }
            Record::Results { results } => state.msgs.push(Msg::Results(results.clone())),
            Record::Summary { text, .. } => state.msgs = vec![Msg::User { text: format!("{SUMMARY}{text}"), images: Vec::new() }],
            Record::Back { .. } | Record::Spent { .. } => {}
        }
    }
    state
}

/// What a conversation holds is the user's alone.
fn private(file: &Path) {
    #[cfg(unix)]
    if !file.exists() {
        use std::os::unix::fs::OpenOptionsExt as _;
        let _ = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(file);
    }
    #[cfg(not(unix))]
    let _ = file;
}

#[cfg(test)]
mod tests {
    use super::super::api::Call;
    use super::*;

    fn user(text: &str, entry: u64) -> Record {
        Record::User { text: text.into(), images: Vec::new(), entry: Some(entry) }
    }

    fn said(text: &str, call: Option<&str>) -> Record {
        let calls = call.map(|id| Call { id: id.into(), name: "shell".into(), args: "{}".into() }).into_iter().collect();
        Record::Said(Said { text: text.into(), calls, used: Used { input: 10, output: 5, cost: Some(0.5), ..Default::default() }, ..Default::default() })
    }

    fn texts(history: &History) -> Vec<String> {
        history.state().msgs.iter().map(|m| match m {
            Msg::User { text, .. } => text.clone(),
            Msg::Said(said) => said.text.clone(),
            Msg::Results(r) => format!("results:{}", r.len()),
        }).collect()
    }

    #[test]
    fn it_goes_back_to_a_prompt_even_over_a_summary() {
        let dir = std::env::temp_dir().join(format!("ideae-own-history-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = History::file(&dir, "s/1");
        let mut history = History::open(file.clone());
        for record in [user("one", 0), said("1", None), user("two", 4), said("2", None), Record::Summary { text: "both".into(), used: Used { cost: Some(1.0), output: 1, ..Default::default() }, entry: None }, user("three", 8), said("3", None)] {
            history.add(record).unwrap();
        }
        assert_eq!(texts(&history), [format!("{SUMMARY}both"), "three".into(), "3".into()]);
        history.add(Record::Back { entry: 4 }).unwrap();
        assert_eq!(texts(&history), ["one", "1"]);
        history.add(user("two again", 4)).unwrap();
        // As it was, read again: what was gone back from cost what it cost.
        let again = History::open(file);
        assert_eq!(texts(&again), ["one", "1", "two again"]);
        assert_eq!((again.cost, again.held()), (Some(2.5), Some(15)));
        // An answer kept with no price, of a model that has one now.
        let file = dir.join("unpriced.jsonl");
        for record in [Record::Model { provider: "p".into(), model: "m".into(), effort: String::new() }, said("1", None), Record::Spent { used: Used { input: 1_000_000, ..Default::default() } }] {
            crate::jsonl::append(&file, &record).unwrap();
        }
        let known = History::open_priced(file.clone(), |provider, model| (provider == "p" && model == "m").then(|| Model { price: Some([2.0; 4]), ..Default::default() }));
        assert_eq!((known.cost, known.priced), (Some(2.5), true));
        assert!(!History::open(file).priced);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_call_cut_off_is_told_so_once() {
        let dir = std::env::temp_dir().join(format!("ideae-own-mend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = History::file(&dir, "s");
        let mut history = History::open(file.clone());
        history.add(user("go", 0)).unwrap();
        history.add(said("", Some("c1"))).unwrap();
        history.add(Record::Spent { used: Used::default() }).unwrap();
        for _ in 0..2 {
            let again = History::open(file.clone());
            assert_eq!(texts(&again), ["go", "", "results:1"]);
        }
        // An answer stopped before a word of it has used nothing of what it was asked.
        let mut again = History::open(file.clone());
        again.add(Record::Spent { used: Used::default() }).unwrap();
        again.add(user("more", 2)).unwrap();
        again.add(Record::Spent { used: Used::default() }).unwrap();
        assert_eq!(again.unused().len(), 3, "the call, its result, the prompt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_torn_line_and_an_open_call_are_no_end_of_it() {
        let dir = std::env::temp_dir().join(format!("ideae-own-torn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = History::file(&dir, "s");
        let mut history = History::open(file.clone());
        history.add(user("first", 0)).unwrap();
        history.add(said("", Some("c1"))).unwrap();
        // Its results were never written, and more was said.
        history.add(user("second", 2)).unwrap();
        assert_eq!(texts(&history), ["first", "", "results:1", "second"]);
        // Cut in the middle of a letter.
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend(&"{\"r\":\"user\",\"text\":\"я".as_bytes()[..22]);
        std::fs::write(&file, &bytes).unwrap();
        let mut again = History::open(file.clone());
        assert_eq!(texts(&again), ["first", "", "results:1", "second"]);
        again.add(user("third", 4)).unwrap();
        assert_eq!(texts(&History::open(file)).last().map(String::as_str), Some("third"));
        let left = [user("a", 0), said("", Some("c1")), user("b", 2)];
        assert_eq!(state(&left).msgs.len(), 4, "one of a build of before is asked whole");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_summary_is_counted_for_what_it_stands_for() {
        let mut h = History::scratch();
        h.add(user("one", 0)).unwrap();
        assert_eq!(h.foldable(), 0);
        h.add(said("", Some("a"))).unwrap();
        h.add(Record::Results { results: vec![CallResult { id: "a".into(), text: "x".repeat(400_000), failed: false, images: Vec::new() }] }).unwrap();
        h.add(user("two", 4)).unwrap();
        assert!(h.since() > 90_000);
        // Not shown to it yet: it is no part of what a summary stands for.
        let unused = h.unused();
        assert_eq!((unused.len(), &unused[2]), (3, &user("two", 4)));
        assert!(h.foldable() < 100);
        h.add(said("seen", None)).unwrap();
        h.add(user("two", 4)).unwrap();
        assert!(h.foldable() > 90_000);
        let pending = h.unused();
        assert_eq!(pending, [user("two", 4)]);
        h.add(Record::Summary { text: "short".into(), used: Used::default(), entry: None }).unwrap();
        for prompt in pending {
            h.add(prompt).unwrap();
        }
        assert!(h.since() < 100, "{}", h.since());
        assert_eq!(h.state().msgs.len(), 2);
        // Back to it: the summary goes too, and what it stood for is there.
        h.add(Record::Back { entry: 4 }).unwrap();
        assert_eq!(h.state().msgs.len(), 3);
    }
}
