//! A project's Insights, a tab of its main checkout: cards of what its
//! agents' sessions and ideae's own records show, each with what to do
//! about it, and below them tokens and money by day and model. Read in the
//! background (workspace/insights.rs); drawn from what was read.

use super::*;
use std::rc::Rc;

use ideae_core::sessions::Action;

use crate::insights::{Read, tokens::Chart};

pub struct InsightsView {
    /// The project's checkout.
    pub project: PathBuf,
    name: String,
    workspace: WeakEntity<crate::workspace::Workspace>,
    read: Option<Rc<Read>>,
    reading: bool,
    /// Where the keys of the findings you hid are kept.
    hidden_file: PathBuf,
    /// The cards whose evidence is unfolded, by key.
    open: std::collections::HashSet<String>,
}

impl InsightsView {
    pub fn new(project: PathBuf, name: String, workspace: WeakEntity<crate::workspace::Workspace>) -> Self {
        let hidden_file = crate::insights::files(&project).hidden;
        Self { project, name, workspace, read: None, reading: true, hidden_file, open: Default::default() }
    }

    pub fn reading(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        cx.notify();
    }

    pub fn loaded(&mut self, read: Read, cx: &mut Context<Self>) {
        self.read = Some(Rc::new(read));
        self.reading = false;
        cx.notify();
    }

