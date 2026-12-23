//! What a task's agent session has used, from its transcript (Claude Code's
//! in `~/.claude/projects`; others through their adapter): shown when the
//! pointer rests on the agent's tab.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

/// The agent's latest answer, in its own words: what it says it did. Read
/// on from where the last read of the transcript ended.
pub fn last_answer(path: &Path) -> Option<String> {
    with_tail(path, |tail| tail.answer.latest()).flatten()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub model: String,
    /// What the latest answer had in context: its input, cached or not.
    pub context: u64,
    /// The whole session.
    pub input: u64,
    pub cache_read: u64,
    pub output: u64,
    pub answers: u32,
    /// What the answers of the last day took: input not read from the
    /// cache, and output.
    pub recent: u64,
    /// When the oldest of those leaves the day (epoch seconds), 0 with none: from then `recent` is read again,
    /// though the transcript is not written to.
    pub recent_ages: u64,
    /// The agent profile whose transcript it was read from: its tokens and limits told under its name, whatever
    /// agent the task has gone on with since.
    pub profile: String,
    /// The model's context window, when the agent tells it; else guessed
    /// from the model (`window()`).
    pub window: u64,
    /// The session's cost in USD, as the agent estimates it.
    pub cost: Option<f64>,
    /// The account's limits as the agent last told them, and when.
    pub limits: Vec<crate::meter::Limit>,
    pub limits_at: u64,
    /// The plan its agent last gave in it, each step's text and status:
    /// for an agent whose plan comes no other way (Codex's update_plan).
    pub plan: Option<Vec<(String, String)>>,
}

impl Usage {
    /// The session so far, what was read from the cache again not counted.
    pub fn spent(&self) -> u64 {
        self.input + self.output
    }

    /// The context window: the one the agent told, else that of its model.
    pub fn window(&self) -> u64 {
        match self.window {
            0 => guessed_window(&self.model, self.context),
            told => told,
        }
    }

    /// Whether the window is the agent's word, not a guess.
    pub fn window_told(&self) -> bool {
        self.window > 0
    }

    pub fn fill(&self) -> f32 {
        let window = self.window();
        (self.context as f32 / window as f32).min(1.)
    }
}

/// The context window of a model by its id (`claude-opus-4-6`,
/// `us.anthropic.claude-sonnet-4-5-v1`, `claude-3-5-haiku-20241022`), for a
/// session that does not tell it: a million for every Claude model after the
/// ones named here, so a new one needs no change. Opus 4.6 and Sonnet 4 have
/// a million only when chosen so (`[1m]`), which the id that answered does
/// not say: theirs is the smaller window until the context holds more.
/// Another's model: 200k, or a million once it holds more.
pub fn guessed_window(model: &str, context: u64) -> u64 {
    let small = || if context > 200_000 || model.contains("[1m]") { 1_000_000 } else { 200_000 };
    let Some(at) = model.find("claude-") else { return small() };
    let mut words = model.get(at + "claude-".len()..).unwrap_or_default().split(['-', '@', '.', '[', ':']);
    let family = words.next().unwrap_or_default();
    // The ids of before put the version first: `claude-3-5-sonnet`.
    // So did `claude-v2` (Bedrock's `anthropic.claude-v2:1`).
    let old = family.chars().next().is_some_and(|c| c.is_ascii_digit()) || family == "instant" || family.strip_prefix('v').is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
    if old {
        return small();
    }
    // A date (`20250514`) or a revision (`v1`) is no part of the version.
    let numbers: Vec<u32> = words.take_while(|w| w.len() <= 2).map_while(|w| w.parse().ok()).collect();
    let version = (numbers.first().copied().unwrap_or(0), numbers.get(1).copied().unwrap_or(0));
    match family {
        "opus" if version <= (4, 6) => small(),
        "sonnet" | "haiku" if version < (5, 0) => small(),
        _ => 1_000_000,
    }
}

/// What was read of a transcript so far: a session only grows, so the next
/// read takes up where this one ended.
#[derive(Default)]
struct Tail {
    /// Up to where whole lines were read.
    file: ideae_core::jsonl::Followed,
    /// A message is written again as it grows: the last copy of each counts.
    answers: HashMap<String, (u64, u64, u64, u64)>,
    context: u64,
    model: String,
    used: u64,
    answer: ideae_core::transcript::LastAnswer,
}

