//! Search everywhere (Shift twice): the project's classes, files and other
//! declarations and the app's commands in one list as you type, each kind
//! under its heading; Tab narrows it to one kind, and to the text of the
//! files, which is looked through only there.

use std::{path::PathBuf, rc::Rc, sync::Arc, time::Duration, time::Instant};

use gpui_kit::component::{
    ActiveTheme as _, IndexPath, WindowExt as _,
    command::{Command, CommandGroup, CommandState},
    h_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::finder::{self, DETAIL, FinderKind, Hit, SymbolSource};
use crate::palette::Entry;
use crate::task::{OpenAs, TaskView};

/// What the list looks through: all of it, or one kind alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    All,
    Classes,
    Files,
    Symbols,
    Actions,
    Text,
}

impl Tab {
    const ORDER: [Tab; 6] = [Tab::All, Tab::Classes, Tab::Files, Tab::Symbols, Tab::Actions, Tab::Text];

    fn label(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Classes => "Classes",
            Tab::Files => "Files",
            Tab::Symbols => "Symbols",
            Tab::Actions => "Actions",
            Tab::Text => "Text",
        }
    }

    /// The next one, or the one before (Shift+Tab), round.
    pub fn next(self, back: bool) -> Tab {
        let at = Self::ORDER.iter().position(|t| *t == self).unwrap_or(0);
        let n = Self::ORDER.len();
        Self::ORDER[if back { (at + n - 1) % n } else { (at + 1) % n }]
    }
}

/// Of each kind, how many All shows; a kind alone shows more.
const IN_ALL: usize = 6;
const ALONE: usize = 100;

/// A declaration a class is: what All lists first (not a type parameter).
fn is_class(hit: &Hit) -> bool {
    let what = hit.text.split_once(DETAIL).map_or("", |(_, what)| what);
    let mut words = what.split_whitespace();
    let kind = words.next().unwrap_or("");
    matches!(kind, "class" | "interface" | "struct" | "enum" | "trait" | "type" | "object" | "record" | "protocol" | "union") && words.next() != Some("parameter")
}

/// The declarations found, classes apart from the rest, each best first by
/// how their name matches what was typed (a match at a word's start, a run
/// of it, a short name).
pub fn split_symbols(hits: Vec<Hit>, query: &str) -> (Vec<Hit>, Vec<Hit>) {
    let query: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let name = |hit: &Hit| hit.text.split(DETAIL).next().unwrap_or_default().trim().to_string();
    let mut scored: Vec<(i64, Hit)> = hits.into_iter().map(|hit| (finder::score(&name(&hit), &query).unwrap_or(i64::MIN / 2), hit)).collect();
    // Stable: what the language server put first stays first among equals.
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let (classes, rest): (Vec<_>, Vec<_>) = scored.into_iter().map(|(_, hit)| hit).partition(is_class);
    (classes, rest)
}

/// The commands that match, best first, as the palette ranks them.
fn match_actions(entries: &[Entry], query: &str) -> Vec<usize> {
    let query: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if query.is_empty() {
        return (0..entries.len()).collect();
    }
    let mut scored: Vec<(i64, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(ix, e)| {
            let by_label = finder::score(e.label(), &query);
            let by_detail = finder::score(&format!("{} {}", e.label(), e.about()), &query).map(|s| s - 1000);
            by_label.max(by_detail).map(|s| (s, ix))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, ix)| ix).collect()
}

/// A row of the list: a place in a file, or a command.
#[derive(Clone)]
enum Row {
    Hit(Hit),
    Action(usize),
}

/// What choosing a row does.
enum Chosen {
    Run(Rc<dyn Fn(&mut Window, &mut App)>),
    Open(PathBuf, u32, u32, OpenAs),
}

pub struct Everywhere {
    tab: Tab,
    query: String,
    /// The task in view's worktree and its files; none without a task.
    root: Option<PathBuf>,
    files: Arc<Vec<String>>,
    symbols: Option<SymbolSource>,
    entries: Rc<Vec<Entry>>,
    task: WeakEntity<TaskView>,
    classes: Vec<Hit>,
    others: Vec<Hit>,
    found_files: Vec<Hit>,
    actions: Vec<usize>,
    text: Vec<Hit>,
    /// The sections shown, each kind's rows; only those with rows, in the
    /// order the list has them (a confirmed index names one by position).
    shown: Rc<Vec<(Tab, Vec<Row>)>>,
    _files: Task<()>,
    _symbols: Task<()>,
    _text: Task<()>,
    /// The text is being looked through.
    searching: bool,
    /// The language servers are asked; what is typed, to be asked; what the
    /// declarations shown answer.
    asking: bool,
    want: Option<String>,
    answered: Option<String>,
}

