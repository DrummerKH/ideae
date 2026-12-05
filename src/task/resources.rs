//! What the title bar's load readout sums up, all of it, in a tab: the
//! machine, the app by kind and by task, every process it started. Followed
//! while the tab is drawn; its text is one page to select across rows.

use super::*;
use std::{rc::Rc, time::Instant};

use gpui_kit::component::{SelectableText, menu::PopupMenuItem};

use crate::sysmon::{Detail, Kind, Proc, Snapshot, SysMon, bytes, task_name};

/// Not drawn for this long, the tab lets the samples go: it is behind
/// another, or its task out of view. Drawn again, it takes them up.
const UNSEEN: Duration = Duration::from_secs(5);

pub struct ResourcesView {
    mon: Entity<SysMon>,
    workspace: WeakEntity<crate::workspace::Workspace>,
    /// What was drawn last: kept while text is selected, as numbers that
    /// changed under a selection would lose it.
    shown: Option<Rc<Snapshot>>,
    detail: Option<Detail>,
    drawn_at: Instant,
    /// The last press was on this page: a selection there holds it still, another pane's does not.
    selecting_here: bool,
    _observe: Subscription,
    _unseen: Task<()>,
}

impl ResourcesView {
    pub fn new(mon: Entity<SysMon>, workspace: WeakEntity<crate::workspace::Workspace>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&mon, |_, _, cx| cx.notify());
        let unseen = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(UNSEEN).await;
            let Ok(()) = this.update(cx, |this, cx| {
                if this.detail.is_some() && this.drawn_at.elapsed() > UNSEEN {
                    this.detail = None;
                    // Still in front (the samples were slow, the window covered): drawn, it holds them again.
                    cx.notify();
                }
            }) else {
                return;
            };
        });
        let detail = Some(mon.read(cx).hold());
        Self { mon, workspace, shown: None, detail, drawn_at: Instant::now(), selecting_here: false, _observe: observe, _unseen: unseen }
    }

    /// The page as text: what Copy All puts on the clipboard.
    fn as_text(s: &Snapshot) -> String {
        let mut out = s.summary().join("\n");
        out.push_str("\n\nBy type\n");
        for &(kind, n, cpu, mem) in &s.by_kind {
            out.push_str(&format!("{:<40} {:>8} {:>6.1}%\n", kind.counted(n), bytes(mem), cpu));
        }
        out.push_str("\nBy task\n");
        for (task, cpu, mem) in tasks_shown(s) {
            out.push_str(&format!("{:<40} {:>8} {:>6.1}%\n", task_name(task), bytes(*mem), cpu));
        }
        out.push_str("\nProcesses\n");
        for p in procs_shown(s) {
            out.push_str(&format!("{:<56} {:>8} {:>6.1}%\n", proc_label(p), bytes(p.mem), p.cpu));
        }
        out
    }
}

/// The tasks in the window: those out of it are not named here either.
fn tasks_shown(s: &Snapshot) -> Vec<&(String, f32, u64)> {
    let out = crate::sysmon::OUT_OF_WINDOW.lock().unwrap();
    s.by_task.iter().filter(|(task, ..)| !out.contains(task)).collect()
}

/// The processes, not those of a task out of the window.
fn procs_shown(s: &Snapshot) -> Vec<&Proc> {
    let out = crate::sysmon::OUT_OF_WINDOW.lock().unwrap();
    s.procs.iter().filter(|p| !p.owner.as_ref().is_some_and(|task| out.contains(task))).collect()
}

/// A process's row as text: indented by its depth, its pid, what it is to the app.
fn proc_label(p: &Proc) -> String {
    let mut label = format!("{}{} {}", "  ".repeat(p.depth), p.name, p.pid);
    if p.kind == Kind::Daemon {
        label.push_str(" [daemon]");
    }
    if let Some(task) = &p.task {
        let role = if p.kind == Kind::Agent { "agent" } else { "terminal" };
        label.push_str(&format!(" [{} · {role}]", task_name(task)));
    }
    label
}

