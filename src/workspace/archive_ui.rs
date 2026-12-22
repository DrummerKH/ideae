//! Archive, the everyday end of a task, and restore: the list of a
//! project's archived tasks, and the dialog that brings one back to go
//! on with its goal (archive.rs has what is in an archive and how).

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::Notification,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{TaskEntry, TaskLive, Workspace};
use crate::found::{Fields, Hit};
use crate::{
    agents,
    archive::{self, Applied, Archived, Conversation, PrNow, Start},
    git, naming, state,
};

/// What a task being archived shows on its row.
pub const ARCHIVING: &str = "archiving…";

/// "1.2 MB", "34 kB".
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} kB", bytes / 1_000),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// The archives a list shows, with what a search looks in: none while
/// they are read.
type Listed = Rc<RefCell<Option<Vec<(Archived, Fields)>>>>;

/// The closed questions it shows, with what a search looks in.
type Questions = Rc<RefCell<Vec<(ClosedQuestion, Fields)>>>;

/// What the search found, for the query typed and the kind shown: the rows,
/// and where its words were in each (by the row's key). Found once a query,
/// not at every frame; forgotten when a row changes.
#[derive(Default)]
struct Search {
    query: String,
    shows: Option<(Shows, Which)>,
    /// What the words find, of any kind and state: kept while only the
    /// switches change.
    found: Option<Found>,
    rows: Option<Vec<Row>>,
    /// How many rows each kind and each state would show, the rest as
    /// chosen: a switch to none is grey.
    counts: Option<([usize; 4], [usize; 5])>,
    /// Which kinds the list has at all: tasks, reviews, questions.
    present: Option<[bool; 3]>,
    hits: std::collections::HashMap<String, Option<Hit>>,
}

impl Search {
    fn forget(&mut self) {
        self.found = None;
        self.rows = None;
        self.counts = None;
        self.present = None;
        self.hits.clear();
    }
}

type Hits = Rc<RefCell<Search>>;

/// What a row of an archived task shows already: a word found there needs
/// no line of its own.
const TASK_SHOWN: &[&str] = &["title", "lead", "note lead", "project", "branch", "PR", "archived"];
const QUESTION_SHOWN: &[&str] = &["title", "note lead"];

/// A question closed in a task, as the archived list shows it.
#[derive(Clone)]
struct ClosedQuestion {
    task: PathBuf,
    project: PathBuf,
    n: u32,
    title: String,
    /// Its task's name; "main" for the project's own thread.
    of: String,
    closed: u64,
    memo: String,
}

/// What the archived list shows, as last chosen.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Shows {
    All,
    Tasks,
    /// Reviews of a colleague's work (`Meta::reviewing`).
    Reviews,
    Questions,
}

const SHOWS: [(Shows, &str); 4] = [(Shows::All, "All"), (Shows::Tasks, "Tasks"), (Shows::Reviews, "Reviews"), (Shows::Questions, "Questions")];

/// Which of them by their state; not kept, the dialog opens on all.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Which {
    All,
    Deferred,
    /// Archived for good, not deferred; a closed question too.
    Done,
    /// With commits on no remote or changes not committed.
    NotPushed,
    Noted,
}

const WHICH: [(Which, &str); 5] = [(Which::All, "All"), (Which::Deferred, "Deferred"), (Which::Done, "Done"), (Which::NotPushed, "Not pushed"), (Which::Noted, "With notes")];

impl Shows {
    fn saved() -> Self {
        match state::with_settings(|s| s.archived_shows.clone()).as_str() {
            "tasks" => Shows::Tasks,
            "reviews" => Shows::Reviews,
            "questions" => Shows::Questions,
            _ => Shows::All,
        }
    }

    fn save(self) {
        let mut settings = state::settings();
        settings.archived_shows = match self {
            Shows::All => "",
            Shows::Tasks => "tasks",
            Shows::Reviews => "reviews",
            Shows::Questions => "questions",
        }
        .into();
        state::set_settings(settings);
    }
}

/// A row of the list, by its place among the archives or the questions.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Task(usize),
    Question(usize),
}

/// The archives and questions the words find, by their places, of every
/// kind and state.
#[derive(Clone, Default)]
struct Found {
    tasks: Vec<usize>,
    questions: Vec<usize>,
}

fn found_of(all: &[(Archived, Fields)], asked: &[(ClosedQuestion, Fields)], words: &[String]) -> Found {
    let tasks = (0..all.len())
        .filter(|&i| {
            let (item, fields) = &all[i];
            // "deferred" finds the deferred ones.
            let rest: Vec<String> = words.iter().filter(|w| !(item.deferred.is_some() && "deferred".contains(w.as_str()))).cloned().collect();
            fields.matches(&rest)
        })
        .collect();
    Found { tasks, questions: (0..asked.len()).filter(|&i| asked[i].1.matches(words)).collect() }
}

fn task_shown(item: &Archived, shows: Shows, which: Which) -> bool {
    let kind = match shows {
        Shows::All => true,
        Shows::Tasks => !item.meta.reviewing,
        Shows::Reviews => item.meta.reviewing,
        Shows::Questions => false,
    };
    kind && match which {
        Which::All => true,
        Which::Deferred => item.deferred.is_some(),
        Which::Done => item.deferred.is_none(),
        Which::NotPushed => !item.meta.unpushed.is_empty() || !item.meta.uncommitted.is_empty(),
        Which::Noted => !item.memo.trim().is_empty(),
    }
}

fn question_shown(q: &ClosedQuestion, shows: Shows, which: Which) -> bool {
    matches!(shows, Shows::All | Shows::Questions)
        && match which {
            Which::All | Which::Done => true,
            Which::Deferred | Which::NotPushed => false,
            Which::Noted => !q.memo.trim().is_empty(),
        }
}

/// Which kinds the list has: tasks, reviews, questions.
fn present_of(all: &[(Archived, Fields)], asked: &[(ClosedQuestion, Fields)]) -> [bool; 3] {
    [all.iter().any(|(a, _)| !a.meta.reviewing), all.iter().any(|(a, _)| a.meta.reviewing), !asked.is_empty()]
}

/// How many rows each kind would show in the state chosen, and each state
/// in the kind chosen.
fn counts_of(all: &[(Archived, Fields)], asked: &[(ClosedQuestion, Fields)], found: &Found, shows: Shows, which: Which) -> ([usize; 4], [usize; 5]) {
    let count = |s: Shows, w: Which| found.tasks.iter().filter(|&&i| task_shown(&all[i].0, s, w)).count() + found.questions.iter().filter(|&&i| question_shown(&asked[i].0, s, w)).count();
    (SHOWS.map(|(s, _)| count(s, which)), WHICH.map(|(w, _)| count(shows, w)))
}

/// The rows the search finds, of the kind and state shown: the deferred
/// first (by their day), then archived tasks and closed questions together,
/// the latest first.
fn rows_of(all: &[(Archived, Fields)], asked: &[(ClosedQuestion, Fields)], found: &Found, shows: Shows, which: Which) -> Vec<Row> {
    let tasks = found.tasks.iter().copied().filter(|&i| task_shown(&all[i].0, shows, which));
    let questions: Vec<usize> = found.questions.iter().copied().filter(|&i| question_shown(&asked[i].0, shows, which)).collect();
    let (deferred, archived): (Vec<usize>, Vec<usize>) = tasks.into_iter().partition(|&i| all[i].0.deferred.is_some());
    let mut rows: Vec<Row> = deferred.into_iter().map(Row::Task).collect();
    let (mut t, mut q) = (archived.into_iter().peekable(), questions.into_iter().peekable());
    loop {
        let row = match (t.peek(), q.peek()) {
            (Some(&ti), Some(&qi)) if all[ti].0.meta.archived >= asked[qi].0.closed => Row::Task(t.next().unwrap_or(ti)),
            (_, Some(&qi)) => Row::Question(q.next().unwrap_or(qi)),
            (Some(&ti), None) => Row::Task(t.next().unwrap_or(ti)),
            (None, None) => break,
        };
        rows.push(row);
    }
    rows
}

/// Where a row's words were found, once a query.
fn hit_of(hits: &Hits, key: &str, find: impl FnOnce() -> Option<Hit>) -> Option<Hit> {
    hits.borrow_mut().hits.entry(key.to_string()).or_insert_with(find).clone()
}

