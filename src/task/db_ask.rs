//! A query the task's agent asks to have run on a database, or on several
//! (tenants) at once (`run_sql` of ideae's MCP server, `db::for_agents`):
//! shown to the user when the task is in view, with the statement and where
//! it is to run, to run or decline, some of the targets left out if they
//! like; until then the task waits in Needs you. Run, it goes to each in turn
//! on a connection of its own, read-only, and the agent is told each one's
//! rows or error; the task's end stops it.

use super::*;
use crate::db::for_agents::{self, Target};
use crate::mcp::Answer;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogId;
use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub struct DbAsk {
    /// Which ask it is: its question's buttons act on it alone, not on one asked since.
    id: u64,
    targets: Vec<Target>,
    sql: String,
    answer: async_channel::Sender<Answer>,
    /// The agent of the task that asked (`Request::agent`, none its own and its subagents').
    agent: Option<String>,
    /// Its question, once up, and the window it is in.
    dialog: Option<(DialogId, AnyWindowHandle)>,
    /// Its question is on its way up.
    opening: bool,
}

impl DbAsk {
    pub fn new(targets: Vec<Target>, sql: String, answer: async_channel::Sender<Answer>, agent: Option<String>) -> Self {
        static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self { id: ASKED.fetch_add(1, Ordering::Relaxed), targets, sql, answer, agent, dialog: None, opening: false }
    }

    /// The same query of the same agent: asked again, its call given up on.
    fn again(&self, other: &DbAsk) -> bool {
        self.agent == other.agent && self.sql == other.sql && self.targets == other.targets
    }

    /// Its question closed, where it is up.
    fn close(&self, cx: &mut App) {
        if let Some((id, window)) = self.dialog {
            // Not while what ends it holds a window.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| window.close_dialog_by_id(id, cx));
            });
        }
    }

    /// Turned down: the agent told why.
    pub fn refuse(self, why: &str) {
        let _ = self.answer.try_send(Answer::error(why));
    }
}

/// A target as it is now, not as when the agent asked: its connection's present form, or why it does not run.
fn now(target: &Target) -> (Target, Option<&'static str>) {
    match crate::db::config::find(&target.connection.id) {
        // Its statement was read as that kind reads it.
        Some(now) if now.driver != target.connection.driver => (target.clone(), Some("Not run: its kind changed since the agent asked.")),
        // Masked if it was or is: what the user was told stays true.
        Some(now) if now.agents => {
            let mask = Some(now.masks() || target.connection.masks());
            (Target { connection: crate::db::config::Connection { mask, ..now }, database: target.database.clone() }, None)
        }
        Some(_) => (target.clone(), Some("Not run: it is no longer open to agents.")),
        None => (target.clone(), Some("Not run: the connection is gone.")),
    }
}

impl TaskView {
    /// Whether its agent waits for the user to run or decline a query.
    pub fn asks_db(&self) -> bool {
        self.db_ask.as_ref().is_some_and(|ask| !ask.answer.is_closed())
    }

    /// One at a time. The same query asked again (its call given up on) takes its waiting place; another, while
    /// one waits, is turned down.
    pub(crate) fn ask_db(&mut self, ask: DbAsk, cx: &mut Context<Self>) -> Result<(), DbAsk> {
        if let Some(waiting) = self.db_ask.take() {
            if !waiting.answer.is_closed() && !waiting.again(&ask) {
                self.db_ask = Some(waiting);
                return Err(ask);
            }
            waiting.close(cx);
            waiting.refuse("Asked again: the question waits for the user as the newer call.");
        }
        self.db_ask = Some(ask);
        cx.notify();
        Ok(())
    }