impl Everywhere {
    pub fn query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.to_string();
        let query = query.trim().to_string();
        self.actions = match_actions(&self.entries, &query);
        if self.root.is_some() {
            let (files, typed) = (self.files.clone(), query.clone());
            self._files = cx.spawn(async move |this, cx| {
                let hits = cx.background_spawn(async move { finder::match_files(&files, &typed) }).await;
                let _ = this.update(cx, |e, cx| {
                    e.found_files = hits;
                    e.arrange(cx);
                });
            });
        }
        if self.symbols.is_some() && !query.is_empty() {
            self.want = Some(query.clone());
            // Asked once the servers answer what is asked now; till a question goes, each key waits again.
            if !self.asking {
                self.ask_symbols(cx);
            }
        } else {
            self._symbols = Task::ready(());
            (self.asking, self.want, self.answered) = (false, None, None);
            (self.classes, self.others) = Default::default();
        }
        self.search_text(cx);
        self.arrange(cx);
    }

    /// The declarations named as typed, after a pause in typing: one question
    /// at a time (each holds a thread till the servers answer), what is typed
    /// then asked after it; an answer to what is no longer typed is dropped.
    fn ask_symbols(&mut self, cx: &mut Context<Self>) {
        self._symbols = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let Ok(Some((symbols, typed))) = this.update(cx, |e, _| {
                e.asking = true;
                e.symbols.clone().zip(e.want.clone())
            }) else {
                return;
            };
            let asked = typed.clone();
            let found = cx.background_spawn(async move { split_symbols(symbols(&asked), &asked) }).await;
            let _ = this.update(cx, |e, cx| {
                e.asking = false;
                match e.want.clone() {
                    Some(want) if want == typed => {
                        (e.classes, e.others) = found;
                        e.answered = Some(typed);
                        e.arrange(cx);
                    }
                    Some(_) => e.ask_symbols(cx),
                    None => {}
                }
            });
        });
    }

    /// Whether a kind can be looked for here: none of the project's without a
    /// task in view; on another machine, its files and the commands (its
    /// declarations and text are not read there).
    fn offers(&self, tab: Tab) -> bool {
        match tab {
            Tab::All | Tab::Actions => true,
            Tab::Files => self.root.is_some(),
            Tab::Classes | Tab::Symbols | Tab::Text => self.root.as_ref().is_some_and(|root| !crate::hosts::is_remote(root)),
        }
    }

    /// The next kind offered, or the one before.
    fn next_tab(&self, back: bool) -> Tab {
        let mut tab = self.tab.next(back);
        while !self.offers(tab) {
            tab = tab.next(back);
        }
        tab
    }

    /// The files' text, looked through only when that kind alone is asked
    /// for: on every key over the whole project it would be slow.
    fn search_text(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim().to_string();
        let Some(root) = self.root.clone().filter(|_| self.tab == Tab::Text && query.chars().count() >= 2) else {
            self._text = Task::ready(());
            self.searching = false;
            self.text.clear();
            return;
        };
        self.searching = true;
        self._text = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            // Dropped with this task when a newer query comes: the walk ends.
            let stop = crate::search::StopOnDrop::default();
            let flag = stop.flag();
            let hits = cx.background_spawn(async move { finder::grep(&root, &query, false, "", &flag) }).await;
            let _ = this.update(cx, |e, cx| {
                e.searching = false;
                e.text = hits;
                e.arrange(cx);
            });
        });
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab && self.offers(tab) {
            self.tab = tab;
            self.search_text(cx);
            self.arrange(cx);
        }
    }

    /// The sections for the tab: All takes a few of each kind, best first,
    /// classes before files, files before the other declarations, commands
    /// last; one kind alone takes many. Nothing typed, All lists nothing.
    /// Every section is there, an empty one too (the list draws no head for
    /// it): the row in hand stays on its item as slower kinds come in.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let limit = if self.tab == Tab::All { IN_ALL } else { ALONE };
        let typed = !self.query.trim().is_empty();
        let wanted = |kind: Tab| (self.tab == Tab::All && kind != Tab::Text && typed) || self.tab == kind;
        let hits = |hits: &[Hit]| hits.iter().take(limit).cloned().map(Row::Hit).collect::<Vec<_>>();
        let sections = [
            (Tab::Classes, hits(&self.classes)),
            (Tab::Files, hits(&self.found_files)),
            (Tab::Symbols, hits(&self.others)),
            (Tab::Actions, self.actions.iter().take(limit).map(|&ix| Row::Action(ix)).collect()),
            (Tab::Text, hits(&self.text)),
        ];
        self.shown = Rc::new(sections.into_iter().map(|(kind, rows)| (kind, if wanted(kind) { rows } else { Vec::new() })).collect());
        // Its window draws the dialog again (`open`).
        cx.notify();
    }

    fn chosen(&self, index: IndexPath) -> Option<Chosen> {
        let (kind, rows) = self.shown.get(index.section)?;
        Some(match rows.get(index.row)? {
            Row::Action(ix) => Chosen::Run(self.entries.get(*ix)?.run()),
            Row::Hit(hit) => {
                // A file is opened to work in; a declaration or a line, to look at.
                let how = if *kind == Tab::Files { OpenAs::Kept } else { OpenAs::Preview };
                Chosen::Open(self.root.as_ref()?.join(&hit.path), hit.line.saturating_sub(1), hit.col, how)
            }
        })
    }

    #[cfg(test)]
    pub fn sections(&self) -> Vec<(Tab, Vec<String>)> {
        let name = |row: &Row| match row {
            Row::Hit(hit) if hit.line == 0 => hit.path.clone(),
            Row::Hit(hit) => hit.text.split(DETAIL).next().unwrap_or_default().trim().to_string(),
            Row::Action(ix) => self.entries[*ix].label().to_string(),
        };
        self.shown.iter().filter(|(_, rows)| !rows.is_empty()).map(|(kind, rows)| (*kind, rows.iter().map(name).collect())).collect()
    }
}