/// A row's note: its first line.
fn memo_line(memo: String, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    h_flex()
        .gap_1()
        .min_w_0()
        .text_xs()
        .child(svg().path("side-icons/notepad-text.svg").flex_none().size(px(11.)).text_color(muted))
        .child(div().min_w_0().truncate().child(memo))
}

/// Why a row is found: the field and the text around the word.
fn hit_line(hit: Hit, cx: &App) -> Div {
    let theme = cx.theme();
    let style = HighlightStyle { color: Some(theme.list_highlight_foreground), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let mut marks = hit.marks.clone();
    marks.sort_by_key(|r| (r.start, r.end));
    let mut taken: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for range in marks {
        if taken.last().is_none_or(|(last, _)| range.start >= last.end) {
            taken.push((range, style));
        }
    }
    h_flex()
        .gap_1()
        .min_w_0()
        .text_xs()
        .child(div().flex_none().text_color(theme.muted_foreground).child(format!("{}:", hit.field)))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().child(StyledText::new(hit.piece).with_highlights(taken)))
}

/// A closed question's row: Open asks it again, its conversation going on.
fn question_row(qi: usize, (q, fields): &(ClosedQuestion, Fields), words: &[String], project: Option<String>, hits: &Hits, this: &WeakEntity<Workspace>, questions: &Questions, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let mut details: Vec<String> = project.into_iter().collect();
    details.push(format!("question of {}", q.of));
    details.push(format!("closed {}", archive::date(q.closed)));
    let memo = super::notes::first_line(&q.memo).map(str::to_string);
    let hit = hit_of(hits, &format!("question {} {}", q.task.display(), q.n), || fields.hit(words, QUESTION_SHOWN));
    let (task, n) = (q.task.clone(), q.n);
    let open = {
        let (this, task) = (this.clone(), task.clone());
        move |window: &mut Window, cx: &mut App| {
            window.close_dialog(cx);
            let _ = this.update(cx, |w, cx| w.reopen_question(&task, n, window, cx));
        }
    };
    let open = Rc::new(open);
    let note = {
        let (this, task, questions, hits, title, memo) = (this.clone(), task.clone(), questions.clone(), hits.clone(), q.title.clone(), q.memo.clone());
        move |window: &mut Window, cx: &mut App| {
            let (this, task, questions, hits) = (this.clone(), task.clone(), questions.clone(), hits.clone());
            super::notes::memo_dialog(format!("Note on \"{title}\""), memo.clone(), window, cx, move |memo, window, cx| {
                let _ = this.update(cx, |w, cx| {
                    w.set_question_memo(&task, n, memo.clone(), cx);
                    let Some(state) = w.entry_mut(&task).and_then(|e| e.questions.iter().find(|q| q.id == n)) else { return };
                    let fields = super::notes::question_fields(state);
                    if let Some((q, f)) = questions.borrow_mut().iter_mut().find(|(q, _)| q.task == task && q.n == n) {
                        q.memo = memo;
                        *f = fields;
                    }
                    hits.borrow_mut().forget();
                });
                window.refresh();
            });
        }
    };
    let (open_button, open_row) = (open.clone(), open.clone());
    h_flex()
        .id(("archived-question", qi))
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(cx.theme().accent))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_1()
                        .min_w_0()
                        .child(svg().path("side-icons/message-circle-question-mark.svg").flex_none().size(px(12.)).text_color(muted))
                        .child(div().text_sm().truncate().child(q.title.clone())),
                )
                .child(div().text_xs().text_color(muted).truncate().child(details.join(" · ")))
                .when_some(memo, |col, memo| col.child(memo_line(memo, cx)))
                .when_some(hit, |col, hit| col.child(hit_line(hit, cx))),
        )
        .child(Button::new(("archived-question-open", qi)).small().primary().label("Open").tooltip("Ask it again: its conversation goes on").on_click(move |_, window, cx| {
            cx.stop_propagation();
            open_button(window, cx);
        }))
        .child(Button::new(("archived-question-note", qi)).small().ghost().label("Note…").on_click(move |_, window, cx| {
            cx.stop_propagation();
            note(window, cx);
        }))
        .on_click(move |_, window, cx| open_row(window, cx))
        .into_any_element()
}

/// The deferred first, the soonest back first and those with no day after;
/// then the archived, newest first.
fn sort_listed(all: &mut [(Archived, Fields)]) {
    all.sort_by_key(|(a, _)| (a.deferred.is_none(), a.deferred.map(|d| d.until.unwrap_or(u64::MAX)), std::cmp::Reverse(a.meta.archived)));
}

/// When in the day a deferred task comes back: its name and the hour.
const DEFER_AT: [(&str, i32); 3] = [("Morning", 9), ("Afternoon", 14), ("Evening", 19)];

/// The days a task can be put off to, from `now`: a name and how many days
/// ahead, or none for a day not set. The weekend is the coming Saturday,
/// next week its Monday.
fn defer_days(now: u64) -> Vec<(&'static str, Option<i32>)> {
    let weekday = crate::local_time::weekday(now) as i32;
    let saturday = match (6 - weekday).rem_euclid(7) {
        0 => 7,
        n => n,
    };
    let monday = match (1 - weekday).rem_euclid(7) {
        0 => 7,
        n => n,
    };
    // On the weekend itself, "this weekend" is the next one.
    let weekend = if weekday == 6 || weekday == 0 { "Next weekend" } else { "This weekend" };
    vec![
        ("Tomorrow", Some(1)),
        (weekend, Some(saturday)),
        ("Next week", Some(monday)),
        ("In 2 weeks", Some(14)),
        ("In a month", Some(30)),
        ("In 3 months", Some(91)),
        ("In 6 months", Some(182)),
        ("Not sure yet", None),
    ]
}

/// Asks when a task comes back, a day and a time of it, and does `pick`
/// with the answer.
fn defer_dialog(title: String, told: String, window: &mut Window, cx: &mut App, pick: impl Fn(archive::Deferred, &mut Window, &mut App) + 'static) {
    let pick = Rc::new(pick);
    let hour = Rc::new(std::cell::Cell::new(DEFER_AT[0].1));
    window.open_dialog(cx, move |dialog, _, _| {
        let (told, pick, hour) = (told.clone(), pick.clone(), hour.clone());
        dialog.title(title.clone()).w(px(560.)).content(move |content, _, cx| {
            let now = state::now();
            let muted = cx.theme().muted_foreground;
            let at = hour.get();
            let mut times = h_flex().gap_1();
            for (ix, (label, h)) in DEFER_AT.into_iter().enumerate() {
                let hour = hour.clone();
                times = times.child(Button::new(("defer-at", ix)).small().ghost().label(label).selected(at == h).on_click(move |_, window, _| {
                    hour.set(h);
                    window.refresh();
                }));
            }
            let mut choices = div().grid().grid_cols(2).gap_1();
            for (ix, (label, days)) in defer_days(now).into_iter().enumerate() {
                let pick = pick.clone();
                let until = days.map(|d| crate::local_time::at(now, d, at));
                let when = until.map(|u| crate::local_time::day(u, now)).unwrap_or_default();
                choices = choices.child(
                    Button::new(("defer-for", ix))
                        .small()
                        .outline()
                        .w_full()
                        .child(h_flex().w_full().justify_between().gap_2().child(label).child(div().text_color(muted).child(when)))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            pick(archive::Deferred { since: state::now(), until }, window, cx);
                        }),
                );
            }
            content.child(
                v_flex()
                    .gap_3()
                    .child(div().text_sm().text_color(muted).child(told.clone()))
                    .child(h_flex().gap_2().items_center().child(div().text_sm().child("At")).child(times))
                    .child(v_flex().gap_1().child(div().text_sm().child("Back")).child(choices)),
            )
        })
    });
}

/// What the restore dialog is set to.
#[derive(Clone)]
struct Choice {
    /// The PR as it is now: None while gh is asked, Some(None) when
    /// nothing could be told.
    pr: Option<Option<PrNow>>,
    on_branch: bool,
    commits: bool,
    changes: bool,
    summary: bool,
    /// The new branch's name, when it starts from origin; empty for one
    /// named from the title.
    branch: String,
}

/// The branch a restored task is offered: the one it had (its agent or you
/// may have named it by the project's rules), else one named from its title.
fn restored_branch(m: &archive::Meta, template: &str) -> String {
    let had = m.branch.trim();
    if had.is_empty() || had.starts_with('(') { naming::branch_name_as(&m.title, template) } else { had.to_string() }
}

