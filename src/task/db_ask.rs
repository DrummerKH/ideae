//! A query the task's agent asks to have run on a database, or on several
//! (tenants) at once (`run_sql` of ideae's MCP server, `db::for_agents`):
//! a question over that agent's tab alone (`over_tab::TabAsk`), with the
//! statement and where it is to run, to run or decline, some of the targets
//! left out if they like; the rest of the window stays the user's, and until
//! it is answered the task waits in Needs you. Run, it goes to each in turn on a connection
//! of its own, read-only, and the agent is told each one's rows or error; the
//! task's end stops it. Production is unlocked for this task's agent queries
//! alone (`guard::Unlock`), told in a bar with Lock while it is.

use super::over_tab::{TabAsk, bar};
use super::*;
use crate::db::for_agents::{self, Target};
use crate::db::guard;
use crate::mcp::Answer;
use gpui_kit::component::checkbox::Checkbox;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Its question's key among those over the agent's tab.
const ASK_KEY: &str = "db";

/// How often a waiting question looks whether its agent still waits (its call given up on).
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

pub struct DbAsk {
    /// Which ask it is: its buttons act on it alone, not on one asked since.
    id: u64,
    targets: Vec<Target>,
    sql: SharedString,
    answer: async_channel::Sender<Answer>,
    /// The agent that asked: its tab shows the question.
    who: Who,
    /// Which targets run: all, until the user leaves some out.
    chosen: Vec<bool>,
}

impl DbAsk {
    pub fn new(targets: Vec<Target>, sql: String, answer: async_channel::Sender<Answer>, agent: Option<&str>) -> Self {
        static ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let chosen = vec![true; targets.len()];
        Self { id: ASKED.fetch_add(1, Ordering::Relaxed), targets, sql: sql.into(), answer, who: Who::of_tag(agent), chosen }
    }