/// Opens the list over the window. `root`, `files` and `symbols` are the
/// task in view's; without one only commands are found.
pub fn open(
    root: Option<PathBuf>,
    files: Arc<Vec<String>>,
    symbols: Option<SymbolSource>,
    entries: Vec<Entry>,
    task: WeakEntity<TaskView>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Everywhere> {
    let command = cx.new(|cx| CommandState::new(window, cx));
    let everywhere = cx.new(|_| Everywhere {
        tab: Tab::All,
        query: String::new(),
        root,
        files,
        symbols,
        entries: Rc::new(entries),
        task,
        classes: Vec::new(),
        others: Vec::new(),
        found_files: Vec::new(),
        actions: Vec::new(),
        text: Vec::new(),
        shown: Rc::default(),
        _files: Task::ready(()),
        _symbols: Task::ready(()),
        _text: Task::ready(()),
        searching: false,
        asking: false,
        want: None,
        answered: None,
    });
    everywhere.update(cx, |e, cx| e.query("", cx));
    // The dialog's content reads the sections as the window draws: drawn again as they change.
    window.observe(&everywhere, cx, |_, window, _| window.refresh()).detach();
    let focused = Rc::new(std::cell::Cell::new(false));
    let opened = everywhere.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let (everywhere, command, focused) = (everywhere.clone(), command.clone(), focused.clone());
        dialog.close_button(false).p_0().w(px(720.)).content(move |content, window, cx| {
            if !focused.replace(true) {
                let command = command.clone();
                window.defer(cx, move |window, cx| command.read(cx).focus_handle(cx).focus(window, cx));
            }
            let (tab, shown, entries, searching, offered) = {
                let e = everywhere.read(cx);
                (e.tab, e.shown.clone(), e.entries.clone(), e.searching, Tab::ORDER.map(|t| e.offers(t)))
            };
            let tabs = everywhere.clone();
            let mut list = Command::new(&command)
                .bordered(false)
                .filterable(false)
                .placeholder("Search everywhere: classes, files, symbols, actions…")
                // The list's height follows what it holds, up to this.
                .max_h(px(460.))
                .empty({
                    let e = everywhere.read(cx);
                    // Asked, or to be asked once typing pauses: not "nothing" yet.
                    let (typed, busy) = (!e.query.trim().is_empty(), e.searching || e.asking || (e.want.is_some() && e.want != e.answered));
                    move |_, _, cx| {
                        let said = match (typed, busy) {
                            (true, true) => "Looking…",
                            (true, false) => "Nothing found",
                            (false, _) => "Type: classes, files, symbols and commands; Tab for one kind",
                        };
                        div().p_3().text_sm().text_color(cx.theme().muted_foreground).child(said)
                    }
                })
                .header(move |_, _, cx| {
                    let muted = cx.theme().muted_foreground;
                    h_flex()
                        .gap_1()
                        .px_2()
                        .py_1p5()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .children(Tab::ORDER.into_iter().zip(offered).filter(|(_, offered)| *offered).map(|(which, _)| {
                            let current = which == tab;
                            let owner = tabs.clone();
                            div()
                                .id(SharedString::from(format!("everywhere-{}", which.label())))
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .text_sm()
                                .when(current, |d| d.bg(cx.theme().accent).text_color(cx.theme().foreground))
                                .when(!current, |d| d.text_color(muted).cursor_pointer().hover(|d| d.text_color(cx.theme().foreground)))
                                .child(which.label())
                                .on_click(move |_, _, cx| owner.update(cx, |e, cx| e.set_tab(which, cx)))
                        }))
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(muted).child(if searching { "Searching the text…" } else { "Tab: the next kind" }))
                });
            for (kind, rows) in shown.iter() {
                let items = rows.iter().map(|row| match row {
                    Row::Hit(hit) => finder::item(
                        hit,
                        match kind {
                            Tab::Files => FinderKind::Files,
                            // Under one head, each says its file.
                            Tab::Text => FinderKind::Places,
                            _ => FinderKind::Symbols,
                        },
                    ),
                    Row::Action(ix) => crate::palette::entry_item(&entries[*ix]),
                });
                list = list.group(CommandGroup::new().label(kind.label()).items(items));
            }
            let (query_owner, confirm_owner, next_owner, back_owner) = (everywhere.clone(), everywhere.clone(), everywhere.clone(), everywhere.clone());
            content.child(
                div()
                    // Tab goes to the next kind, Shift+Tab back: taken before the input
                    // (which would indent) and the window (which would move focus).
                    .capture_action(move |_: &gpui_kit::component::input::IndentInline, _, cx| {
                        next_owner.update(cx, |e, cx| e.set_tab(e.next_tab(false), cx));
                        cx.stop_propagation();
                    })
                    .capture_action(move |_: &gpui_kit::component::input::OutdentInline, _, cx| {
                        back_owner.update(cx, |e, cx| e.set_tab(e.next_tab(true), cx));
                        cx.stop_propagation();
                    })
                    .child(
                        list.on_query(move |query, _, cx| {
                            query_owner.update(cx, |e, cx| e.query(query, cx));
                        })
                        .on_confirm(move |index, window, cx| {
                            // Read, then done outside: a command may open this list's like again.
                            let chosen = confirm_owner.read(cx).chosen(index);
                            let task = confirm_owner.read(cx).task.clone();
                            window.close_dialog(cx);
                            match chosen {
                                Some(Chosen::Run(run)) => run(window, cx),
                                Some(Chosen::Open(path, line, col, how)) => {
                                    let _ = task.update(cx, |t, cx| t.open_file_as(path, line, col, how, window, cx));
                                }
                                None => {}
                            }
                        }),
                    ),
            )
        })
    });
    opened
}