/// The transcripts read lately, by path. A few bytes per answer; the ones
/// not asked about for longest make room.
static TAILS: std::sync::Mutex<Option<HashMap<PathBuf, Tail>>> = std::sync::Mutex::new(None);
static READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const TAILS_KEPT: usize = 48;

impl Tail {
    fn take(&mut self, line: &[u8]) {
        if memchr(line, b"\"usage\"").is_none() && memchr(line, b"\"assistant\"").is_none() {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
        self.answer.take(&v);
        let Some(answer) = ideae_core::transcript::answer(&v) else { return };
        let u = answer.usage;
        self.answers.insert(answer.id.to_string(), (u.input + u.cache_write, u.cache_read, u.output, answer.at.unwrap_or(0)));
        self.context = u.input + u.cache_write + u.cache_read;
        if let Some(model) = answer.model {
            self.model = model.to_string();
        }
    }

    fn usage(&self) -> Usage {
        let mut usage = Usage { model: self.model.clone(), context: self.context, answers: self.answers.len() as u32, ..Usage::default() };
        let day_ago = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |now| now.as_secs().saturating_sub(86_400));
        for (input, read, output, at) in self.answers.values() {
            usage.input += input;
            usage.cache_read += read;
            usage.output += output;
            if *at >= day_ago {
                usage.recent += input + output;
                usage.recent_ages = if usage.recent_ages == 0 { at + 86_401 } else { usage.recent_ages.min(at + 86_401) };
            }
        }
        usage
    }
}

fn memchr(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|window| window == needle)
}

/// What a session has used. Slow for a long one the first time only: not
/// for the UI thread.
pub fn read(path: &Path) -> Option<Usage> {
    with_tail(path, Tail::usage)
}

fn with_tail<T>(path: &Path, what: impl FnOnce(&Tail) -> T) -> Option<T> {
    use ideae_core::jsonl::Line;
    let mut tail = TAILS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).remove(path).unwrap_or_default();
    let mut file = tail.file;
    file.read_on(path, |line| match line {
        Line::Anew => tail = Tail::default(),
        Line::Whole(line) => tail.take(line),
    })
    .ok()?;
    tail.file = file;
    let usage = what(&tail);
    tail.used = READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut tails = TAILS.lock().unwrap_or_else(|e| e.into_inner());
    let tails = tails.get_or_insert_with(HashMap::new);
    tails.insert(path.to_path_buf(), tail);
    while tails.len() > TAILS_KEPT {
        let Some(oldest) = tails.iter().min_by_key(|(_, tail)| tail.used).map(|(path, _)| path.clone()) else { break };
        tails.remove(&oldest);
    }
    Some(usage)
}

pub fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{:.0}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
    }
}

/// What a chat's agent told of its use: what it did not is not there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatUsage {
    pub model: Option<String>,
    pub told: ideae_core::acp::thread::Usage,
}

impl ChatUsage {
    pub fn of(thread: &ideae_core::acp::thread::Thread) -> Self {
        ChatUsage { model: thread.option("model").map(|o| o.current_name().to_string()), told: thread.usage.clone().unwrap_or_default() }
    }

    /// Of a chat with no agent running, from its journal. Not for the UI thread.
    fn kept(root: &Path, tag: Option<&str>) -> Option<Self> {
        let journal = crate::hostfs::read(&crate::acp::journal_found(root, tag)).ok()?;
        let mut thread = ideae_core::acp::thread::Thread::default();
        for op in String::from_utf8_lossy(&journal).lines().filter_map(|line| serde_json::from_str(line).ok()) {
            thread.apply(op);
        }
        Some(Self::of(&thread))
    }

    /// Its context is nearly full.
    pub fn full(&self) -> bool {
        self.told.size > 0 && self.told.used.saturating_mul(10) >= self.told.size.saturating_mul(9)
    }