    /// The same query of the same agent: asked again, its call given up on.
    fn again(&self, other: &DbAsk) -> bool {
        self.who == other.who && self.sql == other.sql && self.targets == other.targets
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

    /// Whether the question is before the user: the tab of the agent that asked is shown in a pane.
    pub fn db_ask_in_sight(&self) -> bool {
        self.tab_ask_in_sight(ASK_KEY)
    }

    /// One at a time. The same query asked again (its call given up on) takes its waiting place; another, while
    /// one waits, is turned down. Out of view, the asking agent's tab is put in front, for when the user comes.
    pub(crate) fn ask_db(&mut self, ask: DbAsk, in_view: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<(), DbAsk> {
        if let Some(waiting) = self.db_ask.take() {
            if !waiting.answer.is_closed() && !waiting.again(&ask) {
                self.db_ask = Some(waiting);
                return Err(ask);
            }
            waiting.refuse("Asked again: the question waits for the user as the newer call.");
        }
        let (asked, who) = (ask.id, ask.who);
        self.db_ask = Some(ask);
        self.put_tab_ask(TabAsk { key: ASK_KEY.into(), who, draw: Rc::new(|t, cx| t.render_db_question(cx)) }, cx);
        if !in_view {
            self.front_for_ask(who, window, cx);
        }
        // Given up on by its agent (`mcp::answered`): no longer asked.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let Ok(going) = this.update(cx, |t, cx| match t.db_ask.as_ref().filter(|ask| ask.id == asked) {
                    Some(ask) if ask.answer.is_closed() => {
                        t.db_ask = None;
                        t.take_tab_ask(ASK_KEY, cx);
                        cx.emit(TaskEvent::Changed);
                        cx.notify();
                        false
                    }
                    Some(_) => true,
                    None => false,
                }) else {
                    return;
                };
                if !going {
                    return;
                }
            }
        })
        .detach();
        cx.emit(TaskEvent::Changed);
        cx.notify();
        Ok(())
    }

    /// The task ends (paused, archived, closed, the app quits): a question waiting is answered so, the queries
    /// running are stopped where they are, production locked for it again.
    pub(super) fn end_db(&mut self, cx: &mut Context<Self>) {
        if let Some(ask) = self.db_ask.take() {
            ask.refuse("The task was paused or closed before the user answered.");
        }
        self.take_tab_ask(ASK_KEY, cx);
        for (stop, _) in self.db_stops.drain(..) {
            stop.store(true, Ordering::Release);
        }
        self.db_unlock = None;
    }

    /// Production locked again for its agent queries: those running on it stopped.
    fn lock_db(&mut self, cx: &mut Context<Self>) {
        self.db_unlock = None;
        for (stop, production) in &self.db_stops {
            if *production {
                stop.store(true, Ordering::Release);
            }
        }
        cx.notify();
    }

    /// Its unlock of production for agent queries, while it lasts.
    fn db_unlocked(&self) -> Option<guard::Unlock> {
        self.db_unlock.filter(guard::Unlock::is_open)
    }

    /// Over an agent's tab, under its head: production unlocked for this task's agent queries, with Lock.
    pub(super) fn render_unlocked_bar(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.tabs.get(ix)?.agent?;
        let unlock = self.db_unlocked()?;
        let bad = crate::theme::signals(cx).bad;
        Some(
            bar("db-unlocked", Some(bad), cx)
                .child(div().text_color(bad).font_weight(FontWeight::SEMIBOLD).child("PRODUCTION"))
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "unlocked for this task's agent queries {}: each is still shown to you first. The rest of ideae stays locked.",
                    unlock.until()
                )))
                .child(Button::new("db-lock").xsmall().outline().label("Lock").on_click(cx.listener(|this, _, _, cx| this.lock_db(cx))))
                .into_any_element(),
        )
    }

    /// The question's card: where it is to run, the statement, Run or Decline.
    fn render_db_question(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(ask) = self.db_ask.as_ref() else { return div().into_any_element() };
        let theme = cx.theme();
        let (muted, mono, code_ground, bad) = (theme.muted_foreground, theme.mono_font_family.clone(), theme.muted, crate::theme::signals(cx).bad);
        let asked = ask.id;
        // As they are at each frame: what the user reads is what Run runs.
        let present: Vec<(Target, Option<&'static str>)> = ask.targets.iter().map(now).collect();
        let (total, several) = (present.len(), present.len() > 1);
        let running: Vec<&Target> = present.iter().zip(&ask.chosen).filter(|((_, why_not), on)| **on && why_not.is_none()).map(|((target, _), _)| target).collect();
        let count = running.len();
        let production = running.iter().any(|t| t.connection.production);
        let locked = production && self.db_unlocked().is_none();
        let masked = match (running.iter().all(|t| t.connection.masks()), running.iter().any(|t| t.connection.masks())) {
            (true, _) => "personal data masked",
            (false, false) => "as they are",
            (false, true) => "personal data masked where its connection says so",
        };
        let line = |(target, why_not): &(Target, Option<&'static str>)| {
            h_flex()
                .gap_2()
                .min_w_0()
                .text_sm()
                .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(target.connection.name.clone()))
                // Its server's address too: two of one name are told apart.
                .child(div().min_w_0().truncate().text_color(muted).child(format!("{} · {}", target.connection.host, target.kind())))
                .when(target.connection.production, |row| row.child(div().flex_none().text_color(bad).font_weight(FontWeight::SEMIBOLD).child("PRODUCTION")))
                .when_some(*why_not, |row, why| row.child(div().flex_none().text_color(muted).child(why)))
        };
        let mut body = v_flex().gap_2();
        if let [one] = present.as_slice() {
            body = body.child(line(one));
        } else {
            body = body.child(div().text_sm().text_color(muted).child(format!("On {total} targets, each in turn:")));
            let mut list = v_flex().id("db-ask-targets").gap_1().max_h(px(160.)).overflow_y_scroll();
            for (n, target) in present.iter().enumerate() {
                list = list.child(
                    h_flex()
                        .gap_2()
                        .child(Checkbox::new(("db-ask-target", n)).checked(ask.chosen.get(n).copied().unwrap_or(false)).on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            if let Some(on) = this.db_ask.as_mut().filter(|ask| ask.id == asked).and_then(|ask| ask.chosen.get_mut(n)) {
                                *on = *checked;
                            }
                            cx.notify();
                        })))
                        .child(line(target)),
                );
            }
            body = body.child(list);
        }
        let run_label = match (locked, several) {
            (true, true) => format!("Unlock production for this task and run on {count} of {total}"),
            (true, false) => "Unlock production for this task and run".to_string(),
            (false, true) => format!("Run on {count} of {total}"),
            (false, false) => "Run".to_string(),
        };
        v_flex()
            .id("db-ask")
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("The agent asks to run this query"))
            .child(body)
            .child(
                div()
                    .id("db-ask-sql")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded(px(4.))
                    .bg(code_ground)
                    .font_family(mono)
                    .text_sm()
                    .whitespace_normal()
                    .child(crate::copying::text("db-ask-sql-text", ask.sql.clone())),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .child(div().flex_1().min_w_0().text_xs().text_color(muted).child(format!(
                        "Exactly this runs, read-only, on a connection of its own{}; the agent gets the first {} rows{}, {masked}, and they go on to its model's servers.{}",
                        if several { " to each" } else { "" },
                        for_agents::MOST_ROWS,
                        if several { " of each" } else { "" },
                        if locked { format!(" Production is locked: Run unlocks it for this task's agent queries alone, {}.", guard::lasts()) } else { String::new() },
                    )))
                    .child(Button::new("db-ask-decline").small().label("Decline").on_click(cx.listener(move |this, _, _, cx| this.answer_db(asked, false, cx))))
                    .child(
                        Button::new("db-ask-run")
                            .small()
                            .map(|button| if production { button.danger() } else { button.primary() })
                            .label(run_label)
                            .disabled(count == 0)
                            .on_click(cx.listener(move |this, _, _, cx| this.answer_db(asked, true, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The question waiting answered, some of its targets left out.
    #[cfg(all(test, unix))]
    pub(super) fn test_answer_db(&mut self, run: bool, left_out: &[usize], cx: &mut Context<Self>) {
        let ask = self.db_ask.as_mut().unwrap();
        for at in left_out {
            ask.chosen[*at] = false;
        }
        let asked = ask.id;
        self.answer_db(asked, run, cx);
    }

    /// The question `asked` answered: run on the targets left in, as they are now, or declined.
    fn answer_db(&mut self, asked: u64, run: bool, cx: &mut Context<Self>) {
        if !self.db_ask.as_ref().is_some_and(|ask| ask.id == asked) {
            return;
        }
        let Some(ask) = self.db_ask.take() else { return };
        self.take_tab_ask(ASK_KEY, cx);
        cx.emit(TaskEvent::Changed);
        cx.notify();
        let present: Vec<(Target, Option<&'static str>)> = ask.targets.iter().map(now).collect();
        let runs: Vec<bool> = present.iter().zip(&ask.chosen).map(|((_, why_not), on)| *on && why_not.is_none()).collect();
        if !run || !runs.contains(&true) {
            ask.refuse("The user declined to run it.");
            return;
        }
        let production = present.iter().zip(&runs).any(|((target, _), runs)| *runs && target.connection.production);
        // Unlocked for this task's agent queries alone, as the button said; locked again when its time is up.
        if production && self.db_unlocked().is_none() {
            let unlock = guard::Unlock::now();
            self.db_unlock = Some(unlock);
            // Its time up, or production locked by hand (every task's with it): its production queries stop.
            cx.spawn(async move |this, cx| {
                while let Some(left) = unlock.left().filter(|_| unlock.is_open()) {
                    cx.background_executor().timer(left.min(std::time::Duration::from_secs(1)) + std::time::Duration::from_millis(50)).await;
                }
                let _ = this.update(cx, |t, cx| {
                    if t.db_unlocked().is_none() {
                        t.lock_db(cx);
                    }
                });
            })
            .detach();
        }
        let DbAsk { sql, answer, .. } = ask;
        // The answer's room, shared by those that run.
        let share = for_agents::MOST_TEXT / runs.iter().filter(|r| **r).count();
        // Not production's lock: this task's unlock was asked of the user for these.
        let passwords: Vec<_> = present.iter().zip(&runs).map(|((target, _), runs)| runs.then(|| crate::db::password::read(&target.connection.id, &target.connection.name, cx))).collect();
        let stop = Arc::new(AtomicBool::new(false));
        self.db_stops.push((stop.clone(), production));
        let unlock = self.db_unlock;
        cx.spawn(async move |this, cx| {
            let mut outcomes = Vec::new();
            for ((target, why_not), password) in present.into_iter().zip(passwords) {
                let outcome = match password {
                    None => Err(why_not.unwrap_or("Not run: the user left it out.").to_string()),
                    Some(_) if stop.load(Ordering::Acquire) => Err(for_agents::STOPPED.to_string()),
                    // Each production target goes only while the unlock it was run under is open.
                    Some(_) if target.connection.production && !unlock.is_some_and(|u| u.is_open()) => Err(for_agents::STOPPED.to_string()),
                    Some(password) => match password.await {
                        Err(e) => Err(format!("Its password could not be read: {e}")),
                        Ok(password) => {
                            let (connection, database, sql, stop) = (target.connection.clone(), target.database.clone(), sql.to_string(), stop.clone());
                            crate::procs::on_thread(move || for_agents::run(&connection, password, database, &sql, share, stop)).await
                        }
                    },
                };
                outcomes.push((target.place(), outcome));
            }
            let (text, ran) = for_agents::told_each(outcomes);
            let _ = answer.try_send(if ran { Answer::ok(text) } else { Answer::error(text) });
            let _ = this.update(cx, |t, _| t.db_stops.retain(|(own, _)| !Arc::ptr_eq(own, &stop)));
        })
        .detach();
    }
}
