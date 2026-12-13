use super::*;

impl TaskView {
    /// Ctrl+PgUp/PgDn: the neighbouring tab in the focused pane, wrapping.
    /// Where you are: the file and cursor, or the tab that is no file.
    pub(super) fn nav_point(&self, cx: &App) -> Option<NavPoint> {
        let tab = self.tabs.get(self.focused_ix()?)?;
        Some(match &tab.kind {
            TabKind::File(file) => {
                let f = file.read(cx);
                NavPoint::File { path: f.path.clone(), line: f.cursor_line, col: f.cursor_col }
            }
            _ => NavPoint::Tab(tab.id),
        })
    }

    /// Called before a jump: remembers the place it leaves.
    pub(super) fn record_nav(&mut self, cx: &mut Context<Self>) {
        if self.nav.navigating {
            return;
        }
        let Some(point) = self.nav_point(cx) else { return };
        if !self.nav.nav_back.last().is_some_and(|last| last.same_place(&point)) {
            self.nav.nav_back.push(point);
            if self.nav.nav_back.len() > NAV_LIMIT {
                self.nav.nav_back.remove(0);
            }
        }
        self.nav.nav_forward.clear();
        cx.notify();
    }

    pub(super) fn nav_reachable(&self, point: &NavPoint) -> bool {
        match point {
            NavPoint::File { path, .. } => path.is_file(),
            NavPoint::Tab(id) => self.ix_of(*id).is_some(),
        }
    }

    /// For the buttons, drawn every frame: without asking the disk whether
    /// the files are still there, as `navigate` does.
    pub fn can_navigate(&self, back: bool) -> bool {
        let stack = if back { &self.nav.nav_back } else { &self.nav.nav_forward };
        stack.iter().any(|p| match p {
            NavPoint::File { .. } => true,
            NavPoint::Tab(id) => self.ix_of(*id).is_some(),
        })
    }

    /// Mouse Back/Forward, Alt+Left/Right: the place before (or after) the
    /// last jump, a tab or a spot in a file.
    pub fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.nav_point(cx);
        let target = loop {
            let stack = if back { &mut self.nav.nav_back } else { &mut self.nav.nav_forward };
            let Some(point) = stack.pop() else { return };
            if here.as_ref().is_some_and(|h| h.same_place(&point)) || !self.nav_reachable(&point) {
                continue;
            }
            break point;
        };
        if let Some(here) = here {
            let other = if back { &mut self.nav.nav_forward } else { &mut self.nav.nav_back };
            other.push(here);
        }
        self.nav.navigating = true;
        match target {
            NavPoint::File { path, line, col } => self.open_file_at(path, line, col, window, cx),
            NavPoint::Tab(id) => {
                if let Some(ix) = self.ix_of(id) {
                    self.activate(ix, window, cx);
                }
            }
        }
        self.nav.navigating = false;
        cx.notify();
    }

    /// Typing in a file: a place for Last edit location. Lines near the last
    /// one are the same edit, as in JetBrains.
    pub(super) fn record_edit(&mut self, path: PathBuf, line: u32, col: u32) {
        self.nav.edits_back = 0;
        if let Some(NavPoint::File { path: last, line: last_line, col: last_col }) = self.nav.edits.last_mut()
            && *last == path
            && last_line.abs_diff(line) <= 2
        {
            (*last_line, *last_col) = (line, col);
            return;
        }
        self.nav.edits.push(NavPoint::File { path, line, col });
        if self.nav.edits.len() > EDITS_KEPT {
            self.nav.edits.remove(0);
        }
    }

    /// Ctrl+Shift+Backspace: where you typed last, then, pressed again, the
    /// place before it. Back returns to where it was pressed.
    pub fn last_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.nav_point(cx);
        let found = self.nav.edits.iter().rev().enumerate().skip(self.nav.edits_back).find(|(_, point)| {
            !here.as_ref().is_some_and(|h| h.same_place(point)) && self.nav_reachable(point)
        });
        let Some((back, NavPoint::File { path, line, col })) = found.map(|(back, point)| (back, point.clone())) else { return };
        self.nav.edits_back = back + 1;
        self.record_nav(cx);
        self.nav.navigating = true;
        self.open_file_at(path, line, col, window, cx);
        self.nav.navigating = false;
    }

    pub fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let in_pane = self.in_pane(self.current);
        let Some(current) = self.focused_ix().and_then(|ix| in_pane.iter().position(|&i| i == ix)) else { return };
        let next = if forward { (current + 1) % in_pane.len() } else { (current + in_pane.len() - 1) % in_pane.len() };
        self.activate(in_pane[next], window, cx);
    }

    /// Ctrl+Tab: the tab in front before this one; each Tab more while Ctrl
    /// is held one further back. The tabs passed over keep their place in
    /// that order, as JetBrains' Switcher does.
    pub fn recent_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Gone on from only while the tab it came to is still in front: Ctrl let go in another task, or a tab
        // chosen otherwise meanwhile, starts again from here.
        let front = self.focused_ix().map(|ix| self.tabs[ix].id);
        if self.switch.as_ref().is_none_or(|s| Some(s.order[s.at].0) != front) {
            let mut order: Vec<(usize, u64)> = self.tabs.iter().map(|t| (t.id, t.used)).collect();
            order.sort_by_key(|&(_, used)| std::cmp::Reverse(used));
            if let Some(front) = front
                && let Some(at) = order.iter().position(|&(id, _)| id == front)
            {
                let first = order.remove(at);
                order.insert(0, first);
            }
            self.switch = Some(Switch { order, at: 0 });
        }
        let Some(switch) = self.switch.as_mut() else { return };
        let left = (switch.at > 0).then(|| switch.order[switch.at]);
        let Some((to, ix)) = (1..=switch.order.len()).map(|step| (switch.at + step) % switch.order.len()).find_map(|at| {
            let ix = self.tabs.iter().position(|t| t.id == switch.order[at].0)?;
            Some((at, ix))
        }) else {
            return;
        };
        switch.at = to;
        self.activate(ix, window, cx);
        if let Some((id, used)) = left
            && let Some(ix) = self.ix_of(id)
        {
            self.tabs[ix].used = used;
        }
    }

    /// Ctrl let go: the next Ctrl+Tab starts from the tab in front.
    pub fn end_switch(&mut self) {
        self.switch = None;
    }

    /// Ctrl+Shift+Tab: every tab of the task in turn, both panes, as they stand.
    pub fn cycle_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut order: Vec<usize> = self.in_pane(Pane::MAIN);
        order.extend((0..self.tabs.len()).filter(|&ix| self.tabs[ix].pane != Pane::MAIN));
        if order.is_empty() {
            return;
        }
        let next = self.focused_ix().and_then(|ix| order.iter().position(|&i| i == ix)).map_or(0, |at| (at + 1) % order.len());
        self.activate(order[next], window, cx);
    }
}

/// Where Ctrl+Tab is while Ctrl is held.
pub(super) struct Switch {
    /// Tab ids with when each was last in front, the front one first.
    order: Vec<(usize, u64)>,
    at: usize,
}

/// Back and forward through the places the cursor was, and the places edited.
#[derive(Default)]
pub(super) struct Nav {
    /// Where you were before each jump, for Back and Forward.
    pub(super) nav_back: Vec<NavPoint>,
    pub(super) nav_forward: Vec<NavPoint>,
    pub(super) navigating: bool,
    /// Where you typed, the newest last, for Last edit location; how many of
    /// them its presses since the last edit have gone back over.
    pub(super) edits: Vec<NavPoint>,
    pub(super) edits_back: usize,
}