impl Render for ResourcesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn_at = Instant::now();
        if self.detail.is_none() {
            self.detail = Some(self.mon.read(cx).hold());
        }
        // Not while presenting, as the title bar's readout: not for the audience.
        let presenting = self.workspace.upgrade().is_some_and(|w| w.read(cx).is_presenting()) && crate::state::settings().present_hide_readouts;
        if presenting {
            self.detail = None;
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child("Hidden while presenting")
                .into_any_element();
        }
        let selecting = self.selecting_here && gpui_kit::component::TextSelection::has_selection(window, cx);
        let s = match &self.shown {
            Some(s) if selecting => s.clone(),
            _ => self.shown.insert(self.mon.read(cx).snap.clone()).clone(),
        };
        let theme = cx.theme();
        let (muted, border, mono) = (theme.muted_foreground, theme.border, theme.mono_font_family.clone());
        let text = |id: String, words: String| SelectableText::new(SharedString::from(id), words);
        let figures = |id: String, mem: u64, cpu: f32| {
            h_flex()
                .flex_none()
                .child(div().w(px(72.)).flex().justify_end().child(text(format!("{id}-mem"), bytes(mem))))
                .child(div().w(px(60.)).flex().justify_end().child(text(format!("{id}-cpu"), format!("{cpu:.1}%"))))
        };
        let heading = |name: &str| div().pt_3().pb_1().text_xs().text_color(muted).child(name.to_uppercase());

        let summary = v_flex().children(s.summary().into_iter().enumerate().map(|(i, line)| text(format!("res-sum-{i}"), line)));
        let kinds = v_flex().children(s.by_kind.iter().enumerate().map(|(i, &(kind, n, cpu, mem))| {
            h_flex().gap_3().child(div().flex_1().min_w_0().child(text(format!("res-kind-{i}"), kind.counted(n)))).child(figures(format!("res-kind-{i}"), mem, cpu))
        }));
        let workspace = self.workspace.clone();
        let tasks = v_flex().children(tasks_shown(&s).into_iter().enumerate().map(|(i, (task, cpu, mem))| {
            let (go, path) = (workspace.clone(), PathBuf::from(task));
            let group = SharedString::from(format!("res-task-{i}"));
            h_flex()
                .group(group.clone())
                .gap_3()
                .rounded_sm()
                .hover(|el| el.bg(cx.theme().list_hover))
                .child(div().flex_1().min_w_0().child(text(format!("res-task-name-{i}"), task_name(task))))
                .child(
                    div().invisible().group_hover(group, |el| el.visible()).child(
                        Button::new(SharedString::from(format!("res-go-{i}"))).xsmall().ghost().label("Go to").on_click(move |_, window, cx| {
                            let _ = go.update(cx, |w, cx| w.show_task(&path, window, cx));
                        }),
                    ),
                )
                .child(figures(format!("res-task-{i}"), *mem, *cpu))
        }));
        let procs = procs_shown(&s);
        let shown_count = procs.len();
        let processes = v_flex().children(procs.into_iter().enumerate().map(|(i, p)| {
            let name = h_flex()
                .font_family(mono.clone())
                .gap_2()
                .pl(px(12. * p.depth as f32))
                .child(text(format!("res-proc-{i}"), p.name.clone()))
                .child(div().text_color(muted).child(text(format!("res-pid-{i}"), p.pid.to_string())))
                .when(p.kind == Kind::Daemon, |el| el.child(div().text_color(muted).child("[daemon]")))
                .when_some(p.task.clone(), |el, task| {
                    let role = if p.kind == Kind::Agent { "agent" } else { "terminal" };
                    el.child(div().text_color(muted).child(text(format!("res-role-{i}"), format!("[{} · {role}]", task_name(&task)))))
                });
            let (pid, program, line, owner, kind) = (p.pid, p.name.clone(), proc_label(p).trim_start().to_string(), p.owner.clone(), p.kind);
            let (workspace, mon) = (workspace.clone(), self.mon.clone());
            h_flex()
                .id(SharedString::from(format!("res-row-{i}")))
                .gap_3()
                .rounded_sm()
                .hover(|el| el.bg(cx.theme().list_hover))
                .child(div().flex_1().min_w_0().overflow_hidden().child(name))
                .child(figures(format!("res-proc-{i}"), p.mem, p.cpu).font_family(mono.clone()))
                .context_menu(move |menu, _, _| {
                    let (workspace, program, mon) = (workspace.clone(), program.clone(), mon.clone());
                    menu.item(crate::copying::item("Copy PID", pid.to_string()))
                        .item(crate::copying::item("Copy Row", line.clone()))
                        .when_some(owner.clone(), |menu, task| {
                            menu.item(PopupMenuItem::new("Go to Task").on_click(move |_, window, cx| {
                                let _ = workspace.update(cx, |w, cx| w.show_task(&PathBuf::from(&task), window, cx));
                            }))
                        })
                        .when(cfg!(unix) && !matches!(kind, Kind::Editor | Kind::Daemon), |menu| {
                            menu.separator().item(PopupMenuItem::new("End Process…").on_click(move |_, window, cx| end_process_dialog(mon.clone(), pid, program.clone(), window, cx)))
                        })
                })
        }));

        let page = s.clone();
        let copy = Button::new("res-copy").xsmall().ghost().label("Copy All").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(Self::as_text(&page))));
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .child(copy)
                    .when(selecting, |el| el.child(div().text_xs().text_color(muted).child("Held still while text is selected"))),
            )
            .child(
                div()
                    .id("res-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .relative()
                    // Where a press begins, before the selection takes it: on this page, or elsewhere.
                    .child({
                        let this = cx.weak_entity();
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let this = this.clone();
                                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                                        let _ = this.update(cx, |v, _| v.selecting_here = bounds.contains(&e.position));
                                    }
                                });
                            },
                        )
                        .absolute()
                        .size_full()
                    })
                    .child(
                    v_flex()
                        .max_w(px(820.))
                        .px_4()
                        .py_3()
                        .text_sm()
                        .child(summary)
                        .child(heading("By type"))
                        .child(kinds)
                        .when(!s.by_task.is_empty(), |el| el.child(heading("By task")).child(tasks))
                        .child(heading(&format!("Processes ({shown_count})")))
                        .child(processes),
                ),
            )
            .into_any_element()
    }
}