/// A modifier tapped twice, nothing between, the second tap soon after the first: Search everywhere's keys where
/// they are such taps ("shift shift"). gpui tells a clean tap as a keystroke of the modifier's name alone, and
/// every other key too; what else comes between is said by `forget`.
#[derive(Default)]
pub struct Taps {
    last: Option<Instant>,
}

/// The most between the two taps.
pub const TAPS_APART: Duration = Duration::from_millis(400);

impl Taps {
    /// Something else than a tap came: a press of the pointer (Shift+click
    /// twice), a turn of the wheel (Shift+wheel scrolls sideways), a key let
    /// go (one an input method took, which gpui is told only on its way up:
    /// a Korean ㅆ, a capital in a composition). The tap before it is none of
    /// a pair.
    pub fn forget(&mut self) {
        self.last = None;
    }

    /// A keystroke as gpui tells it, `modifier` the one whose taps are asked for (gpui's name: "shift",
    /// "control"…): true on the second tap.
    pub fn keystroke(&mut self, keystroke: &Keystroke, modifier: &str, at: Instant) -> bool {
        let tap = keystroke.key == modifier && keystroke.modifiers == Modifiers::default() && keystroke.key_char.is_none();
        if !tap {
            self.last = None;
            return false;
        }
        if self.last.is_some_and(|last| at.saturating_duration_since(last) <= TAPS_APART) {
            self.last = None;
            return true;
        }
        self.last = Some(at);
        false
    }
}