    /// In a few words, under its chat: `10k / 1M · $0.03`.
    pub fn line(&self) -> Option<String> {
        let u = &self.told;
        let context = match (u.used, u.size) {
            (0, 0) => u.session.map(|t| format!("{} tokens", tokens(t.shown()))),
            (used, 0) => Some(tokens(used)),
            (used, size) => Some(format!("{} / {}", tokens(used), tokens(size))),
        };
        let parts: Vec<String> = context.into_iter().chain(u.priced()).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// Each thing it told, with its name; `agent`: who says so.
    pub fn rows(&self, agent: &str) -> Vec<(&'static str, String)> {
        let u = &self.told;
        let kinds = |t: &ideae_core::acp::thread::Tokens| {
            let mut said = format!("in {}", tokens(t.input));
            if t.cache_read > 0 {
                said.push_str(&format!(" · cache read {}", tokens(t.cache_read)));
            }
            if t.cache_write > 0 {
                said.push_str(&format!(" · cache write {}", tokens(t.cache_write)));
            }
            format!("{said} · out {}", tokens(t.output))
        };
        let context = match (u.used, u.size) {
            (0, 0) => None,
            (used, 0) => Some(format!("{} tokens", tokens(used))),
            (used, size) => Some(format!("{} of {} tokens", tokens(used), tokens(size))),
        };
        let cost = match u.priced() {
            Some(cost) => {
                let checks = u.checks.filter(|c| *c > 0. && u.usd().is_some()).map(|c| format!(", {} of it Auto's checks of commands", ideae_core::acp::money(c, "USD")));
                Some(format!("{cost}, as {agent} estimates it{}", checks.unwrap_or_default()))
            }
            None => u.price().map(|_| format!("none told by {agent}: a free model, or a price it does not know")),
        };
        let used = [("In context", context), ("Last turn", u.turn.as_ref().map(kinds)), ("Session", u.session.as_ref().map(kinds)), ("Cost", cost)];
        let used: Vec<_> = used.into_iter().filter_map(|(name, said)| Some((name, said?))).collect();
        if used.is_empty() {
            return used;
        }
        self.model.clone().filter(|m| !m.is_empty()).map(|m| ("Model", m)).into_iter().chain(used).collect()
    }
}

/// Whose use a tooltip tells: a task's agent, by its transcript or its chat.
#[derive(Clone)]
pub struct Asked {
    pub root: PathBuf,
    pub who: Option<crate::agents::SessionRef>,
    /// Its question's tag, none for the main agent.
    pub tag: Option<String>,
    pub chat: Option<WeakEntity<crate::task::ChatView>>,
}

/// What was read of it.
enum Read {
    Session(Usage),
    Chat(ChatUsage),
}

/// The tooltip: reads the transcript off the UI thread.
pub struct UsageTooltip {
    usage: Option<Option<Read>>,
    /// A chat open: told as it is now.
    chat: Option<WeakEntity<crate::task::ChatView>>,
    /// The agent's name, and whether its adapter can tell.
    agent: String,
    tells: bool,
    _read: Task<()>,
}

impl UsageTooltip {
    pub fn new(asked: Asked, cx: &mut Context<Self>) -> Self {
        let Asked { root, who, tag, chat } = asked;
        let agent = who.as_ref().map_or_else(|| "the agent".to_string(), |w| w.profile.name.clone());
        let acp = who.as_ref().is_some_and(|w| w.profile.acp);
        let tells = acp || who.as_ref().is_some_and(|w| w.profile.adapter().tells_usage());
        let open = chat.is_some();
        let read = cx.spawn(async move |this, cx| {
            if open {
                return;
            }
            let usage = cx
                .background_spawn(async move {
                    if acp {
                        return ChatUsage::kept(&root, tag.as_deref()).map(Read::Chat);
                    }
                    who.and_then(|who| who.usage(&root)).map(|(_, usage)| Read::Session(usage))
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                t.usage = Some(usage);
                cx.notify();
            });
        });
        Self { usage: None, chat, agent, tells, _read: read }
    }
}

impl Render for UsageTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let row = |name: &str, value: String| {
            gpui_kit::component::h_flex()
                .gap_3()
                .child(div().w(px(110.)).text_color(muted).child(name.to_string()))
                .child(value)
        };
        let chat_rows = |told: &ChatUsage| {
            let rows = told.rows(&self.agent);
            if rows.is_empty() {
                return v_flex().child(format!("{} has not told yet what it used.", self.agent));
            }
            v_flex()
                .gap_0p5()
                .children(rows.into_iter().map(|(name, said)| row(name, said)))
                .when(told.full(), |body| {
                    body.child(div().max_w(px(360.)).pt_1().text_color(cx.theme().warning).child("Its context is nearly full: each turn costs more, and the agent may forget the start. /compact, if it has it, sums it up; or carry the task on in a new session."))
                })
        };
        let open = self.chat.as_ref().map(|chat| chat.upgrade().map(|chat| chat.read(cx).used()).unwrap_or_default());
        let body = match &self.usage {
            _ if open.is_some() => chat_rows(&open.unwrap_or_default()),
            Some(Some(Read::Chat(told))) => chat_rows(told),
            None => v_flex().child("Reading the session…"),
            Some(None) if !self.tells => v_flex().child(format!("{} does not tell ideae what it used.", self.agent)),
            Some(None) => v_flex().child(format!("No session of {} here yet.", self.agent)),
            Some(Some(Read::Session(u))) => v_flex()
                .gap_0p5()
                .child(row("Model", if u.model.is_empty() { "?".into() } else { u.model.clone() }))
                .child(row("In context", format!("{} of {} tokens{}", tokens(u.context), tokens(u.window()), if u.window_told() { "" } else { " (window guessed from the model)" })))
                .child(row("Answers", u.answers.to_string()))
                .child(row("Input", format!("{} (+{} from cache)", tokens(u.input), tokens(u.cache_read))))
                .child(row("Output", tokens(u.output)))
                .children(u.cost.map(|usd| row("Cost", format!("${usd:.2}, as {} estimates it", self.agent)))),
        };
        div()
            .p_2()
            .text_xs()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .rounded_md()
            .shadow_md()
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{last_answer, read};