/// Asks, then sends the process SIGTERM: it may save and end as it would at a quit.
/// Only if the latest sample still has it, under that name: a pid of a
/// process gone may have been given to another since.
fn end_process_dialog(mon: Entity<SysMon>, pid: i32, name: String, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let (mon, name) = (mon.clone(), name.clone());
        dialog
            .confirm()
            .title(format!("End {name} ({pid})?"))
            .description("It is asked to end, as at a logout. What it had not saved may be lost; a terminal or an agent of a task it ran in ends with it.")
            .ok_text("End Process")
            .on_ok(move |_, window, cx| {
                let still = mon.read(cx).snap.procs.iter().any(|p| p.pid == pid && p.name == name && !matches!(p.kind, Kind::Editor | Kind::Daemon));
                if !still {
                    window.push_notification(gpui_kit::component::notification::Notification::info(format!("{name} ({pid}) has ended already.")), cx);
                    return true;
                }
                #[cfg(unix)]
                // SAFETY: kill takes any pid and signal; a pid gone by now is an error, nothing more.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
                true
            })
    });
}

impl TaskView {
    /// The tab of the processes in this task, the window's one: moved here from another task.
    pub fn show_resources(&mut self, mon: Entity<SysMon>, workspace: WeakEntity<crate::workspace::Workspace>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Resources(_))) {
            return self.activate(ix, window, cx);
        }
        let view = cx.new(|cx| ResourcesView::new(mon, workspace, cx));
        self.place_tab(TabItem::new("Processes", TabKind::Resources(view)), super::OpenAs::Kept, window, cx);
    }

    /// Its tab of the processes closed: another task has it now.
    pub fn drop_resources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|t| matches!(t.kind, TabKind::Resources(_))) {
            self.remove_tab(ix, window, cx);
        }
    }
}