/// The modifier whose double tap `keys` are (Settings' "shift shift", "ctrl ctrl"…), as gpui names its tap.
pub fn tapped_modifier(keys: &str) -> Option<&'static str> {
    let mut words = keys.split_whitespace();
    let (Some(first), Some(second), None) = (words.next(), words.next(), words.next()) else { return None };
    if first != second {
        return None;
    }
    Some(match first {
        "shift" => "shift",
        "ctrl" | "control" => "control",
        "alt" => "alt",
        "cmd" | "platform" | "super" => "platform",
        "fn" | "function" => "function",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(name: &str, what: &str) -> Hit {
        Hit { path: format!("src/{name}.rs"), line: 1, col: 0, text: format!("{name}{DETAIL}{what}"), ranges: Vec::new() }
    }

    /// Shift tapped twice, nothing between and soon: asked for; a key between, the taps too far apart, a press of
    /// the pointer between, or a tap of another modifier: not. Settings' keys tell which modifier's taps.
    #[core::prelude::v1::test]
    fn shift_tapped_twice_alone_and_soon_is_asked_for() {
        let tap = |key: &str| Keystroke { key: key.into(), key_char: None, modifiers: Modifiers::default() };
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut taps = Taps::default();
        assert!(!taps.keystroke(&tap("shift"), "shift", at(0)), "one tap");
        assert!(taps.keystroke(&tap("shift"), "shift", at(250)), "the second, soon after");
        assert!(!taps.keystroke(&tap("shift"), "shift", at(400)), "a third begins again");
        assert!(!taps.keystroke(&tap("shift"), "shift", at(1000)), "too far apart");
        let shift_tab = Keystroke { key: "tab".into(), key_char: None, modifiers: Modifiers { shift: true, ..Default::default() } };
        assert!(!taps.keystroke(&shift_tab, "shift", at(1100)) && !taps.keystroke(&tap("shift"), "shift", at(1200)), "a key between");
        taps.forget();
        assert!(!taps.keystroke(&tap("shift"), "shift", at(1300)), "a press of the pointer between");
        assert!(!taps.keystroke(&tap("control"), "shift", at(1350)) && !taps.keystroke(&tap("shift"), "shift", at(1400)), "another modifier");
        assert!(taps.keystroke(&tap("shift"), "shift", at(1500)));
        assert_eq!(tapped_modifier("shift shift"), Some("shift"));
        assert_eq!(tapped_modifier("ctrl ctrl"), Some("control"));
        assert_eq!(tapped_modifier("cmd-shift-o"), None);
        assert_eq!(tapped_modifier("shift ctrl"), None);
        assert_eq!(tapped_modifier("shift"), None);
    }

    #[core::prelude::v1::test]
    fn classes_come_apart_and_best_first() {
        let found = vec![
            hit("refusal", "method in PaymentFactory"),
            hit("OldPaymentFactoryAdapter", "class"),
            hit("PaymentFactoryTest", "class"),
            hit("PaymentFactory", "class"),
            hit("payment", "function"),
            hit("PaymentKind", "enum"),
            hit("P", "type parameter"),
        ];
        let (classes, rest) = split_symbols(found, "PaymentF");
        let names = |hits: &[Hit]| hits.iter().map(|h| h.text.split(DETAIL).next().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&classes)[..3], ["PaymentFactory", "PaymentFactoryTest", "OldPaymentFactoryAdapter"], "the one typed out first, a longer one after, one where it starts later last");
        assert!(names(&classes).contains(&"PaymentKind".to_string()), "an enum is a class here");
        assert!(!names(&classes).contains(&"P".to_string()), "a type parameter is none");
        assert!(names(&rest).iter().all(|n| n == "refusal" || n == "payment" || n == "P"), "methods and functions apart: {:?}", names(&rest));
        assert_eq!(Tab::All.next(false), Tab::Classes);
        assert_eq!(Tab::All.next(true), Tab::Text, "back round");
    }
}

