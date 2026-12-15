//! What is over a tab's content, under its head: bars, each with its own
//! reason to be there (an agent looping, cut off, a repeat, its plan,
//! production unlocked for its queries), all of them at once in the order
//! they came; and a question that holds that tab alone (`TabAsk`): its
//! content dimmed under a card, its keys and pointer the question's, while
//! the other tabs, tasks and the window stay the user's. An agent's query to
//! run (`db_ask.rs`) and a task it proposes (workspace/crew.rs) ask so.

use super::*;

/// A question over one agent's tab, answered there (or elsewhere, by its owner, who takes it away).
pub struct TabAsk {
    /// Its owner's name for it: put again under the same key, it replaces the one there.
    pub key: SharedString,
    /// The agent whose tab it holds.
    pub who: Who,
    /// What it shows, drawn each frame: what it asks and its buttons, which answer it through its owner.
    pub draw: Rc<dyn Fn(&TaskView, &mut Context<TaskView>) -> AnyElement>,
}

/// A bar's look: a line of small text on a ground, a line under it; `tint` its ground's color.
pub(super) fn bar(id: impl Into<ElementId>, tint: Option<Hsla>, cx: &App) -> Stateful<Div> {
    h_flex()
        .id(id)
        .flex_none()
        .gap_2()
        .px_3()
        .py_1()
        .text_xs()
        .bg(tint.map_or(cx.theme().muted, |tint| tint.opacity(0.12)))
        .border_b_1()
        .border_color(cx.theme().border)
}

impl TaskView {
    /// The bars over a tab's content, all of those it has, in the order they came.
    pub(super) fn bars_of(&self, ix: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut shown: Vec<(&'static str, AnyElement)> = Vec::new();
        let mut add = |kind: &'static str, bar: Option<AnyElement>| {
            if let Some(bar) = bar {
                shown.push((kind, bar));
            }
        };
        add("loop", self.render_loop_bar(ix, cx));
        add("cut", self.render_cut_bar(ix, cx));
        add("repeat", self.render_repeat_bar(ix, cx));
        add("plan", self.render_plan_bar(ix, cx));
        add("db-unlocked", self.render_unlocked_bar(ix, cx));
        let Some(id) = self.tabs.get(ix).map(|tab| tab.id) else { return Vec::new() };
        // Each kind by when it was first drawn over this tab; one gone is forgotten, to come last when it comes again.
        static TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut all = self.bars.borrow_mut();
        if all.len() > self.tabs.len() + 8 {
            all.retain(|id, _| self.tabs.iter().any(|tab| tab.id == *id));
        }
        let since = all.entry(id).or_default();
        since.retain(|kind, _| shown.iter().any(|(k, _)| k == kind));
        let mut shown: Vec<(u64, AnyElement)> = shown.into_iter().map(|(kind, bar)| (*since.entry(kind).or_insert_with(|| TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed)), bar)).collect();
        shown.sort_by_key(|(at, _)| *at);
        shown.into_iter().map(|(_, bar)| bar).collect()
    }

    /// Put over its agent's tab, in place of one of its key.
    pub fn put_tab_ask(&mut self, ask: TabAsk, cx: &mut Context<Self>) {
        match self.tab_asks.iter_mut().find(|a| a.key == ask.key) {
            Some(there) => *there = ask,
            None => self.tab_asks.push(ask),
        }
        cx.notify();
    }

    /// Taken away: answered, or no longer asked.
    pub fn take_tab_ask(&mut self, key: &str, cx: &mut Context<Self>) {
        let before = self.tab_asks.len();
        self.tab_asks.retain(|a| a.key != key);
        if self.tab_asks.len() != before {
            cx.notify();
        }
    }

    /// The keys of its questions that start so (`proposal-`), to take away those no longer asked.
    pub fn tab_ask_keys(&self, prefix: &str) -> Vec<SharedString> {
        self.tab_asks.iter().filter(|a| a.key.starts_with(prefix)).map(|a| a.key.clone()).collect()
    }

    /// Whether the question `key` is before the user: the tab it holds is shown in a pane.
    pub fn tab_ask_in_sight(&self, key: &str) -> bool {
        self.tab_asks.iter().find(|a| a.key == key).and_then(|a| self.agent_ix(a.who)).is_some_and(|ix| self.is_shown(self.tabs[ix].id))
    }

    /// Asked while the task is out of view: the asking agent's tab put in front, for when the user comes.
    pub fn front_for_ask(&mut self, who: Who, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.agent_ix(who) {
            self.activate(ix, window, cx);
        }
    }

    /// The question over tab `ix`, the first asked of those over it; and how many are.
    pub(super) fn tab_ask_over(&self, ix: usize) -> Option<(&TabAsk, usize)> {
        let who = self.tabs.get(ix)?.agent?;
        let mut over = self.tab_asks.iter().filter(|a| a.who == who);
        let first = over.next()?;
        Some((first, 1 + over.count()))
    }

    /// Whether a question holds the tab `ix`: its label says so.
    pub(super) fn asks_over(&self, ix: usize) -> bool {
        self.tab_ask_over(ix).is_some()
    }

    /// A tab's content, and over it the question that holds it, if one does: the content dimmed under a card, its
    /// pointer and keys the card's.
    pub(super) fn held_content(&self, pane: Pane, ix: Option<usize>, content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let Some((ask, count)) = ix.and_then(|ix| self.tab_ask_over(ix)) else {
            return div().size_full().track_focus(&self.cover_focus[pane.ix()]).child(content).into_any_element();
        };
        let draw = ask.draw.clone();
        let card = draw(self, cx);
        let theme = cx.theme();
        let (ground, border, muted) = (theme.background, theme.border, theme.muted_foreground);
        div()
            .relative()
            .size_full()
            .track_focus(&self.cover_focus[pane.ix()])
            .child(content)
            .child(
                div()
                    .id(("tab-ask", pane.ix()))
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(ground.opacity(0.72))
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(px(24.))
                    .track_focus(&self.ask_focus[pane.ix()])
                    // Its keys are the question's: none goes to what is under it.
                    .on_key_down(|_, _, cx| cx.stop_propagation())
                    .child(
                        v_flex()
                            .id(("tab-ask-card", pane.ix()))
                            .w(relative(0.9))
                            .max_w(px(720.))
                            .max_h(relative(0.9))
                            .overflow_y_scroll()
                            .p_3()
                            .gap_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(border)
                            .bg(ground)
                            .shadow_lg()
                            .child(card)
                            .when(count > 1, |card| card.child(div().text_xs().text_color(muted).child(format!("{} more after this one", count - 1)))),
                    ),
            )
            .into_any_element()
    }

    /// Drawn: where a question holds the tab in front of a pane and the keys are in that tab, they go to the
    /// question, so that nothing typed goes on to the agent under it; and back to the tab when it is gone.
    pub(super) fn keys_to_tab_asks(&self, window: &mut Window, cx: &mut Context<Self>) {
        for pane in Pane::ALL {
            let held = self.shown_in(pane).and_then(|id| self.ix_of(id)).is_some_and(|ix| self.asks_over(ix));
            let (cover, ask) = (&self.cover_focus[pane.ix()], &self.ask_focus[pane.ix()]);
            if held && cover.contains_focused(window, cx) && !ask.is_focused(window) {
                let ask = ask.clone();
                cx.defer_in(window, move |_, window, cx| ask.focus(window, cx));
            } else if !held && ask.is_focused(window) {
                // Answered or taken away: the keys back to the tab, as a dialog gives them back when it closes.
                cx.defer_in(window, |t, window, cx| t.focus_active(window, cx));
            }
        }
    }
}
