//! A conversation with an ACP agent as the app keeps it: what the host
//! made of the agent's updates, and the window's copy of it. The host sends
//! the changes as [`Op`]s; both sides apply them with [`Thread::apply`], and
//! the journal on disk is the same ops, so a thread comes back without the
//! agent replaying it.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Thread {
    /// The agent's session id, once it has one.
    pub session: Option<String>,
    /// The agent's name and version, as it introduced itself.
    pub agent: Option<String>,
    /// What the agent calls the conversation.
    pub title: Option<String>,
    pub entries: Vec<Entry>,
    pub status: Status,
    /// Model, mode, effort and whatever else the agent lets be chosen.
    pub options: Vec<ConfigOption>,
    /// Its slash commands.
    pub commands: Vec<SlashCommand>,
    pub usage: Option<Usage>,
    /// How to sign in, while it waits for that.
    pub auth: Vec<AuthMethod>,
    /// Prompts sent while it worked, sent one by one when it is done.
    pub queued: Vec<Prompt>,
    /// Those wait for you: its turn was stopped, or failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Of those held, the first few that do not wait: written since, they
    /// go as soon as the agent can take them.
    #[serde(skip_serializing_if = "is_zero")]
    pub going: usize,
    /// What is known of each prompt's turn, by the prompt's index.
    #[serde(with = "pairs", skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub turns: std::collections::BTreeMap<usize, Turn>,
    /// Who answers its permission questions ([`super::policy::Policy`]).
    pub policy: String,
    /// It takes images in a prompt.
    pub images: bool,
    /// It hears a prompt in the midst of its turn, and can forget the
    /// conversation from a prompt on: ideae's own agent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub steers: bool,
    /// Told to it in the midst of its turn, not heard yet: each is put in
    /// the conversation where it is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub telling: Vec<Prompt>,
    /// Whom ideae's own agent asked last ([`crate::own::Connection::whom`]):
    /// what was chosen here holds for them alone.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub whom: String,
    /// The files as they were before a prompt (or before they were put
    /// back, for a notice of that): a git tree, by the entry's index.
    /// Kept as pairs: a map's number keys are text in JSON, which serde
    /// does not read back inside a tagged op.
    #[serde(with = "pairs")]
    pub checkpoints: std::collections::BTreeMap<usize, String>,
    /// Sessions the agent started for parts of its work (ACP's `subagent_update`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ChildInfo>,
}

/// A prompt as it was written: its words, the files it mentions, its pictures.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(from = "PromptRead")]
pub struct Prompt {
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<std::path::PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Picture>,
}

/// As a build of before wrote it too: its words alone.
#[derive(Deserialize)]
#[serde(untagged)]
enum PromptRead {
    Text(String),
    Whole {
        text: String,
        #[serde(default)]
        files: Vec<std::path::PathBuf>,
        #[serde(default)]
        images: Vec<Picture>,
    },
}

impl From<PromptRead> for Prompt {
    fn from(read: PromptRead) -> Self {
        match read {
            PromptRead::Text(text) => Prompt { text, ..Default::default() },
            PromptRead::Whole { text, files, images } => Prompt { text, files, images },
        }
    }
}

/// A picture sent with a prompt, kept by the host in a file beside the journal.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Picture {
    pub mime: String,
    pub path: String,
}

/// A prompt's turn: what went with the prompt, and how long it took.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Turn {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<std::path::PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Picture>,
    /// Milliseconds since 1970; `ended` None while it runs.
    pub started: u64,
    pub ended: Option<u64>,
    /// Of that, how long its questions waited for you.
    pub waited: u64,
    /// It ended without the agent done with it: an error, the agent gone.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// The files that differ at its end from before it; None: not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<Changed>,
}

/// What a turn changed in the worktree, by whatever means.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Changed {
    pub files: Vec<FileChange>,
    /// So many more than are listed.
    pub more: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FileChange {
    /// 'A' new, 'M' changed, 'D' deleted.
    pub status: char,
    /// From the worktree.
    pub file: String,
    pub added: u32,
    pub removed: u32,
}

/// A subagent's session, as its agent announced it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ChildInfo {
    pub id: String,
    pub title: Option<String>,
    pub about: Option<String>,
    /// `running`, `idle`, `requires_action`, `unknown`.
    pub state: String,
    /// Where the host keeps what it says and does.
    pub transcript: String,
    /// The subagent that started it, when one did.
    pub parent: Option<String>,
}