    /// Under a chat and in its tooltip: only what its agent told, a cost
    /// under a cent not as none, one of nothing not as a price.
    #[test]
    fn what_a_chat_agent_told() {
        use super::ChatUsage;
        use ideae_core::acp::thread::{Tokens, Usage};
        let of = |told: Usage| ChatUsage { model: Some("GLM 5".into()), told };
        assert_eq!(of(Usage::default()).line(), None);
        assert!(of(Usage::default()).rows("OC").is_empty(), "a model alone says nothing of its use");
        let turn = Tokens { input: 19_140, output: 157, cache_read: 20_256, ..Tokens::default() };
        let told = of(Usage { used: 9972, size: 1_048_576, amount: Some(0.0013), currency: Some("USD".into()), turn: Some(turn), session: Some(turn), ..Usage::default() });
        assert_eq!(told.line().as_deref(), Some("10k / 1M · <$0.01"));
        assert_eq!(
            told.rows("OC"),
            [
                ("Model", "GLM 5".to_string()),
                ("In context", "10k of 1M tokens".into()),
                ("Last turn", "in 19k · cache read 20k · out 157".into()),
                ("Session", "in 19k · cache read 20k · out 157".into()),
                ("Cost", "<$0.01, as OC estimates it".into()),
            ]
        );
        assert!(!told.full());
        let free = of(Usage { used: 190_000, size: 200_000, amount: Some(0.0), ..Usage::default() });
        assert_eq!(free.line().as_deref(), Some("190k / 200k"));
        assert!(free.full() && free.rows("OC").iter().any(|(name, said)| *name == "Cost" && said.contains("a price it does not know")));
        assert_eq!(of(Usage { used: 5, cost: Some("0.42 EUR".into()), ..Usage::default() }).line().as_deref(), Some("5 · 0.42 EUR"), "a journal of before");
    }