    /// Drawn, the task is in view: its question comes up, and again if something else closed it.
    pub(super) fn show_db_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.db_ask.as_mut().filter(|ask| !ask.opening) else { return };
        if ask.dialog.is_some_and(|(id, _)| window.has_dialog(id, cx)) {
            return;
        }
        ask.opening = true;
        // Not while drawing.
        cx.defer_in(window, |this, window, cx| this.open_db_question(window, cx));
    }

    /// The task ends (paused, archived, closed, the app quits): a question waiting is answered so and closed, the
    /// queries running are stopped where they are.
    pub(super) fn end_db(&mut self, cx: &mut App) {
        if let Some(ask) = self.db_ask.take() {
            ask.close(cx);
            ask.refuse("The task was paused or closed before the user answered.");
        }
        for stop in self.db_stops.drain(..) {
            stop.store(true, Ordering::Release);
        }
    }

    fn open_db_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.db_ask.as_ref() else { return };
        let asked = ask.id;
        let targets: Rc<Vec<Target>> = Rc::new(ask.targets.clone());
        // Which of them run: all, until the user leaves some out.
        let chosen = Rc::new(RefCell::new(vec![true; targets.len()]));
        let sql: SharedString = ask.sql.clone().into();
        let this = cx.weak_entity();
        let id = window.open_dialog(cx, move |dialog, _, cx| {
            let theme = cx.theme();
            let (muted, mono, code_ground, bad) = (theme.muted_foreground, theme.mono_font_family.clone(), theme.muted, crate::theme::signals(cx).bad);
            // As they are at each frame: what the user reads is what Run runs.
            let present: Vec<(Target, Option<&'static str>)> = targets.iter().map(now).collect();
            let (total, several) = (present.len(), present.len() > 1);
            let on: Vec<bool> = chosen.borrow().clone();
            let running: Vec<&Target> = present.iter().zip(&on).filter(|((_, why_not), on)| **on && why_not.is_none()).map(|((target, _), _)| target).collect();
            let count = running.len();
            let production = running.iter().any(|t| t.connection.production);
            let locked = production && !crate::db::guard::is_open();
            let masked = match (running.iter().all(|t| t.connection.masks()), running.iter().any(|t| t.connection.masks())) {
                (true, _) => "personal data masked",
                (false, false) => "as they are",
                (false, true) => "personal data masked where its connection says so",
            };
            let answer = |run: bool| {
                let (this, chosen, targets) = (this.clone(), chosen.clone(), targets.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    // Its own ask alone, still waiting: a click on a question that has gone (answered, its task ended,
                    // another asked in its place) does nothing.
                    let Some(dialog) = this.upgrade().and_then(|t| t.read(cx).db_ask.as_ref().filter(|ask| ask.id == asked).and_then(|ask| ask.dialog)) else {
                        window.close_dialog(cx);
                        return;
                    };
                    window.close_dialog_by_id(dialog.0, cx);
                    let present: Vec<(Target, Option<&'static str>)> = targets.iter().map(now).collect();
                    let chosen = chosen.borrow().clone();
                    // A locked production among them: unlocked first, as Unlock production does, for its minutes.
                    let production = present.iter().zip(&chosen).any(|((t, why_not), on)| *on && why_not.is_none() && t.connection.production);
                    if run && production && !crate::db::guard::is_open() {
                        super::unlock_production(cx);
                    }
                    let _ = this.update(cx, |t, cx| t.answer_db(run.then_some((present, chosen)), cx));
                }
            };
            let line = move |(target, why_not): &(Target, Option<&'static str>)| {
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(target.connection.name.clone()))
                    // Its server's address too: two of one name are told apart.
                    .child(div().text_color(muted).child(format!("{} · {}", target.connection.host, target.kind())))
                    .when(target.connection.production, |row| row.child(div().text_color(bad).font_weight(FontWeight::SEMIBOLD).child("PRODUCTION")))
                    .when_some(*why_not, |row, why| row.child(div().text_color(muted).child(why)))
            };
            let chosen_here = chosen.clone();
            let sql = sql.clone();
            dialog
                .title("Run this query for the agent?")
                .w(px(680.))
                // Answered by one of its buttons only: Escape or a click beside it would leave the agent waiting.
                .keyboard(false)
                .overlay_closable(false)
                .close_button(false)
                .content(move |content, _, _| {
                    let mut body = v_flex().gap_2();
                    if let [one] = present.as_slice() {
                        body = body.child(line(one));
                    } else {
                        body = body.child(div().text_sm().text_color(muted).child(format!("On {} targets, each in turn:", present.len())));
                        let mut list = v_flex().id("db-ask-targets").gap_1().max_h(px(220.)).overflow_y_scroll();
                        for (ix, target) in present.iter().enumerate() {
                            let chosen = chosen_here.clone();
                            list = list.child(
                                h_flex()
                                    .gap_2()
                                    .child(Checkbox::new(("db-ask-target", ix)).checked(on[ix]).on_click(move |checked, window, _| {
                                        chosen.borrow_mut()[ix] = *checked;
                                        window.refresh();
                                    }))
                                    .child(line(target)),
                            );
                        }
                        body = body.child(list);
                    }
                    content.child(
                        body.child(
                            div()
                                .id("db-ask-sql")
                                .max_h(px(320.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(px(4.))
                                .bg(code_ground)
                                .font_family(mono.clone())
                                .text_sm()
                                .whitespace_normal()
                                .child(crate::copying::text("db-ask-sql-text", sql.clone())),
                        )
                        .child(div().text_xs().text_color(muted).child(format!(
                            "Exactly this runs, read-only, on a connection of its own{}; the agent gets the first {} rows{}, {masked}, and they go on to its model's servers.{}",
                            if several { " to each" } else { "" },
                            for_agents::MOST_ROWS,
                            if several { " of each" } else { "" },
                            if locked { format!(" Production is locked: Run unlocks it first, {}.", crate::db::guard::lasts()) } else { String::new() },
                        ))),
                    )
                })
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("db-ask-decline").label("Decline").on_click(answer(false)))
                        .child(
                            Button::new("db-ask-run")
                                .map(|button| if production { button.danger() } else { button.primary() })
                                .label(match (locked, several) {
                                    (true, true) => format!("Unlock production and run on {count} of {total}"),
                                    (true, false) => "Unlock production and run".to_string(),
                                    (false, true) => format!("Run on {count} of {total}"),
                                    (false, false) => "Run".to_string(),
                                })
                                .disabled(count == 0)
                                .on_click(answer(true)),
                        ),
                )
        });
        let handle = window.window_handle();
        if let Some(ask) = self.db_ask.as_mut().filter(|ask| ask.id == asked) {
            ask.dialog = Some((id, handle));
            ask.opening = false;
        }
    }

    /// `run`: the targets as they were when Run was pressed and which of them the user left in; none, declined.
    fn answer_db(&mut self, run: Option<(Vec<(Target, Option<&'static str>)>, Vec<bool>)>, cx: &mut Context<Self>) {
        let Some(ask) = self.db_ask.take() else { return };
        cx.notify();
        let Some((present, chosen)) = run.filter(|(present, chosen)| present.iter().zip(chosen).any(|((_, why_not), on)| *on && why_not.is_none())) else {
            ask.refuse("The user declined to run it.");
            return;
        };
        let DbAsk { sql, answer, .. } = ask;
        let runs = |(_, why_not): &(Target, Option<&'static str>), on: &bool| *on && why_not.is_none();
        // The answer's room, shared by those that run.
        let share = for_agents::MOST_TEXT / present.iter().zip(&chosen).filter(|(target, on)| runs(target, on)).count();
        let passwords: Vec<_> = present.iter().zip(&chosen).map(|(target, on)| runs(target, on).then(|| crate::db::password::read_for(&target.0.connection, cx))).collect();
        let stop = Arc::new(AtomicBool::new(false));
        self.db_stops.push(stop.clone());
        cx.spawn(async move |this, cx| {
            let mut outcomes = Vec::new();
            for ((target, why_not), password) in present.into_iter().zip(passwords) {
                let outcome = match password {
                    None => Err(why_not.unwrap_or("Not run: the user left it out.").to_string()),
                    Some(_) if stop.load(Ordering::Acquire) => Err(for_agents::STOPPED.to_string()),
                    Some(password) => match password.await {
                        Err(e) => Err(format!("Its password could not be read: {e}")),
                        Ok(password) => {
                            let (connection, database, sql, stop) = (target.connection.clone(), target.database.clone(), sql.clone(), stop.clone());
                            crate::procs::on_thread(move || for_agents::run(&connection, password, database, &sql, share, stop)).await
                        }
                    },
                };
                outcomes.push((target.place(), outcome));
            }
            let (text, ran) = for_agents::told_each(outcomes);
            let _ = answer.try_send(if ran { Answer::ok(text) } else { Answer::error(text) });
            let _ = this.update(cx, |t, _| t.db_stops.retain(|own| !Arc::ptr_eq(own, &stop)));
        })
        .detach();
    }
}