impl Workspace {
    /// Archives a task: one click, nothing is lost. Only an agent in the
    /// middle of a turn is asked about first.
    pub fn archive_task(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let t = &self.projects[pi].tasks[ti];
        if t.main || t.live.side.is_some() || t.live.busy.is_some() {
            return;
        }
        let files = t.live.view.as_ref().map(|v| v.read(cx).sql_at_risk(cx)).unwrap_or_default();
        let again = path.to_path_buf();
        if self.ask_losing_sql(files, window, cx, move |w, window, cx| w.archive_now(&again, None, window, cx)) {
            return;
        }
        let t = &self.projects[pi].tasks[ti];
        if t.live.view.as_ref().is_some_and(|v| v.read(cx).agent_busy()) {
            let (this, path) = (cx.weak_entity(), path.to_path_buf());
            let ask = crate::dialogs::Ask::new("Archive while the agent works?", "Archive", crate::dialogs::Danger::No).told("It is in the middle of a turn: it is stopped, and the conversation so far goes into the archive.");
            crate::dialogs::confirm(window, cx, this, ask, move |this, window, cx| this.archive_now(&path, None, window, cx));
            return;
        }
        self.archive_now(path, None, window, cx);
    }

    /// Defers a task: archived as Archive does, kept from the clean-up, and
    /// back as a paused task on the day chosen here, if one is.
    pub fn defer_task(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let t = &self.projects[pi].tasks[ti];
        if t.main || t.live.side.is_some() || t.live.busy.is_some() {
            return;
        }
        let busy = t.live.view.as_ref().is_some_and(|v| v.read(cx).agent_busy());
        let at_risk = t.live.view.as_ref().map(|v| v.read(cx).sql_at_risk(cx)).unwrap_or_default();
        let mut told = "Its worktree goes, as with Archive; its goal and its agent's conversation are kept and not cleaned up. On the day, it comes back paused, from the current origin or its open PR's branch, its agent told what changed when you open it.".to_string();
        if busy {
            told.push_str(" Its agent is in the middle of a turn: it is stopped.");
        }
        if !at_risk.is_empty() {
            told.push_str(&format!(" {}: an uncommitted transaction or cell changes not saved will be lost.", at_risk.join(", ")));
        }
        let (this, path) = (cx.weak_entity(), path.to_path_buf());
        let title = format!("Defer \"{}\"", t.label());
        defer_dialog(title, told, window, cx, move |deferred, window, cx| {
            let _ = this.update(cx, |w, cx| w.archive_now(&path, Some(deferred), window, cx));
        });
    }

    /// Defers an archived task, changes the day of a deferred one, or with
    /// None makes it an archive like the others; the list is told.
    fn set_deferred(&mut self, file: PathBuf, deferred: Option<archive::Deferred>, listed: Listed, hits: Hits, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.archive_dir.clone();
        cx.spawn_in(window, async move |_, cx| {
            let job = file.clone();
            let done = cx.background_spawn(async move { archive::set_deferred(&root, &job, deferred) }).await;
            let _ = cx.update(|window, cx| match done {
                Ok(()) => {
                    if let Some(all) = listed.borrow_mut().as_mut() {
                        for (item, _) in all.iter_mut().filter(|(item, _)| item.file == file) {
                            item.deferred = deferred;
                        }
                        sort_listed(all);
                    }
                    hits.borrow_mut().forget();
                    window.refresh();
                }
                Err(e) => window.push_notification(Notification::error(e).title("Could not change the archive"), cx),
            });
        })
        .detach();
    }