    #[test]
    fn the_last_answer_is_the_agents_own_last_words() {
        let path = std::env::temp_dir().join(format!("ideae-answer-{}.jsonl", std::process::id()));
        let lines = [
            r#"{"type":"user","message":{"content":"Fix it"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Looking."},{"type":"tool_use","name":"Read"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Fixed the login.\nTests pass."}]}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"A subagent's report."}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        assert_eq!(last_answer(&path).as_deref(), Some("Fixed the login.\nTests pass."));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_last_day_and_how_full_the_context_is() {
        use super::Usage;

        let path = std::env::temp_dir().join(format!("ideae-recent-{}.jsonl", std::process::id()));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let written = |ago: u64| format!("{}.000Z", ideae_core::time::iso((now - ago) as i64));
        let answer = |id: &str, ago: u64, input: u64, read: u64, output: u64| {
            format!(
                r#"{{"type":"assistant","timestamp":"{}","message":{{"id":"{id}","model":"claude-sonnet-4-5","usage":{{"input_tokens":{input},"cache_creation_input_tokens":0,"cache_read_input_tokens":{read},"output_tokens":{output}}}}}}}"#,
                written(ago)
            )
        };
        std::fs::write(&path, [answer("old", 3 * 86_400, 1000, 0, 500), answer("new", 3600, 200, 149_800, 50)].join("\n") + "\n").unwrap();
        let usage = read(&path).unwrap();
        assert_eq!((usage.spent(), usage.recent), (1750, 250), "of the last day only the later answer");
        assert!(usage.recent_ages.abs_diff(now - 3600 + 86_401) <= 1, "read again when that answer leaves the day");
        assert_eq!(usage.fill(), 0.75, "150k of 200k");
        assert_eq!(Usage { context: 300_000, ..Usage::default() }.fill(), 0.3, "more than the small window holds: it is the large one");
        assert_eq!(Usage { model: "claude-opus-5-5".into(), context: 150_000, ..Usage::default() }.fill(), 0.15, "a million of itself");
        assert_eq!(Usage { model: "claude-opus-5-5".into(), context: 150_000, window: 200_000, ..Usage::default() }.fill(), 0.75, "what the agent told over the guess");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_window_of_a_model() {
        use super::guessed_window as w;
        assert_eq!(w("claude-opus-5-5", 0), 1_000_000);
        assert_eq!(w("claude-sonnet-5-5", 0), 1_000_000);
        assert_eq!(w("claude-haiku-5-5", 0), 1_000_000);
        assert_eq!(w("claude-fable-5-2", 0), 1_000_000);
        assert_eq!(w("claude-opus-4-7", 0), 1_000_000);
        assert_eq!(w("claude-opus-4-6", 150_000), 200_000, "4.6 without [1m]: not known from the id");
        assert_eq!(w("claude-opus-4-6", 250_000), 1_000_000, "more than 200k: it had the larger");
        assert_eq!(w("us.anthropic.claude-sonnet-4-6-v1", 0), 200_000, "a cloud's id");
        assert_eq!(w("claude-sonnet-4-5-20250929", 0), 200_000, "a date is not a version");
        assert_eq!(w("claude-haiku-4-5", 0), 200_000);
        assert_eq!(w("claude-opus-4-5", 0), 200_000);
        assert_eq!(w("claude-3-5-sonnet-20241022", 0), 200_000);
        assert_eq!(w("anthropic.claude-v2:1", 0), 200_000);
        assert_eq!(w("claude-opus-4-6[1m]", 0), 1_000_000);
        assert_eq!(w("glm-4.6", 0), 200_000, "not Claude's: guessed as before");
        assert_eq!(w("glm-4.6", 300_000), 1_000_000);
    }

    #[test]
    fn counts_each_answer_once_and_keeps_the_latest_context() {
        let dir = std::env::temp_dir().join(format!("ideae-usage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let answer = |id: &str, input: u64, read: u64, output: u64| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"{id}","model":"claude-x","usage":{{"input_tokens":{input},"cache_creation_input_tokens":0,"cache_read_input_tokens":{read},"output_tokens":{output}}}}}}}"#
            )
        };
        let lines = [answer("a", 10, 100, 1), answer("a", 10, 100, 5), r#"{"type":"user","message":{}}"#.into(), answer("b", 20, 300, 7)];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let u = read(&path).unwrap();
        assert_eq!((u.answers, u.input, u.cache_read, u.output, u.context), (2, 30, 400, 12, 320));
        assert_eq!(u.model, "claude-x");
        // More is written: only that is read, a line begun waits for its end, and an answer written again replaces itself.
        let mut more = lines.join("\n");
        more.push('\n');
        more.push_str(&answer("b", 20, 300, 9));
        more.push('\n');
        more.push_str(&answer("c", 5, 400, 2));
        more.push('\n');
        more.push_str(r#"{"type":"assistant","message":{"id":"d","#);
        std::fs::write(&path, &more).unwrap();
        let u = read(&path).unwrap();
        assert_eq!((u.answers, u.input, u.cache_read, u.output, u.context), (3, 35, 800, 16, 405));
        let read_to = super::TAILS.lock().unwrap().as_ref().unwrap()[&path].file.offset;
        assert_eq!(read_to as usize, more.rfind('\n').unwrap() + 1, "up to the last whole line");
        assert_eq!(read(&path).unwrap(), u, "nothing new: the same");
        // Another file under the name is read from its start.
        std::fs::write(&path, answer("z", 1, 2, 3) + "\n").unwrap();
        assert_eq!(read(&path).unwrap().answers, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