    /// The finding of `key` out of the list and kept hidden.
    fn hide(&mut self, key: String, cx: &mut Context<Self>) {
        if let Some(read) = &mut self.read {
            Rc::make_mut(read).cards.retain(|c| c.finding.key != key);
        }
        let file = self.hidden_file.clone();
        cx.background_spawn(async move {
            use std::io::Write as _;
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
                let _ = writeln!(f, "{key}");
            }
        })
        .detach();
        cx.notify();
    }

    fn act(&self, action: &Action, window: &mut Window, cx: &mut App) {
        let project = self.project.clone();
        let action = action.clone();
        let workspace = self.workspace.clone();
        // Out of this view's update: what the action does may come back to it.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |w, cx| w.insight_action(&project, action, window, cx));
        });
    }

    /// A card: the problem and what it cost, its likely cause, the fix as
    /// it would be applied with the button that applies it (through its
    /// dialog), other ways secondary; the evidence folded under it.
    fn card(&self, ix: usize, card: &crate::insights::Card, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let f = &card.finding;
        let (cause, evidence) = match f.lines.split_first() {
            Some((cause, rest)) => (Some(cause.clone()), rest.to_vec()),
            None => (None, Vec::new()),
        };
        let open = self.open.contains(&f.key);
        let fix = f.actions.first().map(|action| {
            let (head, body) = fix_preview(action);
            let mono = cx.theme().mono_font_family.clone();
            v_flex()
                .id(SharedString::from(format!("insight-{ix}-fix")))
                .test_support()
                .gap_1()
                .p_2()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(div().text_xs().text_color(muted).child(head))
                .child(div().font_family(mono).text_xs().children(body.lines().map(|l| div().child(l.to_string())).collect::<Vec<_>>()))
        });
        let buttons = f.actions.iter().enumerate().map(|(n, action)| {
            let (label, tip) = match (n, action) {
                (0, Action::Task { .. }) => ("Make this task…", "The new-task dialog with this prompt: change it before it starts"),
                (_, Action::Task { .. }) => ("Make a task…", "A new task about it, its prompt written: change it before it starts"),
                (0, Action::Rule { .. }) => ("Add this rule…", "The project's CLAUDE.md or AGENTS.md, or your own file: the words and the file's end shown before it is written"),
                (_, Action::Rule { .. }) => ("Add a rule…", "A standing rule for the project's agents: worded and seen before it is written"),
                (_, Action::AskWhy { .. }) => ("Ask the agent why", "A question beside the project's main thread about this session: it reads the transcript"),
                (_, Action::Allow { .. }) => ("Allow…", "The line in the project's .claude/settings.json, shown as a change before it is written"),
            };
            let action = action.clone();
            Button::new(SharedString::from(format!("insight-{ix}-act-{n}")))
                .xsmall()
                .when(n == 0, |b| b.primary())
                .when(n > 0, |b| b.ghost())
                .label(label)
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, window, cx| this.act(&action, window, cx)))
                .into_any_element()
        });
        let key = f.key.clone();
        let hide = Button::new(SharedString::from(format!("insight-{ix}-hide")))
            .xsmall()
            .ghost()
            .label("Hide")
            .tooltip("Not shown again for this project")
            .on_click(cx.listener(move |this, _, _, cx| this.hide(key.clone(), cx)));
        let links: Vec<AnyElement> = card
            .tasks
            .iter()
            .enumerate()
            .map(|(n, (path, title))| {
                let path = path.clone();
                let shown = if title.is_empty() { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { title.clone() };
                div()
                    .id(SharedString::from(format!("insight-{ix}-task-{n}")))
                    .test_support()
                    .px_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(cx.theme().border)
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().muted))
                    .max_w(px(220.))
                    .truncate()
                    .child(shown)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let (path, workspace) = (path.clone(), this.workspace.clone());
                        window.defer(cx, move |window, cx| {
                            let _ = workspace.update(cx, |w, cx| w.go_to_task(&path, window, cx));
                        });
                    }))
                    .into_any_element()
            })
            .collect();
        let has_evidence = !evidence.is_empty() || !links.is_empty();
        let toggle_key = f.key.clone();
        v_flex()
            .id(SharedString::from(format!("insight-{ix}")))
            .test_support()
            .gap_1p5()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD).child(f.title.clone()))
                    .when(f.heuristic, |h| {
                        h.child(
                            div()
                                .id(SharedString::from(format!("insight-{ix}-guessed")))
                                .test_support()
                                .flex_none()
                                .px_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(muted)
                                .child("heuristic")
                                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Guessed, not seen: check it before acting on it").build(window, cx)),
                        )
                    }),
            )
            .children(cause.map(|c| div().text_sm().child(format!("Why: {c}"))))
            .children(fix)
            .child(h_flex().flex_wrap().gap_2().children(buttons).child(hide))
            .when(has_evidence, |c| {
                c.child(
                    div()
                        .id(SharedString::from(format!("insight-{ix}-evidence")))
                        .test_support()
                        .text_xs()
                        .text_color(muted)
                        .cursor_pointer()
                        .child(if open { "▾ Evidence" } else { "▸ Evidence" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open.remove(&toggle_key) {
                                this.open.insert(toggle_key.clone());
                            }
                            cx.notify();
                        })),
                )
                .when(open, |c| {
                    c.children(evidence.into_iter().map(|l| div().text_xs().text_color(muted).child(l)))
                        .when(!links.is_empty(), |c| c.child(h_flex().flex_wrap().gap_1().text_xs().text_color(muted).child("Tasks:").children(links)))
                })
            })
            .into_any_element()
    }
}

/// What a fix does, as it would be applied: where it goes, and its words.
fn fix_preview(action: &Action) -> (String, String) {
    let first_lines = |text: &str, n: usize| {
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let shown: Vec<String> = lines.iter().take(n).map(|l| ideae_core::said::cap(l, 300)).collect();
        if lines.len() > n { format!("{}\n…", shown.join("\n")) } else { shown.join("\n") }
    };
    match action {
        Action::Rule { text } => ("Add to the project's CLAUDE.md (AGENTS.md for other agents):".into(), text.clone()),
        Action::Allow { rule } => ("Add to .claude/settings.json, permissions.allow:".into(), format!("\"{rule}\"")),
        Action::Task { title, prompt } => (format!("A task: {title}"), first_lines(prompt, 3)),
        Action::AskWhy { prompt, .. } => ("Ask the agent, beside the main thread:".into(), first_lines(prompt, 3)),
    }
}

/// A series' color: the theme's chart colors, paler past them.
fn color(n: usize, cx: &App) -> Hsla {
    let t = cx.theme();
    let base = [t.chart_1, t.chart_2, t.chart_3, t.chart_4, t.chart_5][n % 5];
    if n < 5 { base } else { base.opacity(0.55) }
}