    /// Stops the task as Pause does, writes its archive (deferred, when it
    /// is), and only once that is read back whole removes its worktree and
    /// local branch.
    pub(super) fn archive_now(&mut self, path: &Path, deferred: Option<archive::Deferred>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let t = &self.projects[pi].tasks[ti];
        if t.main || t.live.side.is_some() || t.live.busy.is_some() {
            return;
        }
        let said = t.live.view.as_ref().and_then(|v| v.read(cx).agent.said.as_ref().map(|s| s.whole.to_string()));
        let kept = t.kept(cx);
        self.stop(path, window, cx);
        let Some((pi, ti)) = self.find(path) else { return };
        let repo = self.projects[pi].path.clone();
        let settings = state::settings();
        let archive_dir = self.archive_dir.clone();
        let chat = self.projects[pi].chats;
        let t = &mut self.projects[pi].tasks[ti];
        t.live.busy = Some(ARCHIVING.into());
        let profiles: Vec<Option<agents::Profile>> = t.sessions.iter().map(|s| settings.profile(&s.profile).cloned()).collect();
        let sessions = t
            .sessions
            .iter()
            .zip(&profiles)
            .map(|(s, p)| archive::SessionMeta {
                profile: s.profile.clone(),
                name: p.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
                kind: p.as_ref().map(|p| p.kind).unwrap_or_default(),
                id: s.id.clone(),
                started: s.started,
                files: Vec::new(),
            })
            .collect();
        let meta = archive::Meta {
            title: t.label(),
            prompt: t.prompt.clone(),
            project: repo.clone(),
            worktree: path.to_path_buf(),
            branch: t.branch.clone(),
            base: t.base.clone(),
            pr: t.live.pr.as_ref().map(|pr| archive::PrMeta { number: pr.number, url: pr.url.clone(), state: pr.state.word().into() }),
            review: t.session.review.clone(),
            said,
            sessions,
            agent: t.agent.clone(),
            note: t.note.clone(),
            created: t.created,
            links: t.links.clone(),
            reviewing: t.review,
            chat,
            kept,
            memo: t.memo.clone(),
            ..Default::default()
        };
        // Archived again after a restore: in the place of the one it came from.
        let key = if !t.archive.is_empty() && !t.archive_keep { t.archive.clone() } else { archive::new_key(&t.branch, state::now()) };
        let dest = archive::file_of(&archive_dir, &repo, &key);
        // A remote task's archive is made and kept on its host: here only its stub.
        let dest = if crate::hosts::is_remote(path) { archive::stub_of(&dest) } else { dest };
        let (branch, unlock, title) = (t.branch.clone(), t.live.locked.is_some(), t.label());
        // A chat taken to a project says where it went.
        let taken = self.projects[pi].chats.then(|| self.projects[pi].tasks[ti].note.clone()).filter(|n| n.starts_with("Taken to "));
        cx.notify();
        let torn_down = self.torn_down(path);
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            torn_down.await;
            let (root, file) = (archive_dir.clone(), dest.clone());
            let job = archive::Job { meta, profiles, dest };
            let task_path = path.clone();
            // Written: whether the archive is there, whatever came after.
            let result = cx
                .background_spawn(async move {
                    archive::write(job).map_err(|e| (false, e))?;
                    // Not deferred, an archive of the same key is not either.
                    archive::set_deferred(&root, &file, deferred).map_err(|e| (false, e))?;
                    // The archive has the task's note: one written on the archive it replaces is of before.
                    let _ = archive::set_memo(&root, &file, None);
                    git::remove_task_worktree(&repo, &task_path, &branch, unlock).map_err(|e| (true, e))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(stays) => {
                        if let Some((pi, ti)) = this.find(&path) {
                            this.projects[pi].tasks.remove(ti);
                        }
                        if let Some(stays) = stays {
                            window.push_notification(Notification::warning(stays), cx);
                        }
                        if let Some(left) = this.dissolve_lonely_groups() {
                            this.switch(&left, window, cx);
                        }
                        let told = match deferred {
                            Some(d) if d.until.is_some() => format!("\"{title}\" comes back {} as a paused task; till then it is with the archived ones, kept.", d.told().trim_start_matches("deferred ")),
                            Some(_) => format!("\"{title}\" is kept with the archived ones, not cleaned up, till you restore it or set a day."),
                            None if taken.is_some() => format!("\"{title}\" is archived: {}. Archived… has it.", taken.as_deref().unwrap_or_default().replacen("Taken", "taken", 1)),
                            None if chat => format!("\"{title}\" is archived with its conversation and files: Archived… brings it back."),
                            None => format!("\"{title}\" is archived with its agent's conversation: the project's + brings it back."),
                        };
                        window.push_notification(Notification::info(told).title(if deferred.is_some() { "Deferred" } else { "Archived" }), cx);
                        this.save(cx);
                        this.read_archived_tickets(cx);
                    }
                    Err((written, e)) => {
                        if let Some(entry) = this.entry_mut(&path) {
                            entry.live.busy = None;
                            if written {
                                entry.archive = key.clone();
                                entry.archive_keep = false;
                            }
                        }
                        let (title, told) = if written {
                            (if deferred.is_some() { "Deferred, but the worktree stays" } else { "Archived, but the worktree stays" }, format!("The archive is written; removing the worktree failed: {e}"))
                        } else {
                            (if deferred.is_some() { "Defer failed" } else { "Archive failed" }, format!("Nothing was removed. {e}"))
                        };
                        window.push_notification(Notification::error(told).title(title), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Archives every task of the project whose PR was merged, after a list.
    pub fn archive_merged(&mut self, project: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(project) else { return };
        let merged: Vec<(PathBuf, String)> = p
            .tasks
            .iter()
            .filter(|t| !t.main && t.live.side.is_none() && t.live.busy.is_none() && t.live.pr.as_ref().is_some_and(|pr| pr.state == crate::pr::PrState::Merged))
            .map(|t| (t.path.clone(), t.label()))
            .collect();
        if merged.is_empty() {
            window.push_notification(Notification::info("No task of this project has a merged PR."), cx);
            return;
        }
        let names = merged.iter().map(|(_, l)| format!("• {l}")).collect::<Vec<_>>().join("\n");
        let description = format!("Each goes into an archive with its agent's conversation; their worktrees and local branches go.\n{names}");
        let this = cx.weak_entity();
        let paths: Vec<PathBuf> = merged.into_iter().map(|(p, _)| p).collect();
        let title = format!("Archive {} merged task{}?", paths.len(), if paths.len() == 1 { "" } else { "s" });
        crate::dialogs::confirm(window, cx, this, crate::dialogs::Ask::new(title, "Archive", crate::dialogs::Danger::No).told(description), move |w, window, cx| {
            for path in &paths {
                w.archive_now(path, None, window, cx);
            }
        });
    }

    /// Deletes the archives older than Settings say, in the background.
    pub(super) fn clean_up_archives(&mut self, cx: &mut Context<Self>) {
        // Java's index of a worktree that is gone, with the archives' sweep.
        cx.background_spawn(async move { crate::lsp::prune_jdtls() }).detach();
        // Worktrees set aside by a run that ended before they were deleted.
        let worktrees: Vec<PathBuf> = self.projects.iter().filter(|p| !crate::hosts::is_remote(&p.path)).map(|p| git::task_worktrees(&p.path)).collect();
        cx.background_spawn(async move { worktrees.iter().for_each(|dir| git::empty_trash(dir)) }).detach();
        let days = state::with_settings(|s| s.archive_keep_days);
        if days == 0 {
            return;
        }
        // Closed questions as long as archived tasks.
        let now = state::now();
        let mut pruned = false;
        for t in self.projects.iter_mut().flat_map(|p| &mut p.tasks) {
            let before = t.questions.len();
            super::questions::prune_closed(&mut t.questions, now, days);
            pruned |= t.questions.len() != before;
        }
        if pruned {
            self.save_later(cx);
        }
        let root = self.archive_dir.clone();
        cx.background_spawn(async move { archive::clean_up(&root, u64::from(days) * 86_400, state::now()) }).detach();
    }

    /// The archived tasks of a project, or of every project in the window,
    /// and the questions closed in their tasks: searched by every field they
    /// have (a note, a prompt, links, commits, what was answered), restored or
    /// asked again, noted, deleted for good. None while presenting: they are
    /// not among the tasks chosen.
    pub fn archived_dialog(&mut self, project: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let projects: Vec<PathBuf> = match project {
            _ if self.is_presenting() => Vec::new(),
            Some(pi) => self.projects.get(pi).map(|p| p.path.clone()).into_iter().collect(),
            // Chats too: of no project, they are in every space's list.
            None => self.projects.iter().enumerate().filter(|(pi, p)| self.in_space(*pi) || p.chats).map(|(_, p)| p.path.clone()).collect(),
        };
        let names: std::collections::HashMap<PathBuf, String> = self.projects.iter().map(|p| (p.path.clone(), p.name.clone())).collect();
        let questions: Questions = Rc::new(RefCell::new(self.closed_questions(&projects, cx)));
        let what = if questions.borrow().is_empty() { "Archived tasks" } else { "Archived tasks and closed questions" };
        let title = match project.and_then(|pi| self.projects.get(pi)) {
            Some(p) => format!("{what} of {}", p.name),
            None => what.to_string(),
        };
        let presenting = self.is_presenting();
        // None while they are read; each with what a search looks in.
        let listed: Listed = Rc::default();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search: title, note, prompt, ticket, PR, branch, commit, date"));
        let root = self.archive_dir.clone();
        {
            let (listed, names) = (listed.clone(), names.clone());
            cx.spawn_in(window, async move |_, cx| {
                let found = cx
                    .background_spawn(async move {
                        archive::list(&root)
                            .into_iter()
                            .filter(|a| projects.contains(&a.meta.project))
                            .map(|a| {
                                let fields = a.fields(names.get(&a.meta.project).map(String::as_str).unwrap_or_default());
                                (a, fields)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                let mut found = found;
                sort_listed(&mut found);
                *listed.borrow_mut() = Some(found);
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
        }
        let refresh = cx.subscribe_in(&query, window, |_, _, event: &InputEvent, window, _| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
            }
        });
        let listening = Rc::new(refresh);
        let this = cx.weak_entity();
        let focused = Rc::new(std::cell::Cell::new(false));
        let several = project.is_none();
        let hits: Hits = Rc::default();
        let shows = Rc::new(std::cell::Cell::new(Shows::saved()));
        let which = Rc::new(std::cell::Cell::new(Which::All));
        window.open_dialog(cx, move |dialog, _, _| {
            let (listed, questions, query, this, focused, names, _keep) = (listed.clone(), questions.clone(), query.clone(), this.clone(), focused.clone(), names.clone(), listening.clone());
            let (hits, shows, which) = (hits.clone(), shows.clone(), which.clone());
            // Enter in the search reaches the dialog: the list stays.
            dialog.title(title.clone()).w(px(720.)).on_ok(|_, _, _| false).content(move |content, window, cx| {
                if !focused.replace(true) {
                    let query = query.clone();
                    window.defer(cx, move |window, cx| query.read(cx).focus_handle(cx).focus(window, cx));
                }
                let muted = cx.theme().muted_foreground;
                let typed = query.read(cx).value().to_string();
                let words = crate::found::words(&typed);
                let asked = questions.borrow();
                let shown = listed.borrow();
                let state = which.get();
                // Kinds the list has: a kind chosen of none shows all.
                let present = match shown.as_ref() {
                    Some(all) => *hits.borrow_mut().present.get_or_insert_with(|| present_of(all, &asked)),
                    None => [false, false, !asked.is_empty()],
                };
                let kind = match shows.get() {
                    Shows::Tasks if !present[0] => Shows::All,
                    Shows::Reviews if !present[1] => Shows::All,
                    Shows::Questions if !present[2] => Shows::All,
                    kind => kind,
                };
                {
                    let mut search = hits.borrow_mut();
                    if search.query != typed {
                        *search = Search { query: typed.clone(), present: search.present, ..Default::default() };
                    }
                    if search.shows != Some((kind, state)) {
                        search.shows = Some((kind, state));
                        search.rows = None;
                        search.counts = None;
                        search.hits.clear();
                    }
                }
                let mut counts = None;
                let mut list = v_flex().id("archived-list").gap_0p5().max_h(px(460.)).overflow_y_scroll();
                match shown.as_ref() {
                    _ if presenting => list = list.child(div().text_sm().text_color(muted).child("Not shown while presenting.")),
                    None => list = list.child(div().text_sm().text_color(muted).child("Reading…")),
                    Some(all) if all.is_empty() && asked.is_empty() => list = list.child(div().text_sm().text_color(muted).child("No task archived yet. A task's menu has Archive: its worktree goes, its goal and its agent's conversation stay here. Defer… keeps it from the clean-up and brings it back on a day.")),
                    Some(all) => {
                        let mut any = false;
                        // Archives whose task is restored and here: its path, and whether the
                        // archive keeps work that did not come back.
                        let live: std::collections::HashMap<String, (PathBuf, bool)> = this
                            .upgrade()
                            .map(|w| w.read(cx).projects.iter().flat_map(|p| &p.tasks).filter(|t| !t.archive.is_empty()).map(|t| (t.archive.clone(), (t.path.clone(), t.archive_keep))).collect())
                            .unwrap_or_default();
                        let rows = {
                            let mut search = hits.borrow_mut();
                            let found = search.found.get_or_insert_with(|| found_of(all, &asked, &words)).clone();
                            counts = Some(*search.counts.get_or_insert_with(|| counts_of(all, &asked, &found, kind, state)));
                            search.rows.get_or_insert_with(|| rows_of(all, &asked, &found, kind, state)).clone()
                        };
                        // Deferred and the rest apart, when there are both.
                        let both = rows.iter().any(|r| matches!(r, Row::Task(i) if all[*i].0.deferred.is_some())) && rows.iter().any(|r| !matches!(r, Row::Task(i) if all[*i].0.deferred.is_some()));
                        let closed = rows.iter().any(|r| matches!(r, Row::Question(_)));
                        let mut heading: Option<bool> = None;
                        for row in rows {
                            any = true;
                            let deferred_row = matches!(row, Row::Task(i) if all[i].0.deferred.is_some());
                            if both && heading != Some(deferred_row) {
                                heading = Some(deferred_row);
                                let label = match (deferred_row, closed) {
                                    (true, _) => "Deferred: kept, back on their day",
                                    (false, false) => "Archived",
                                    (false, true) => "Archived and closed",
                                };
                                list = list.child(div().pt_1().px_2().text_xs().text_color(muted).child(label));
                            }
                            let ix = match row {
                                Row::Question(qi) => {
                                    list = list.child(question_row(qi, &asked[qi], &words, several.then(|| names.get(&asked[qi].0.project).cloned().unwrap_or_default()), &hits, &this, &questions, cx));
                                    continue;
                                }
                                Row::Task(ix) => ix,
                            };
                            let (item, fields) = &all[ix];
                            let deferred = item.deferred;
                            let m = &item.meta;
                            let mut details = Vec::new();
                            if several {
                                details.push(names.get(&m.project).cloned().unwrap_or_default());
                            }
                            details.push(m.branch.clone());
                            if let Some(pr) = &m.pr {
                                details.push(format!("PR #{} {}", pr.number, pr.state));
                            }
                            match deferred {
                                Some(d) => details.push(d.told()),
                                None => details.push(format!("archived {}", archive::date(m.archived))),
                            }
                            if !m.unpushed.is_empty() || !m.uncommitted.is_empty() {
                                details.push("with work on no remote".into());
                            }
                            details.push(size(item.size));
                            let live = live.get(&item.key()).cloned();
                            if let Some((_, keep)) = &live {
                                details.insert(0, if *keep { "restored, in the list; this keeps what did not come back".into() } else { "restored, in the list".into() });
                            }
                            let prompt = m.prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().to_string();
                            let memo = super::notes::first_line(&item.memo).map(str::to_string);
                            let hit = hit_of(&hits, &item.file.to_string_lossy(), || fields.hit(&words, TASK_SHOWN));
                            let (restore_item, delete_item, row_item) = (item.clone(), item.clone(), item.clone());
                            let (a, b, c, listed) = (this.clone(), this.clone(), this.clone(), listed.clone());
                            // Deferred: another day, or an archive like the others; archived: deferred.
                            let (day, undefer) = (this.clone(), this.clone());
                            let (day_file, undefer_file, day_listed, undefer_listed) = (item.file.clone(), item.file.clone(), listed.clone(), listed.clone());
                            let day_title = m.title.clone();
                            list = list.child(
                                h_flex()
                                    .id(("archived", ix))
                                    .gap_2()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().accent))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().text_sm().truncate().child(m.title.clone()))
                                            .child(div().text_xs().text_color(muted).truncate().child(details.join(" · ")))
                                            .when(!prompt.is_empty() && prompt.trim() != m.title.trim(), |col| col.child(div().text_xs().text_color(muted).truncate().child(prompt)))
                                            .when_some(memo, |col, memo| col.child(memo_line(memo, cx)))
                                            .when_some(hit, |col, hit| col.child(hit_line(hit, cx))),
                                    )
                                    .map(|row| match live.clone() {
                                        // Restored twice, two tasks would write one archive.
                                        Some((path, _)) => row.child(Button::new(("archived-open", ix)).small().primary().label("Open").tooltip("Restored already: go to the task").on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            window.close_dialog(cx);
                                            let _ = a.update(cx, |w, cx| w.switch(&path, window, cx));
                                        })),
                                        None => row.child(Button::new(("archived-restore", ix)).small().primary().label("Restore…").on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            window.close_dialog(cx);
                                            let item = restore_item.clone();
                                            let _ = a.update(cx, |w, cx| w.restore_dialog(item, window, cx));
                                        })),
                                    })
                                    .when(live.is_none(), |row| row.child(Button::new(("archived-defer", ix)).small().ghost().label(if deferred.is_some() { "Day…" } else { "Defer…" }).on_click({
                                        let day_hits = hits.clone();
                                        move |_, window, cx| {
                                        cx.stop_propagation();
                                        let (this, file, listed, hits) = (day.clone(), day_file.clone(), day_listed.clone(), day_hits.clone());
                                        let told = "It stays with the archived tasks, kept from the clean-up; on the day it comes back paused, from the current origin or its open PR's branch.".to_string();
                                        defer_dialog(format!("Defer \"{day_title}\""), told, window, cx, move |d, window, cx| {
                                            let _ = this.update(cx, |w, cx| w.set_deferred(file.clone(), Some(d), listed.clone(), hits.clone(), window, cx));
                                        });
                                    }})))
                                    .when(deferred.is_some(), |row| {
                                        let undefer_hits = hits.clone();
                                        row.child(Button::new(("archived-undefer", ix)).small().ghost().label("Archive").tooltip("An archive like the others: no day, cleaned up in time").on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            let _ = undefer.update(cx, |w, cx| w.set_deferred(undefer_file.clone(), None, undefer_listed.clone(), undefer_hits.clone(), window, cx));
                                        }))
                                    })
                                    .child({
                                        let (this, file, memo, title, listed, hits) = (this.clone(), item.file.clone(), item.memo.clone(), m.title.clone(), listed.clone(), hits.clone());
                                        Button::new(("archived-note", ix)).small().ghost().label("Note…").on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            let (this, file, listed, hits) = (this.clone(), file.clone(), listed.clone(), hits.clone());
                                            super::notes::memo_dialog(format!("Note on \"{title}\""), memo.clone(), window, cx, move |memo, window, cx| {
                                                let _ = this.update(cx, |w, cx| w.set_archived_memo(file.clone(), memo, listed.clone(), hits.clone(), window, cx));
                                            });
                                        })
                                    })
                                    .child(Button::new(("archived-delete", ix)).small().ghost().label("Delete…").on_click({
                                        let hits = hits.clone();
                                        move |_, window, cx| {
                                            cx.stop_propagation();
                                            let item = delete_item.clone();
                                            let _ = b.update(cx, |w, cx| w.delete_archived_dialog(item, listed.clone(), hits.clone(), window, cx));
                                        }
                                    }))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let item = row_item.clone();
                                        let _ = c.update(cx, |w, cx| match &live {
                                            Some((path, _)) => w.switch(path, window, cx),
                                            None => w.restore_dialog(item, window, cx),
                                        });
                                    }),
                            );
                        }
                        if !any {
                            list = list.child(div().text_sm().text_color(muted).child("None matches."));
                        }
                    }
                }
                drop(asked);
                drop(shown);
                use gpui_kit::component::button::ButtonGroup;
                // A switch whose rows would be none is grey, the one chosen aside.
                let grey = |n: Option<usize>, chosen: bool| !chosen && n == Some(0);
                // Kinds the list has none of are not offered.
                let kinds: Vec<usize> = (0..SHOWS.len()).filter(|&i| i == 0 || present[i - 1]).collect();
                let switch = (kinds.len() > 2).then(|| {
                    let shows = shows.clone();
                    let offered = kinds.clone();
                    ButtonGroup::new("archived-shows")
                        .small()
                        .outline()
                        .children(kinds.iter().map(|&i| {
                            let (each, label) = SHOWS[i];
                            Button::new(SharedString::from(format!("archived-shows-{}", label.to_lowercase()))).label(label).selected(kind == each).disabled(grey(counts.map(|c| c.0[i]), kind == each))
                        }))
                        .on_click(move |clicked: &Vec<usize>, window, _| {
                            if let Some(each) = clicked.first().and_then(|&ix| offered.get(ix)).map(|&i| SHOWS[i].0) {
                                shows.set(each);
                                each.save();
                                window.refresh();
                            }
                        })
                });
                let states = (present[0] || present[1]).then(|| {
                    let which = which.clone();
                    ButtonGroup::new("archived-which")
                        .xsmall()
                        .ghost()
                        .children(WHICH.iter().enumerate().map(|(i, &(each, label))| {
                            Button::new(SharedString::from(format!("archived-which-{}", label.to_lowercase().replace(' ', "-")))).label(label).selected(state == each).disabled(grey(counts.map(|c| c.1[i]), state == each))
                        }))
                        .on_click(move |clicked: &Vec<usize>, window, _| {
                            if let Some(&(each, _)) = clicked.first().and_then(|&ix| WHICH.get(ix)) {
                                which.set(each);
                                window.refresh();
                            }
                        })
                });
                content.child(v_flex().gap_2().child(h_flex().gap_2().child(div().flex_1().child(Input::new(&query))).children(switch)).children(states).child(list))
            })
        });
    }

    /// The closed questions of the tasks of `projects`, the latest first.
    fn closed_questions(&self, projects: &[PathBuf], cx: &App) -> Vec<(ClosedQuestion, crate::found::Fields)> {
        let mut all = Vec::new();
        for (pi, p) in self.projects.iter().enumerate().filter(|(_, p)| projects.contains(&p.path)) {
            for (ti, t) in p.tasks.iter().enumerate() {
                for q in t.questions.iter().filter(|q| q.closed > 0) {
                    let of = if t.main { "main".to_string() } else { self.task_title(pi, ti, cx) };
                    let cq = ClosedQuestion { task: t.path.clone(), project: p.path.clone(), n: q.id, title: q.title.clone(), of, closed: q.closed, memo: q.memo.clone() };
                    all.push((cq, super::notes::question_fields(q)));
                }
            }
        }
        all.sort_by_key(|(q, _)| std::cmp::Reverse(q.closed));
        all
    }

    /// A note on an archived task, written beside its archive; the list is told.
    fn set_archived_memo(&mut self, file: PathBuf, memo: String, listed: Listed, hits: Hits, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.archive_dir.clone();
        let names: std::collections::HashMap<PathBuf, String> = self.projects.iter().map(|p| (p.path.clone(), p.name.clone())).collect();
        cx.spawn_in(window, async move |_, cx| {
            let (job, text) = (file.clone(), memo.clone());
            let done = cx.background_spawn(async move { archive::set_memo(&root, &job, Some(&text)) }).await;
            let _ = cx.update(|window, cx| match done {
                Ok(()) => {
                    if let Some(all) = listed.borrow_mut().as_mut() {
                        for (item, fields) in all.iter_mut().filter(|(item, _)| item.file == file) {
                            item.memo = memo.clone();
                            *fields = item.fields(names.get(&item.meta.project).map(String::as_str).unwrap_or_default());
                        }
                    }
                    hits.borrow_mut().forget();
                    window.refresh();
                }
                Err(e) => window.push_notification(Notification::error(e).title("Could not write the note"), cx),
            });
        })
        .detach();
    }

    /// Deletes an archive for good, after saying what goes with it.
    fn delete_archived_dialog(&mut self, item: Archived, listed: Listed, hits: Hits, window: &mut Window, cx: &mut Context<Self>) {
        let m = item.meta.clone();
        let mut description = "Its agent's conversation goes with it.".to_string();
        if !m.unpushed.is_empty() {
            description.push_str(&format!("\n{} commit(s) that were on no remote are lost.", m.unpushed.len()));
        }
        if !m.uncommitted.is_empty() {
            description.push_str(&format!("\nUncommitted changes to {} file(s) are lost.", m.uncommitted.len()));
        }
        let ask = crate::dialogs::Ask::new(format!("Delete the archive of \"{}\"?", m.title), "Delete", crate::dialogs::Danger::GoneForGood).told(description);
        let this = cx.weak_entity();
        crate::dialogs::confirm(window, cx, this, ask, move |_, window, cx| {
            let (file, listed, hits) = (item.file.clone(), listed.clone(), hits.clone());
            window
                .spawn(cx, async move |cx| {
                    let job = file.clone();
                    let gone = cx.background_spawn(async move { archive::delete(&job) }).await;
                    let _ = cx.update(|window, cx| match gone {
                        Ok(()) => {
                            if let Some(all) = listed.borrow_mut().as_mut() {
                                all.retain(|(a, _)| a.file != file);
                            }
                            hits.borrow_mut().forget();
                            window.refresh();
                        }
                        Err(e) => window.push_notification(Notification::error(e.to_string()).title("Could not delete the archive"), cx),
                    });
                })
                .detach();
        });
    }

    /// How to bring an archived task back: where from, its work, its
    /// conversation. Its PR is asked about meanwhile.
    pub fn restore_dialog(&mut self, item: Archived, window: &mut Window, cx: &mut Context<Self>) {
        // Restored already: a second task of it would write the same archive.
        let key = item.key();
        if let Some(path) = self.projects.iter().flat_map(|p| &p.tasks).find(|t| t.archive == key).map(|t| t.path.clone()) {
            return self.switch(&path, window, cx);
        }
        let Some(pi) = self.project_at(&item.meta.project) else {
            let told = format!("Its project, {}, is not in the list: add it first.", item.meta.project.display());
            window.push_notification(Notification::error(told).title("Restore"), cx);
            return;
        };
        let repo = self.projects[pi].path.clone();
        let m = item.meta.clone();
        let summary = state::with_settings(|s| s.restore_summary);
        let choice = Rc::new(RefCell::new(Choice { pr: if m.pr.is_some() { None } else { Some(None) }, on_branch: false, commits: true, changes: true, summary, branch: String::new() }));
        let branch_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(restored_branch(&m, &self.branch_template_of(&m.project)), window, cx);
            input
        });
        let typed = cx.subscribe_in(&branch_input, window, |_, _, event: &InputEvent, window, _| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
            }
        });
        let typed = Rc::new(typed);
        if let Some(number) = m.pr.as_ref().map(|p| p.number) {
            let choice = choice.clone();
            cx.spawn_in(window, async move |_, cx| {
                let now = cx.background_spawn(async move { crate::pr::by_number(&repo, number) }).await;
                let now = now.map(|(pr, head)| PrNow { state: pr.state, head });
                let mut c = choice.borrow_mut();
                c.on_branch = now.as_ref().is_some_and(|p| matches!(p.state, crate::pr::PrState::Open | crate::pr::PrState::Draft) && !p.head.is_empty());
                c.pr = Some(now);
                drop(c);
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
        }
        let profiles = state::with_settings(|s| s.agents.clone());
        let fallback = self.project_profile(pi);
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (choice, m, this, item, branch_input, _typed) = (choice.clone(), m.clone(), this.clone(), item.clone(), branch_input.clone(), typed.clone());
            let memo = item.memo.clone();
            let muted = cx.theme().muted_foreground;
            let c = choice.borrow().clone();
            let pr_now = c.pr.clone().flatten();
            let offer = archive::offer(&m, pr_now.as_ref(), &profiles, fallback.as_ref(), c.summary);
            let resumable = !matches!(archive::offer(&m, pr_now.as_ref(), &profiles, fallback.as_ref(), false).conversation, Conversation::Summary { .. });
            let pr_line = match (&m.pr, &c.pr) {
                (None, _) => "It had no pull request.".to_string(),
                (Some(p), None) => format!("PR #{}: asking GitHub…", p.number),
                (Some(p), Some(Some(now))) => format!("PR #{}: {}", p.number, now.state.word()),
                (Some(p), Some(None)) => format!("PR #{}: {} when archived; gh could not tell now", p.number, p.state),
            };
            let pr_branch = offer.pr_branch.clone();
            let set = |change: fn(&mut Choice, bool)| {
                let choice = choice.clone();
                move |on: bool, window: &mut Window| {
                    change(&mut choice.borrow_mut(), on);
                    window.refresh();
                }
            };
            let (to_origin, to_branch) = (set(|c, _| c.on_branch = false), set(|c, _| c.on_branch = true));
            let (full, short) = (set(|c, _| c.summary = false), set(|c, _| c.summary = true));
            let (commits, changes) = (set(|c, on| c.commits = on), set(|c, on| c.changes = on));
            let conversation = match &offer.conversation {
                Conversation::Resume { profile, id, .. } => format!("{} resumes session {}: the whole conversation, then a short note of what changed since.", profile.name, archive::prefix(id, 8)),
                Conversation::Summary { profile: Some(p), why } => format!("{} starts a new session, told the task, what was said last and what changed since ({why}).", p.name),
                Conversation::Summary { profile: None, .. } => "No agent is set up: the task opens with a shell.".to_string(),
            };
            let on_branch = c.on_branch && pr_branch.is_some();
            let new_branch = branch_input.read(cx).value().trim().to_string();
            let problem = if on_branch { None } else { naming::branch_problem(&new_branch) };
            let restore = {
                let (choice, item, new_branch) = (choice.clone(), item.clone(), new_branch.clone());
                move |window: &mut Window, cx: &mut App| {
                    if problem.is_some() {
                        return;
                    }
                    let mut c = choice.borrow().clone();
                    c.branch = new_branch.clone();
                    window.close_dialog(cx);
                    let _ = this.update(cx, |w, cx| w.restore_archived(item.clone(), c, false, window, cx));
                }
            };
            dialog
                .title(format!("Restore \"{}\"", m.title))
                .w(px(620.))
                // Enter in the branch name reaches the dialog: it restores, as the button does.
                .on_ok({
                    let restore = restore.clone();
                    move |_, window, cx| {
                        restore(window, cx);
                        false
                    }
                })
                .content(move |content, _, cx| {
                    let mut form = v_flex()
                        .gap_3()
                        .child(div().text_sm().child(format!("Archived {} from the branch {}. {pr_line}", archive::date(m.archived), m.branch)))
                        .when(!memo.is_empty(), |form| {
                            form.child(div().text_sm().px_2().py_1().rounded_md().bg(cx.theme().muted).whitespace_normal().child(memo.clone()))
                        })
                        .child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().child("Start from"))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child({
                                            let to_origin = to_origin.clone();
                                            Button::new("restore-origin").small().outline().label("A new branch from origin").selected(!on_branch).on_click(move |_, window, _| to_origin(false, window))
                                        })
                                        .when_some(pr_branch.clone(), |row, head| {
                                            let to_branch = to_branch.clone();
                                            row.child(Button::new("restore-branch").small().outline().label(format!("Continue on its branch {head}")).selected(on_branch).on_click(move |_, window, _| to_branch(true, window)))
                                        }),
                                )
                                .child(div().text_xs().text_color(muted).child(if on_branch {
                                    "Its PR is still open: its work is not in main yet, so the PR's branch is fetched and checked out."
                                } else {
                                    "As a new task is made: the current origin, on a new branch."
                                })),
                        );
                    if !on_branch {
                        let danger = cx.theme().danger;
                        form = form.child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().child("Branch"))
                                .child(Input::new(&branch_input).small())
                                .child(match problem {
                                    Some(problem) => div().text_xs().text_color(danger).child(problem),
                                    None => div().text_xs().text_color(muted).child("Named from the title, as a new task's; a name that is taken gets a number."),
                                }),
                        );
                    }
                    if offer.commits > 0 || offer.changes > 0 {
                        let mut work = v_flex().gap_1().child(div().text_sm().child("Work that was on no remote"));
                        if offer.commits > 0 {
                            let commits = commits.clone();
                            work = work.child(Checkbox::new("restore-commits").label(format!("Bring back {} commit{} (cherry-picked)", offer.commits, if offer.commits == 1 { "" } else { "s" })).checked(c.commits).on_click(move |on, window, _| commits(*on, window)));
                        }
                        if offer.changes > 0 {
                            let changes = changes.clone();
                            work = work.child(Checkbox::new("restore-changes").label(format!("Bring back uncommitted changes to {} file{}", offer.changes, if offer.changes == 1 { "" } else { "s" })).checked(c.changes).on_click(move |on, window, _| changes(*on, window)));
                        }
                        form = form.child(work.child(div().text_xs().text_color(muted).child("What does not apply cleanly is kept and the agent is told where; the archive keeps it too.")));
                    }
                    let mut agent = v_flex().gap_1().child(div().text_sm().child("The agent"));
                    if resumable {
                        agent = agent.child(
                            h_flex()
                                .gap_1()
                                .child({
                                    let full = full.clone();
                                    Button::new("restore-full").small().outline().label("The full conversation").selected(!c.summary).on_click(move |_, window, _| full(false, window))
                                })
                                .child({
                                    let short = short.clone();
                                    Button::new("restore-summary").small().outline().label("A summary only").selected(c.summary).on_click(move |_, window, _| short(true, window))
                                }),
                        );
                    }
                    form = form.child(agent.child(div().text_xs().text_color(muted).child(conversation.clone())));
                    content.child(form)
                })
                .footer({
                    let restore = restore.clone();
                    h_flex().justify_end().child(Button::new("restore-start").primary().label("Restore").disabled(problem.is_some()).on_click(move |_, window, cx| restore(window, cx)))
                })
        });
    }

    /// The agent a project's new tasks run, as a profile.
    fn project_profile(&self, pi: usize) -> Option<agents::Profile> {
        let id = self.project_agent(pi);
        agents::profile_of(&self.projects.get(pi)?.path, &id)
    }

    /// Deferred tasks whose day came are restored as Restore would, from
    /// origin or their open PR's branch, and left paused: nothing starts
    /// till they are opened. Not while presenting; a task restored from
    /// the same archive already is not made twice.
    pub(super) fn wake_deferred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_presenting() {
            return;
        }
        let projects: Vec<PathBuf> = self.projects.iter().map(|p| p.path.clone()).collect();
        let root = self.archive_dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            let now = state::now();
            let due: Vec<(Archived, Option<PrNow>)> = cx
                .background_spawn(async move {
                    archive::list(&root)
                        .into_iter()
                        .filter(|a| a.deferred.is_some_and(|d| d.due(now)) && projects.contains(&a.meta.project))
                        .map(|a| {
                            let pr = a.meta.pr.as_ref().and_then(|pr| crate::pr::by_number(&a.meta.project, pr.number)).map(|(pr, head)| PrNow { state: pr.state, head });
                            (a, pr)
                        })
                        .collect()
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                for (item, pr) in due {
                    if this.waking.waking.contains(&item.file) || this.waking.wake_failed.contains(&item.file) {
                        continue;
                    }
                    let key = item.key();
                    if this.projects.iter().flat_map(|p| &p.tasks).any(|t| t.archive == key) {
                        // Restored by hand already: only its day goes.
                        let (root, file) = (this.archive_dir.clone(), item.file.clone());
                        cx.background_spawn(async move { archive::set_deferred(&root, &file, None) }).detach();
                        continue;
                    }
                    let on_branch = pr.as_ref().is_some_and(|p| matches!(p.state, crate::pr::PrState::Open | crate::pr::PrState::Draft) && !p.head.is_empty());
                    let summary = state::with_settings(|s| s.restore_summary);
                    let choice = Choice { pr: Some(pr), on_branch, commits: true, changes: true, summary, branch: String::new() };
                    this.waking.waking.insert(item.file.clone());
                    this.restore_archived(item, choice, true, window, cx);
                }
            });
        })
        .detach();
    }

    /// Brings an archived task back as a new task: its worktree made and
    /// its work and sessions put back in the background, then its agent
    /// started on the same conversation (or a summary) and told what
    /// changed since. A deferred one come back on its own (`woke`) is left
    /// paused, out of view: that is done when it is opened.
    fn restore_archived(&mut self, item: Archived, choice: Choice, woke: bool, window: &mut Window, cx: &mut Context<Self>) {
        let m = item.meta.clone();
        let Some(pi) = self.project_at(&m.project) else { return };
        let repo = self.projects[pi].path.clone();
        let settings = state::settings();
        let pr_now = choice.pr.clone().flatten();
        let fallback = self.project_profile(pi);
        let offer = archive::offer(&m, pr_now.as_ref(), &settings.agents, fallback.as_ref(), choice.summary);
        let start = match (&offer.pr_branch, choice.on_branch) {
            (Some(head), true) => Start::PrBranch(head.clone()),
            _ => Start::Origin,
        };
        // Its sessions' files go to profiles of the same kind only.
        let profiles: Vec<Option<agents::Profile>> = m.sessions.iter().map(|s| settings.profile(&s.profile).filter(|p| p.kind == s.kind).cloned()).collect();
        let wanted = match &start {
            Start::Origin if choice.branch.trim().is_empty() => restored_branch(&m, &self.branch_template_of(&m.project)),
            Start::Origin => choice.branch.trim().to_string(),
            Start::PrBranch(head) => head.clone(),
        };
        // Where it shows till its worktree is there: no task's path.
        let placeholder = git::task_worktree_dir(&repo, &format!("{wanted}.restoring-{}", state::now()));
        let p = &mut self.projects[pi];
        if !woke {
            p.collapsed = false;
        }
        p.tasks.push(TaskEntry { rec: crate::state::TaskRecord { path: placeholder.clone(), branch: wanted.clone(), title: m.title.clone(), last_active: state::now(), created: state::now(), ..Default::default() }, live: TaskLive { busy: Some("restoring…".into()), ..Default::default() }, ..Default::default() });
        // Asked for: in view at once. One coming back on its own stays out of it, and has no draft.
        let told_first = !matches!(offer.conversation, Conversation::Summary { profile: None, .. });
        let stage = if woke { super::pending::Stage::default() } else { self.making(&placeholder, true, told_first, window, cx) };
        cx.notify();
        let file = item.file.clone();
        let key = item.key();
        let (root, was_deferred) = (self.archive_dir.clone(), item.deferred.is_some());
        let (copy_env, job_meta) = (settings.copy_env, m.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result: Result<archive::Restored, String> = cx
                .background_spawn(async move {
                    stage.set("Making its worktree, putting its work back");
                    let branch = if matches!(start, Start::Origin) { git::free_branch_name(&repo, &wanted) } else { wanted };
                    let plan = archive::Plan { start, branch, commits: choice.commits, changes: choice.changes, profiles, copy_env };
                    let restored = archive::restore(&repo, &file, &job_meta, &plan)?;
                    // Back: it does not come back again; an archive like the others.
                    if was_deferred {
                        let _ = archive::set_deferred(&root, &file, None);
                    }
                    Ok(restored)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let restored = match result {
                    Ok(restored) => restored,
                    Err(e) => {
                        let draft = this.unmade(&placeholder, window, cx);
                        if woke {
                            this.waking.waking.remove(&item.file);
                            this.waking.wake_failed.insert(item.file.clone());
                            let told = format!("\"{}\" stays deferred: {e}\nRestore it from the archived tasks when that is mended.", m.title);
                            window.push_notification(Notification::error(told).title("A deferred task could not come back"), cx);
                        } else {
                            window.push_notification(Notification::error(super::pending::with_draft(e, draft, cx)).title("Could not restore the task"), cx);
                        }
                        return cx.notify();
                    }
                };
                this.waking.waking.remove(&item.file);
                let Some(entry) = this.entry_mut(&placeholder) else { return };
                let path = restored.path.clone();
                entry.path = path.clone();
                entry.branch = restored.branch.clone();
                entry.live.busy = None;
                entry.prompt = m.prompt.clone();
                entry.agent = m.agent.clone();
                entry.links = m.links.clone();
                entry.links_read = !m.links.is_empty();
                entry.memo = item.memo.clone();
                entry.review = m.reviewing;
                // Shown as they were; what its folder has is seen, not found again as new.
                entry.session.kept = m.kept.clone();
                entry.session.results_seen = state::now();
                entry.base = restored.base.clone();
                entry.archive = key.clone();
                entry.archive_keep = restored.left_something();
                entry.sessions = m.sessions.iter().map(|s| state::AgentSession { profile: s.profile.clone(), id: s.id.clone(), started: s.started }).collect();
                let text = match &offer.conversation {
                    Conversation::Resume { session, .. } => {
                        // The one resumed is the one it runs: the last.
                        let resumed = entry.sessions.remove(*session);
                        entry.sessions.push(resumed);
                        Some(archive::note(&m, pr_now.as_ref(), &restored))
                    }
                    Conversation::Summary { profile: Some(profile), .. } => {
                        let id = profile.adapter().chooses_session_id().then(agents::uuid);
                        entry.sessions.push(state::AgentSession { profile: profile.id.clone(), id, started: state::now() });
                        entry.fresh = true;
                        Some(archive::summary(&m, pr_now.as_ref(), &restored))
                    }
                    Conversation::Summary { profile: None, .. } => None,
                };
                let mut problems = Vec::new();
                this.read_archived_tickets(cx);
                // Looked at while it came back: in view where it is now.
                this.made_at(&placeholder, &path);
                if woke {
                    if let Some(entry) = this.entry_mut(&path) {
                        entry.woke = Some(text.unwrap_or_default());
                    }
                    if this.active.as_deref() == Some(path.as_path()) {
                        this.switch(&path, window, cx);
                    }
                } else {
                    this.made(&path, text.map(|text| (text, true)), Vec::new(), window, cx);
                    this.task_made(&path, window, cx);
                }
                for (what, applied) in [("The commits on no remote", &restored.commits), ("The uncommitted changes", &restored.changes)] {
                    if let Applied::Failed { why, kept } = applied {
                        problems.push(format!("{what} did not apply ({why}); kept at {kept}."));
                    }
                }
                if woke && problems.is_empty() {
                    let told = format!("\"{}\" is back on {}, paused: its agent is told what changed when you open it.", m.title, restored.branch);
                    window.push_notification(Notification::info(told).title("A deferred task is back"), cx);
                } else if woke {
                    problems.push("The archive keeps them too.".into());
                    window.push_notification(Notification::warning(problems.join("\n")).title(format!("\"{}\" is back, not all of its work", m.title)), cx);
                } else if problems.is_empty() {
                    window.push_notification(Notification::info(format!("\"{}\" is back on {}.", m.title, restored.branch)).title("Restored"), cx);
                } else {
                    problems.push("The archive keeps them too.".into());
                    window.push_notification(Notification::warning(problems.join("\n")).title("Restored, not all of its work"), cx);
                }
                this.save(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Removes a worktree an agent made for itself; its branch goes when
    /// nothing on it would be lost. Asks first when it has uncommitted changes.
    pub fn remove_side(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ti)) = self.find(path) else { return };
        let t = &self.projects[pi].tasks[ti];
        let Some(side) = t.live.side.as_ref().filter(|_| t.live.busy.is_none()) else { return };
        if !side.dirty {
            return self.remove_side_now(path, window, cx);
        }
        let (this, path) = (cx.weak_entity(), path.to_path_buf());
        let ask = crate::dialogs::Ask::new("Remove the agent's worktree?", "Remove", crate::dialogs::Danger::GoneForGood)
            .told("It has changes that are not committed: they are lost. Its commits stay on its branch unless they are on a remote or another branch already.");
        crate::dialogs::confirm(window, cx, this, ask, move |this, window, cx| this.remove_side_now(&path, window, cx));
    }

    fn remove_side_now(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(path, window, cx);
        let Some((pi, ti)) = self.find(path) else { return };
        let repo = self.projects[pi].path.clone();
        let entry = &mut self.projects[pi].tasks[ti];
        entry.live.busy = Some("removing…".into());
        let (path, branch) = (path.to_path_buf(), entry.branch.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let job_path = path.clone();
            let result = cx.background_spawn(async move { git::remove_side_worktree(&repo, &job_path, &branch) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(kept) => {
                        if let Some((pi, ti)) = this.find(&path) {
                            this.projects[pi].tasks.remove(ti);
                        }
                        if let Some(kept) = kept {
                            window.push_notification(Notification::info(kept).title("Worktree removed"), cx);
                        }
                    }
                    Err(e) => {
                        if let Some(entry) = this.entry_mut(&path) {
                            entry.live.busy = None;
                        }
                        window.push_notification(Notification::error(e).title("Could not remove the worktree"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Deferred tasks coming back now, and those that could not: told once.
#[derive(Default)]
pub(super) struct Waking {
    /// Deferred tasks coming back now, and those that could not: told once.
    pub(super) waking: std::collections::HashSet<PathBuf>,
    pub(super) wake_failed: std::collections::HashSet<PathBuf>,
}

#[cfg(all(test, unix))]
#[path = "archive_ui/tests/archive_ui.rs"]
mod tests;

#[cfg(test)]
#[path = "archive_ui/tests/branch.rs"]
mod branch_tests;