mod pairs {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<S: Serializer, T: Serialize>(map: &BTreeMap<usize, T>, s: S) -> Result<S::Ok, S::Error> {
        map.iter().collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<BTreeMap<usize, T>, D::Error> {
        Ok(Vec::<(usize, T)>::deserialize(d)?.into_iter().collect())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub enum Status {
    /// The agent is being started, or its session opened.
    #[default]
    Starting,
    /// Waiting for a first prompt.
    Idle,
    Working,
    /// A tool call waits for permission.
    Asking,
    /// Its turn ended.
    Done,
    /// It wants to be signed in first.
    SignIn,
    /// The program ended: with what it said last, if anything.
    Exited(Option<String>),
}

impl Status {
    pub fn live(&self) -> bool {
        !matches!(self, Status::Exited(_))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "t")]
pub enum Entry {
    User { text: String },
    Agent { text: String },
    Thought { text: String },
    Tool(Tool),
    Plan { items: Vec<PlanItem> },
    /// What the app has to say: an error, a decision taken for the user.
    Notice { text: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Tool {
    pub id: String,
    pub title: String,
    /// What it is about, where its title does not say: the file, the words
    /// looked for, the command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// read, edit, delete, move, search, execute, think, fetch, other.
    pub kind: String,
    /// pending, in_progress, completed, failed.
    pub status: String,
    pub locations: Vec<Location>,
    pub diffs: Vec<Diff>,
    /// Text it gave back, its end kept when long.
    pub output: String,
    /// While it waits for an answer.
    pub permission: Option<Permission>,
    /// The agent's model is asked whether it may run.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub judging: bool,
    /// How the question was answered, and by whom.
    pub decided: Option<String>,
    /// The command it runs through the app (`terminal/*`), shown live.
    pub terminal: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Location {
    pub path: String,
    pub line: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Diff {
    pub path: String,
    /// None: a new file.
    pub old: Option<String>,
    pub new: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Permission {
    /// The host's number for the question, to answer it by.
    pub request: u64,
    pub options: Vec<PermissionOption>,
    /// What "always" would let through in this project, as rules
    /// ([`super::policy::always_for`]); empty: nothing narrow enough.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub always: Vec<String>,
    /// Why you are asked, where that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// When it is declined unanswered, in ms since the epoch; None: it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    /// allow_once, allow_always, reject_once, reject_always.
    pub kind: String,
}

impl PermissionOption {
    pub fn allows(&self) -> bool {
        self.kind.starts_with("allow")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlanItem {
    pub text: String,
    /// pending, in_progress, completed.
    pub status: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct ConfigOption {
    pub id: String,
    pub name: String,
    /// model, mode, thought_level, or another the agent made up.
    pub category: String,
    pub current: String,
    pub values: Vec<OptionValue>,
    /// An older agent's modes or models (`session/set_mode`,
    /// `session/set_model`), not a config option of its own.
    pub legacy: Option<String>,
}

impl ConfigOption {
    pub fn current_name(&self) -> &str {
        self.values.iter().find(|v| v.value == self.current).map_or(self.current.as_str(), |v| v.name.as_str())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OptionValue {
    pub value: String,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Usage {
    /// Tokens in its context now, and how many fit.
    pub used: u64,
    pub size: u64,
    /// What the session cost, as the agent says, rounded: what a build of
    /// before reads, and all that it wrote. Read it with [`Usage::price`].
    pub cost: Option<String>,
    /// The same as the agent tells it, and in what (`USD`, `credits`).
    pub amount: Option<f64>,
    pub currency: Option<String>,
    /// Dollars the session cost since ideae has it: what the agent's own
    /// count grew by, one it began anew added to what was.
    pub spent: Option<f64>,
    /// Dollars Auto's checks of commands cost, beside the session's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<f64>,
    /// Tokens of the last turn, and of the session: the agent's running
    /// total where it keeps one (`total_told`), else its turns' added up.
    pub turn: Option<Tokens>,
    pub session: Option<Tokens>,
    pub total_told: bool,
}

pub use crate::transcript::Usage as Tokens;

impl Usage {
    /// What the session cost and in what, as its agent estimates it.
    pub fn price(&self) -> Option<(f64, &str)> {
        if let Some(amount) = self.amount {
            return Some((amount, self.currency.as_deref().unwrap_or("USD")));
        }
        let cost = self.cost.as_deref()?.trim();
        match cost.strip_prefix('$') {
            Some(usd) => Some((usd.parse().ok()?, "USD")),
            None => cost.split_once(' ').and_then(|(amount, currency)| Some((amount.parse().ok()?, currency))),
        }
    }

    /// The price in words, Auto's checks in it; None for none, or for nothing: a model that is
    /// free and one whose price the agent does not know are told alike.
    pub fn priced(&self) -> Option<String> {
        let checks = self.checks.unwrap_or(0.);
        let (amount, currency) = self.price().map(|(amount, currency)| (if currency == "USD" { amount + checks } else { amount }, currency))?;
        (amount > 0.).then(|| super::money(amount, currency))
    }

    pub fn usd(&self) -> Option<f64> {
        self.price().filter(|(_, currency)| *currency == "USD").map(|(amount, _)| amount)
    }

    /// What of its cost counts as spent, in dollars.
    pub fn dollars(&self) -> Option<f64> {
        self.spent.or_else(|| self.usd())
    }
}

/// An ACP agent's token counts, each kind apart. Agents differ in whether
/// the cache is a part of the input and thoughts of the output (the
/// protocol's draft says so; most count them beside): their total tells.
/// None when there is nothing, or a total alone.
pub fn acp_tokens(usage: &serde_json::Value) -> Option<Tokens> {
    let n = |key: &str| usage.get(key).and_then(serde_json::Value::as_u64);
    let (input, output) = (n("inputTokens").unwrap_or(0), n("outputTokens").unwrap_or(0));
    let (read, write, thought) = (n("cachedReadTokens").unwrap_or(0), n("cachedWriteTokens").unwrap_or(0), n("thoughtTokens").unwrap_or(0));
    let cache = read.saturating_add(write);
    let sum = |parts: &[u64]| parts.iter().fold(0u64, |all, n| all.saturating_add(*n));
    let (within, beside) = match n("totalTokens") {
        Some(total) if total == sum(&[input, output]) => (true, false),
        Some(total) if total == sum(&[input, output, cache]) => (false, false),
        Some(total) if total == sum(&[input, output, cache, thought]) => (false, true),
        Some(total) if total == sum(&[input, output, thought]) => (true, true),
        _ => (cache <= input, false),
    };
    let tokens = Tokens {
        input: if within { input.saturating_sub(cache) } else { input },
        output: if beside { output.saturating_add(thought) } else { output },
        cache_read: read,
        cache_write: write,
        cache_write_1h: 0,
    };
    (!tokens.is_empty()).then_some(tokens)
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AuthMethod {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Run in a terminal: the agent's program with these arguments.
    pub terminal: Option<Vec<String>>,
}

/// A change to a thread.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op")]
pub enum Op {
    Reset { thread: Box<Thread> },
    Push { entry: Entry },
    /// More text for the message, thought or prompt at `ix`.
    Append { ix: usize, text: String },
    Set { ix: usize, entry: Entry },
    Status { status: Status },
    Session { id: String },
    Agent { name: String },
    Title { title: String },
    Options { options: Vec<ConfigOption> },
    Choose { id: String, value: String },
    Commands { commands: Vec<SlashCommand> },
    Usage { usage: Usage },
    Auth { methods: Vec<AuthMethod> },
    Queued { prompts: Vec<Prompt> },
    Held {
        held: bool,
        #[serde(default, skip_serializing_if = "is_zero")]
        going: usize,
    },
    Turn { ix: usize, turn: Turn },
    Policy { policy: String },
    Images { yes: bool },
    Steers { yes: bool },
    Telling { prompts: Vec<Prompt> },
    Whom { whom: String },
    /// Entry `ix` and all after it, gone.
    Cut { ix: usize },
    Checkpoint { ix: usize, tree: String },
    /// A subagent's session announced, or what is known of it changed.
    Child { child: ChildInfo },
}

impl Thread {
    pub fn apply(&mut self, op: Op) {
        match op {
            Op::Reset { thread } => *self = *thread,
            Op::Push { entry } => self.entries.push(entry),
            Op::Append { ix, text } => {
                if let Some(Entry::User { text: t } | Entry::Agent { text: t } | Entry::Thought { text: t }) = self.entries.get_mut(ix) {
                    t.push_str(&text);
                }
            }
            Op::Set { ix, entry } => {
                if let Some(at) = self.entries.get_mut(ix) {
                    *at = entry;
                }
            }
            Op::Status { status } => self.status = status,
            Op::Session { id } => self.session = Some(id),
            Op::Agent { name } => self.agent = Some(name),
            Op::Title { title } => self.title = Some(title),
            Op::Options { options } => self.options = options,
            Op::Choose { id, value } => {
                if let Some(option) = self.options.iter_mut().find(|o| o.id == id) {
                    option.current = value;
                }
            }
            Op::Commands { commands } => self.commands = commands,
            Op::Usage { usage } => self.usage = Some(usage),
            Op::Auth { methods } => self.auth = methods,
            Op::Queued { prompts } => self.queued = prompts,
            Op::Held { held, going } => (self.held, self.going) = (held, going),
            Op::Turn { ix, turn } => {
                self.turns.insert(ix, turn);
            }
            Op::Policy { policy } => self.policy = policy,
            Op::Images { yes } => self.images = yes,
            Op::Steers { yes } => self.steers = yes,
            Op::Telling { prompts } => self.telling = prompts,
            Op::Whom { whom } => self.whom = whom,
            Op::Cut { ix } => {
                self.entries.truncate(ix);
                self.turns.split_off(&ix);
                self.checkpoints.split_off(&ix);
            }
            Op::Checkpoint { ix, tree } => {
                self.checkpoints.insert(ix, tree);
            }
            Op::Child { child } => match self.children.iter_mut().find(|c| c.id == child.id) {
                Some(known) => *known = child,
                None => self.children.push(child),
            },
        }
    }

    /// What the agent said last in its last turn: for notifications and
    /// for the next agent told where the work stands.
    pub fn last_said(&self) -> Option<&str> {
        let last_prompt = self.entries.iter().rposition(|e| matches!(e, Entry::User { .. })).unwrap_or(0);
        self.entries[last_prompt..].iter().rev().find_map(|e| match e {
            Entry::Agent { text } if !text.trim().is_empty() => Some(text.as_str()),
            _ => None,
        })
    }

    /// The tool call that waits for an answer.
    pub fn asking(&self) -> Option<&Tool> {
        self.entries.iter().rev().find_map(|e| match e {
            Entry::Tool(tool) if tool.permission.is_some() => Some(tool),
            _ => None,
        })
    }

    pub fn option(&self, category: &str) -> Option<&ConfigOption> {
        self.options.iter().find(|o| o.category == category)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_make_the_same_thread_on_both_sides() {
        let ops = vec![
            Op::Session { id: "s1".into() },
            Op::Push { entry: Entry::User { text: "fix it".into() } },
            Op::Status { status: Status::Working },
            Op::Push { entry: Entry::Agent { text: "Look".into() } },
            Op::Append { ix: 1, text: "ing.".into() },
            Op::Push { entry: Entry::Tool(Tool { id: "t".into(), title: "Edit a.rs".into(), status: "pending".into(), ..Default::default() }) },
            Op::Set { ix: 2, entry: Entry::Tool(Tool { id: "t".into(), title: "Edit a.rs".into(), status: "completed".into(), ..Default::default() }) },
            Op::Push { entry: Entry::Agent { text: "Done.".into() } },
            Op::Status { status: Status::Done },
        ];
        let (mut a, mut b) = (Thread::default(), Thread::default());
        for op in ops {
            let wire = serde_json::to_string(&op).unwrap();
            a.apply(op);
            b.apply(serde_json::from_str(&wire).unwrap());
        }
        assert_eq!(a, b);
        assert_eq!(a.last_said(), Some("Done."));
        assert!(matches!(&a.entries[1], Entry::Agent { text } if text == "Looking."));
        let copy = serde_json::to_string(&Op::Reset { thread: Box::new(a.clone()) }).unwrap();
        let mut c = Thread::default();
        c.apply(serde_json::from_str(&copy).unwrap());
        assert_eq!(c, a);
        // Checkpoints too, in a snapshot as in an op.
        a.apply(Op::Checkpoint { ix: 0, tree: "abc".into() });
        let copy = serde_json::to_string(&Op::Reset { thread: Box::new(a.clone()) }).unwrap();
        let mut d = Thread::default();
        d.apply(serde_json::from_str(&copy).unwrap());
        assert_eq!(d.checkpoints.get(&0).map(String::as_str), Some("abc"));
    }

    /// The cache within the input or beside it, thoughts within the output
    /// or beside it: told by the total.
    #[test]
    fn tokens_as_each_agent_counts_them() {
        use serde_json::json;
        let of = |v| acp_tokens(&v).map(|t| (t.input, t.cache_read, t.cache_write, t.output));
        let opencode = json!({ "inputTokens": 19140, "outputTokens": 157, "totalTokens": 39553, "cachedReadTokens": 20256 });
        assert_eq!(of(opencode), Some((19140, 20256, 0, 157)));
        assert_eq!(of(json!({ "inputTokens": 10, "outputTokens": 5, "thoughtTokens": 7, "totalTokens": 52, "cachedReadTokens": 30 })), Some((10, 30, 0, 12)));
        assert_eq!(of(json!({ "inputTokens": 10, "outputTokens": 9, "thoughtTokens": 7, "totalTokens": 49, "cachedReadTokens": 20, "cachedWriteTokens": 10 })), Some((10, 20, 10, 9)));
        assert_eq!(of(json!({ "inputTokens": 100, "outputTokens": 9, "totalTokens": 109, "cachedReadTokens": 80 })), Some((20, 80, 0, 9)), "a part of the input");
        assert_eq!(of(json!({ "inputTokens": 100, "outputTokens": 9, "cachedReadTokens": null })), Some((100, 0, 0, 9)));
        assert_eq!(of(json!({ "inputTokens": 0, "outputTokens": 0, "totalTokens": 0 })), None);
        assert_eq!(of(json!({ "totalTokens": 7 })), None, "of what kind, it does not say");
        assert_eq!(of(json!(null)), None);
    }

    #[test]
    fn what_is_cut_takes_its_turn_and_checkpoint_along() {
        let mut thread = Thread::default();
        for ix in 0..3 {
            thread.apply(Op::Push { entry: Entry::User { text: ix.to_string() } });
            thread.apply(Op::Turn { ix, turn: Turn::default() });
            thread.apply(Op::Checkpoint { ix, tree: ix.to_string() });
        }
        thread.apply(Op::Cut { ix: 1 });
        assert_eq!((thread.entries.len(), thread.turns.len(), thread.checkpoints.len()), (1, 1, 1));
        thread.apply(Op::Cut { ix: 9 });
        assert_eq!(thread.entries.len(), 1);
    }

    /// Prompts queued by a build of before were their words alone.
    #[test]
    fn a_queue_of_before_is_read() {
        let mut thread = Thread::default();
        thread.apply(serde_json::from_str(r#"{"op":"Queued","prompts":["then this",{"text":"and that","files":["/w/a.rs"]}]}"#).unwrap());
        assert_eq!(thread.queued, [Prompt { text: "then this".into(), ..Default::default() }, Prompt { text: "and that".into(), files: vec!["/w/a.rs".into()], ..Default::default() }]);
        thread.apply(Op::Turn { ix: 3, turn: Turn { started: 5, failed: true, ..Default::default() } });
        let copy: Thread = serde_json::from_str(&serde_json::to_string(&thread).unwrap()).unwrap();
        assert_eq!(copy, thread);
    }

    #[test]
    fn a_price_is_not_rounded_away_and_one_of_before_is_read() {
        let of_before: Usage = serde_json::from_str(r#"{"used":1,"size":2,"cost":"$0.42"}"#).unwrap();
        assert_eq!((of_before.usd(), of_before.dollars(), of_before.priced().as_deref()), (Some(0.42), Some(0.42), Some("$0.42")));
        let euro = Usage { cost: Some("0.42 EUR".into()), ..Usage::default() };
        assert_eq!((euro.usd(), euro.priced().as_deref()), (None, Some("0.42 EUR")));
        let small = Usage { cost: Some("$0.00".into()), amount: Some(0.0013), currency: Some("USD".into()), ..Usage::default() };
        assert_eq!((small.usd(), small.priced().as_deref()), (Some(0.0013), Some("<$0.01")));
        let checked = |amount, currency: &str| Usage { amount: Some(amount), currency: Some(currency.into()), checks: Some(0.05), ..Usage::default() }.priced();
        assert_eq!((checked(0.42, "USD").as_deref(), checked(0.42, "EUR").as_deref()), (Some("$0.47"), Some("0.42 EUR")));
        assert_eq!(Usage { cost: Some("$0.00".into()), ..Usage::default() }.priced(), None);
    }
}