// It scripts a repository with bash, which Windows lacks or has as WSL's.
#[cfg(all(test, unix))]
mod window_tests {
    use super::Tab;
    use crate::state::{ProjectState, State};
    use crate::task::TaskView;
    use crate::workspace::Workspace;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
    use gpui_kit::{AppContext as _, Bounds, Entity, Modifiers, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

    /// Shift twice opens it (the keymap's taps), not with a key or a click between; what is typed is found as a
    /// class, a file and a command, each under its heading; Tab narrows it to classes; a file chosen with Enter opens.
    #[gpui_kit::test]
    fn classes_files_and_commands_are_found_in_one_list(cx: &mut TestAppContext) {
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        cx.executor().allow_parking();
        let dir = std::env::temp_dir().join(format!("ideae-everywhere-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |script: &str| assert!(std::process::Command::new("bash").arg("-ec").arg(script).current_dir(&dir).status().unwrap().success(), "{script}");
        sh("git init -q -b main repo; cd repo; git config user.email t@t; git config user.name t; mkdir src
            printf 'pub struct PaymentFactory;\\n\\nimpl PaymentFactory {\\n    pub fn refusal(&self) {}\\n}\\n' > src/payment_factory.rs
            echo 'fn main() {}' > src/main.rs; git add .; git commit -qm base");
        let repo = dir.join("repo").canonicalize().unwrap();
        // SAFETY: set before anything of the app reads them, one window at a time.
        unsafe {
            std::env::set_var("IDEAE_STATE", dir.join("state.json"));
            std::env::set_var("IDEAE_NO_DAEMON", "1");
        }
        let saved = State { projects: vec![ProjectState { path: repo.clone(), ..Default::default() }], ..Default::default() };
        std::fs::write(dir.join("state.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        crate::state::set_settings(crate::state::Settings { notifications: false, pr_status: false, ..Default::default() });
        cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_cn::init(cx);
            crate::theme::init(cx);
            crate::keymap::bind_all(cx);
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(800.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.open_main(0, window, cx))).unwrap();
        cx.run_until_parked();
        let task: Entity<TaskView> = workspace.update(cx, |w, _| w.active_view().expect("the checkout in view"));
        let wait = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&mut TestAppContext) -> bool| {
            for _ in 0..1000 {
                cx.run_until_parked();
                if done(cx) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                cx.executor().advance_clock(std::time::Duration::from_millis(10));
            }
            panic!("waited in vain for {what}");
        };
        wait(cx, "the task's files", &|cx| task.read_with(cx, |t, _| !t.search_sources().1.is_empty()));

        // A file open, its editor in focus, as one works.
        cx.update_window(handle.into(), |_, window, cx| task.update(cx, |t, cx| t.open_file_as(repo.join("src/main.rs"), 0, 0, crate::task::OpenAs::Kept, window, cx))).unwrap();
        wait(cx, "main.rs open", &|cx| task.read_with(cx, |t, cx| t.mcp_open_files(cx).contains("main.rs")));
        let (shift, none) = (Modifiers { shift: true, ..Default::default() }, Modifiers::default());
        // Shift held for Shift+Tab, twice: keys, not taps.
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            for _ in 0..2 {
                window.change_modifiers(shift, cx);
                window.key_down("shift-tab", false, cx);
                window.key_up("shift-tab", cx);
                window.change_modifiers(none, cx);
            }
            assert!(!window.has_active_dialog(cx), "Shift+Tab twice is no Search everywhere");
        })
        .unwrap();
        cx.run_until_parked();
        // A press of the pointer in the window.
        let press = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            let position = gpui_kit::point(px(600.), px(400.));
            let down = gpui_kit::MouseDownEvent { button: gpui_kit::MouseButton::Left, position, click_count: 1, ..Default::default() };
            window.dispatch_event(gpui_kit::InputEvent::to_platform_input(down), cx);
            let up = gpui_kit::MouseUpEvent { button: gpui_kit::MouseButton::Left, position, click_count: 1, ..Default::default() };
            window.dispatch_event(gpui_kit::InputEvent::to_platform_input(up), cx);
        };
        // Each pair from a clean start (a press of the pointer): what came before is no tap of it.
        let taps = |cx: &mut TestAppContext, between: &dyn Fn(&mut gpui_kit::Window, &mut gpui_kit::App)| {
            cx.update_window(handle.into(), |_, window, cx| {
                press(window, cx);
                window.change_modifiers(shift, cx);
                window.change_modifiers(none, cx);
                between(window, cx);
                window.change_modifiers(shift, cx);
                window.change_modifiers(none, cx);
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, cx| window.has_active_dialog(cx)).unwrap()
        };
        // A press of the pointer between two taps (Shift+click twice), and a long pause: no list.
        assert!(!taps(cx, &press), "Shift+click twice is no Search everywhere");
        assert!(!taps(cx, &|_, _| std::thread::sleep(super::TAPS_APART + std::time::Duration::from_millis(100))), "taps far apart");
        // A key an input method took (gpui told of it only as it is let go), and the wheel (Shift+wheel): no list.
        assert!(!taps(cx, &|window, cx| window.key_up("a", cx)), "a key let go between");
        let wheel = |window: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
            let event = gpui_kit::ScrollEvent { position: gpui_kit::point(px(600.), px(400.)), delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(-40.), px(0.))), ..Default::default() };
            window.dispatch_event(gpui_kit::InputEvent::to_platform_input(event), cx);
        };
        assert!(!taps(cx, &wheel), "Shift+wheel twice");
        // Shift twice, nothing between: the list opens over the window.
        assert!(taps(cx, &|_, _| {}), "opened by Shift twice");
        cx.update_window(handle.into(), |_, window, cx| window.close_dialog(cx)).unwrap();