fn chart(id: &str, title: String, chart: &Chart, empty: &str, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let bars = chart.days.iter().enumerate().map(|(d, (_, _, parts))| {
        let tip: SharedString = chart.tips.get(d).cloned().unwrap_or_default().into();
        v_flex()
            .id(SharedString::from(format!("{id}-day-{d}")))
                .test_support()
            .flex_1()
            .h_full()
            .justify_end()
            .hover(|s| s.bg(cx.theme().muted))
            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            // The first series at the bottom.
            .children(parts.iter().enumerate().rev().filter(|(_, share)| **share > 0.).map(|(n, share)| div().w_full().h(relative(*share)).bg(color(n, cx))))
    });
    let legend = chart.series.iter().enumerate().map(|(n, s)| {
        h_flex()
            .gap_1()
            .child(div().size_2().rounded_sm().bg(color(n, cx)))
            .child(if s.estimated { format!("≈ {}", s.name) } else { s.name.clone() })
    });
    let first = chart.days.first().map(|(d, ..)| crate::insights::tokens::date(*d)).unwrap_or_default();
    let last = chart.days.last().map(|(d, ..)| crate::insights::tokens::date(*d)).unwrap_or_default();
    v_flex()
        .id(SharedString::from(id.to_string()))
        .test_support()
        .gap_1()
        .child(div().text_sm().font_semibold().child(title))
        .map(|c| {
            if chart.series.is_empty() {
                c.child(div().text_xs().text_color(muted).child(empty.to_string()))
            } else {
                c.child(h_flex().h(px(110.)).items_end().gap(px(2.)).border_b_1().border_color(cx.theme().border).children(bars))
                    .child(h_flex().justify_between().text_xs().text_color(muted).child(first).child(last))
                    .child(h_flex().flex_wrap().gap_3().text_xs().text_color(muted).children(legend))
            }
        })
        .into_any_element()
}

impl Render for InsightsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let read = self.read.clone();
        let about = match &read {
            Some(r) if r.remote => "On another machine: no agent's transcript here, only what ideae saw in its tasks (checks, CI, permissions, conflicts, the judge).".to_string(),
            Some(r) => format!(
                "From its agents' last {} sessions (Claude Code's, on this machine) and what ideae saw in its tasks over 60 days: checks, CI, permissions, conflicts, the judge. Nothing is applied by itself.",
                r.sessions
            ),
            None => String::new(),
        };
        let refresh = Button::new("insights-refresh")
            .xsmall()
            .ghost()
            .label(if self.reading { "Reading…" } else { "Read again" })
            .disabled(self.reading)
            .on_click(cx.listener(|this, _, window, cx| {
                // Out of this view's update: the read marks this tab as reading.
                let (project, workspace) = (this.project.clone(), this.workspace.clone());
                window.defer(cx, move |window, cx| {
                    let _ = workspace.update(cx, |w, cx| w.read_insights(&project, window, cx));
                });
            }));
        let head = h_flex()
            .gap_2()
            .child(div().flex_1().text_lg().font_semibold().child(format!("Insights of {}", self.name)))
            .child(refresh);
        let mut page = v_flex()
            .id("insights-page")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_3()
            .child(head)
            .when(!about.is_empty(), |p| p.child(div().text_xs().text_color(muted).child(about)));
        let Some(read) = read else {
            return page.child(div().text_sm().text_color(muted).child("Reading its agents' sessions…"));
        };
        if read.cards.is_empty() {
            page = page.child(div().id("insights-none").test_support().py_2().text_sm().child("Nothing worth acting on was found."));
        } else {
            page = page.child(
                div()
                    .id("insights-lost")
                    .test_support()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Agents lost to the problems below: {}", read.lost.label())),
            );
        }
        for (ix, card) in read.cards.iter().enumerate() {
            page = page.child(self.card(ix, card, cx));
        }
        let c = &read.charts;
        let tokens_title = format!("Tokens by day and model, the last {} days: {}", c.tokens.days.len(), crate::insights::tokens::split_label(&c.split));
        let money_title = format!("Money by day, the last {} days: {}{}", c.money.days.len(), if c.estimated { "≈ " } else { "" }, crate::insights::tokens::money_label(c.money.total));
        let mut notes = Vec::new();
        if c.estimated {
            notes.push("≈ an estimate: tokens × the model's list price, for agents billed by the token.");
        }
        if c.subscription {
            notes.push("Tokens on a subscription cost nothing more: they are not in the money.");
        }
        notes.push("The bars are input, cache writes and output; reads of the cache, many times more at a tenth of the price, are in the numbers, not the bars. Chat agents' money is what they reported.");
        page.child(div().h(px(8.)))
            .child(chart("insights-tokens", tokens_title, &c.tokens, "No tokens in these days, as far as transcripts here tell.", cx))
            .child(chart("insights-money", money_title, &c.money, "No money in these days: agents on a subscription, or none that tells.", cx))
            .children(notes.into_iter().map(|n| div().text_xs().text_color(muted).child(n)))
    }
}