        // Opened as the palette opens it, typed into as one types.
        let everywhere = cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.search_everywhere(window, cx))).unwrap();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| window.input("payment", cx)).unwrap();
        let sections = |cx: &mut TestAppContext| everywhere.read_with(cx, |e, _| e.sections());
        wait(cx, "the class and the file", &|cx| {
            let s = sections(cx);
            s.iter().any(|(kind, _)| *kind == Tab::Classes) && s.iter().any(|(kind, _)| *kind == Tab::Files)
        });
        let found = sections(cx);
        assert_eq!(found[0], (Tab::Classes, vec!["PaymentFactory".to_string()]), "classes first: {found:?}");
        assert_eq!(found[1], (Tab::Files, vec!["src/payment_factory.rs".to_string()]), "then files: {found:?}");
        assert!(found.iter().all(|(kind, _)| *kind != Tab::Text), "the text only when asked for");

        // A command, under its heading.
        everywhere.update(cx, |e, cx| e.query("archived tasks", cx));
        wait(cx, "the command", &|cx| sections(cx).iter().any(|(kind, rows)| *kind == Tab::Actions && rows.iter().any(|r| r == "Archived tasks…")));

        // Tab, pressed in the list's input: classes alone.
        everywhere.update(cx, |e, cx| e.query("payment", cx));
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.key_down("tab", false, cx);
            window.key_up("tab", cx);
        })
        .unwrap();
        wait(cx, "classes alone", &|cx| sections(cx).iter().map(|(kind, _)| *kind).collect::<Vec<_>>() == [Tab::Classes]);
        everywhere.update(cx, |e, cx| e.set_tab(Tab::Files, cx));
        wait(cx, "files alone", &|cx| sections(cx).first().is_some_and(|(kind, _)| *kind == Tab::Files));
        // Enter: the dialog goes, the file opens in the task.
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.press("enter", cx);
        })
        .unwrap();
        wait(cx, "the file open", &|cx| task.read_with(cx, |t, cx| t.mcp_open_files(cx).contains("payment_factory.rs")));
        assert!(!cx.update_window(handle.into(), |_, window, cx| window.has_active_dialog(cx)).unwrap(), "the list closed");
        task.update(cx, |t, cx| t.shut_down(cx));
        // Quit here, the window lock held: the app saves its state as it quits, which the harness does after the
        // test, when the next one's IDEAE_STATE may be set.
        cx.quit();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