impl TaskView {
    pub fn insights_tab(&self) -> Option<Entity<InsightsView>> {
        self.tabs.iter().find_map(|t| match &t.kind {
            TabKind::Insights(view) => Some(view.clone()),
            _ => None,
        })
    }

    /// The project's Insights tab: brought to the front, made when there is none.
    pub fn show_insights(&mut self, project: PathBuf, name: String, workspace: WeakEntity<crate::workspace::Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Entity<InsightsView> {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Insights(_))) {
            let TabKind::Insights(view) = &self.tabs[ix].kind else { unreachable!() };
            let view = view.clone();
            self.activate(ix, window, cx);
            return view;
        }
        let view = cx.new(|_| InsightsView::new(project, name, workspace));
        self.place_tab(TabItem::new("Insights", TabKind::Insights(view.clone())), super::OpenAs::Kept, window, cx);
        view
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, InsightsView, Read};
    use crate::insights::{Card, tokens};
    use gpui_kit::{AppContext as _, WeakEntity};
    use std::path::PathBuf;
    use gpui_kit::test::TestWindowExt as _;
    use ideae_core::sessions::Finding;

    fn finding(key: &str, actions: Vec<Action>, heuristic: bool) -> Finding {
        Finding { key: key.into(), title: format!("Title of {key}"), lines: vec!["Failed 4 of 9 runs — ошибка 🎉".into()], actions, weight: 1, heuristic }
    }

    /// Cards with a button for each thing to do, a guess marked so, the
    /// tasks as links; Hide takes one away and keeps it hidden; the charts
    /// under them.
    #[gpui_kit::test]
    fn cards_and_charts_are_drawn_and_a_card_hides(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = std::env::temp_dir().join(format!("ideae-insights-tab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let index = tokens::Index::default();
        let charts = tokens::charts(&index, |_| tokens::Billing::Tokens, &[(20_000, "Gemini".into(), 1.5)], 20_001, 7);
        let read = Read {
            cards: vec![
                Card { finding: finding("skill:x", vec![Action::Rule { text: "Load the skill".into() }, Action::Task { title: "t".into(), prompt: "p".into() }], true), cost: Default::default(), tasks: Vec::new() },
                Card { finding: finding("allow:Bash(ls:*)", vec![Action::Allow { rule: "Bash(ls:*)".into() }], false), cost: Default::default(), tasks: vec![(PathBuf::from("/w/a"), "Fix login".into())] },
            ],
            sessions: 12,
            lost: crate::insights::events::Cost { tokens: 120_000, minutes: 4, ..Default::default() },
            charts,
            remote: false,
        };
        let window = cx.add_window(|_, _| {
            let mut view = InsightsView::new(PathBuf::from("/w/app"), "app".into(), WeakEntity::new_invalid());
            view.hidden_file = dir.join("app.hidden");
            view
        });
        window.update(cx, |v, _, cx| v.loaded(read, cx)).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("insight-0").is_some() && window.try_find("insight-1").is_some());
            assert!(window.try_find("insight-0-guessed").is_some() && window.try_find("insight-1-guessed").is_none(), "a guess is marked");
            assert!(window.try_find("insight-0-act-1").is_some() && window.try_find("insight-1-act-1").is_none(), "a button for each thing to do");
            assert!(window.try_find("insights-lost").is_some() && window.try_find("insight-0-fix").is_some(), "what was lost, and the fix as it would be applied");
            assert!(window.try_find("insight-1-task-0").is_none() && window.try_find("insight-0-evidence").is_none(), "the evidence folded, none for a card without");
            window.click("insight-1-evidence", cx);
            window.render_frame(cx);
            assert!(window.try_find("insight-1-task-0").is_some(), "its task, a link");
            assert!(window.try_find("insights-tokens").is_some() && window.try_find("insights-money-day-6").is_some(), "the charts, a bar a day");
            window.click("insight-0-hide", cx);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let left: Vec<String> = window.update(cx, |v, _, _| v.read.as_ref().unwrap().cards.iter().map(|c| c.finding.key.clone()).collect()).unwrap();
        assert_eq!(left, ["allow:Bash(ls:*)"]);
        assert_eq!(crate::insights::keys(&dir.join("app.hidden")).into_iter().collect::<Vec<_>>(), ["skill:x"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Read again, clicked in a real window: the tab is marked reading by
    /// the workspace from outside its own update, not in it (that ended the
    /// app).
    #[cfg(unix)]
    #[gpui_kit::test]
    fn read_again_is_clicked_in_a_real_window(cx: &mut gpui_kit::TestAppContext) {
        use crate::state::{ProjectState, State};
        use gpui_kit::{Bounds, Point, WindowBounds, WindowOptions, px, size};
        let _one = crate::workspace::variants::tests::ONE_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        cx.executor().allow_parking();
        let dir = std::env::temp_dir().join(format!("ideae-insights-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&repo).status().unwrap().success());
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "base"]);
        let repo = repo.canonicalize().unwrap();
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
        });
        let (handle, workspace) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1300.), px(800.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| crate::workspace::Workspace::new(Vec::new(), Some(None), None, window, cx))).expect("a test window")
        });
        cx.update_window(handle.into(), |_, window, cx| workspace.update(cx, |w, cx| w.insights(0, window, cx))).unwrap();
        let loaded = |cx: &mut gpui_kit::TestAppContext| {
            workspace.read_with(cx, |w, cx| w.active_view().and_then(|v| v.read(cx).insights_tab()).is_some_and(|t| t.read(cx).read.is_some() && !t.read(cx).reading))
        };
        let wait = |cx: &mut gpui_kit::TestAppContext| {
            for _ in 0..1000 {
                cx.run_until_parked();
                if loaded(cx) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the tab read");
        };
        wait(cx);
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("insights-refresh", cx);
        })
        .unwrap();
        cx.run_until_parked();
        wait(cx);
        cx.update_window(handle.into(), |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Many cards are more than a window: the page scrolls down to its charts.
    #[gpui_kit::test]
    fn the_page_scrolls(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{ScrollDelta, point, px};
        cx.update(gpui_kit::init);
        let charts = tokens::charts(&tokens::Index::default(), |_| tokens::Billing::Tokens, &[], 20_001, 7);
        let cards = (0..20).map(|n| Card { finding: finding(&format!("k{n}"), vec![Action::Rule { text: "A rule".into() }], false), cost: Default::default(), tasks: Vec::new() }).collect();
        let read = Read { cards, sessions: 3, lost: Default::default(), charts, remote: false };
        let window = cx.add_window(|_, _| InsightsView::new(PathBuf::from("/w/app"), "app".into(), WeakEntity::new_invalid()));
        window.update(cx, |v, _, cx| v.loaded(read, cx)).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let top = window.find("insight-0").bounds().top();
            window.scroll("insight-0", ScrollDelta::Pixels(point(px(0.), px(-800.))), cx);
            window.render_frame(cx);
            assert!(window.try_find("insight-0").is_none_or(|c| c.bounds().top() < top), "the page scrolled");
        })
        .unwrap();
    }
}
