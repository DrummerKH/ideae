// A release build on Windows opens no console window next to its own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use ideae_core::awake;
use ideae_core::battery;

mod acp;
mod agent;
mod agents;
mod archive;
#[cfg(unix)]
mod askpass;
mod attach;
mod browser;
mod build_watch;
mod commands;
mod copying;
mod crash;
#[cfg(unix)]
mod daemon;
mod db;
mod deep_link;
mod desktop;
mod dialogs;
mod digest;
mod edit;
mod everywhere;
mod file_icons;
mod finder;
mod found;
mod git;
mod global_menu;
mod grammars;
mod graph;
mod history;
mod hostfs;
mod hosts;
mod http_client;
mod http_port;
mod http_script;
mod ide;
mod image_diff;
mod indent;
mod insights;
mod integrations;
mod keymap;
mod keys;
mod layers;
mod layers_ui;
mod learn;
mod local_time;
mod local_url;
mod lsp;
mod lsp_columns;
mod lsp_install;
mod lsp_log;
#[cfg(unix)]
mod lsp_remote;
mod lsp_share;
mod lsp_update;
#[cfg(target_os = "macos")]
mod mac_notify;
mod machine;
mod mcp;
mod menu;
mod merged_branches;
mod meter;
mod naming;
mod command_dialog;
mod keyring;
#[cfg(test)]
mod testing;
mod palette;
mod picture;
mod pr;
mod own_ui;
mod predict;
mod procs;
mod project_config;
mod prompts;
mod replace;
mod said;
mod search;
mod secrets;
mod services;
mod session_files;
mod settings_ui;
mod sidebar;
mod stalls;
mod state;
mod style;
mod sysmon;
mod task;
mod file_kinds;
mod theme;
mod ticket_lists_ui;
mod trash;
mod ui_scale;
mod update;
mod usage;
mod workspace;
mod zoom;

/// The tests' temporary files in a folder of the run's own, gone with it.
#[cfg(test)]
#[ctor::ctor(unsafe)]
fn own_temp_dir() {
    // SAFETY: before main.
    unsafe { ideae_core::test_tmp::own() }
}

use std::path::PathBuf;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    resizable::{h_resizable, resizable_panel},
    h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use theme::Appearance;
use workspace::Workspace;

/// A window narrower than this has the sidebar as a rail, whatever it was
/// dragged to: the task keeps the room it needs.
const RAIL_WINDOW: Pixels = px(900.);

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // macOS: the window's buttons in the middle of the title bar, Air's higher one or Classic's; placed again only
        // when the look changes.
        #[cfg(target_os = "macos")]
        {
            let y = crate::style::look().window_buttons_y;
            if self.window_buttons_y != Some(y) {
                self.window_buttons_y = Some(y);
                window.set_traffic_light_position(gpui_kit::point(px(9.), px(y)));
            }
        }
        // Focus mode: the task's zoomed pane floats over the whole window, a
        // few pixels in from its edges so the rest still shows around it.
        let zoomed_pane = self.active_view().and_then(|task| task.update(cx, |t, cx| t.render_zoomed(cx)));
        let presenting = self.is_presenting();
        // Go to file and Find look in the task in view: none, nothing to show.
        let has_task = self.active_view().is_some();
        let shown = state::settings();
        // What the machine and the agents do is not for an audience.
        let quiet = presenting && shown.present_hide_readouts;
        self.sync_sysmon(&shown, window, cx);
        let rail = self.sidebar_is_rail() || window.viewport_size().width < RAIL_WINDOW;
        // The agent's head says what the list calls the task in view.
        if let Some((pi, ti)) = self.active.as_ref().and_then(|a| self.find(a)) {
            if let Some(view) = self.projects[pi].tasks[ti].live.view.as_ref() {
                let title = self.task_title(pi, ti, cx);
                let view = view.read(cx);
                if view.list_title.borrow().as_ref() != title.as_str() {
                    view.list_title.replace(title.into());
                }
                let usual = if shown.several_agents() {
                    task::UsualAgents { project: self.usual_agent(pi), task: self.task_profile_at(pi, ti, cx).map(|p| p.id).unwrap_or_default() }
                } else {
                    Default::default()
                };
                view.usual_agents.replace(usual);
            }
        }
        let pending = if self.active_group.is_none() { self.render_pending(cx) } else { None };
        let content = match (self.active_group.clone(), self.active_view()) {
            (Some(group), _) => self.render_group(&group, cx),
            (None, _) if pending.is_some() => pending.expect("is some"),
            // A variant has its siblings above it.
            (None, Some(view)) => v_flex().size_full().children(self.render_variant_strip(cx)).child(div().flex_1().min_h_0().child(view)).into_any_element(),
            (None, None) => self.render_empty(cx).into_any_element(),
        };
        v_flex()
            .relative()
            .size_full()
            .bg(cx.theme().background)
            // What comes between two taps of Shift and is no key gpui counts: a press of the pointer, a key let go
            // (an input method's), a turn of the wheel (below). No Search everywhere then.
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| this.taps.borrow_mut().forget()))
            .capture_key_up(cx.listener(|this, _: &KeyUpEvent, _, _| this.taps.borrow_mut().forget()))
            .child({
                // The wheel before any scrolled view takes it (they stop it going up).
                let taps = self.taps.clone();
                gpui_kit::canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let taps = taps.clone();
                        window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
                            if phase == DispatchPhase::Capture {
                                taps.borrow_mut().forget();
                            }
                        });
                        task::back_is_done_when_pressed(window);
                    },
                )
                .absolute()
                .size_0()
            })
            .child(
                TitleBar::new()
                    // No line under it: its color sets it apart from what is below.
                    .border_b_0()
                    // Air: the title bar as high as before it was made lower (34, not 24), its buttons in its middle.
                    .when_some(crate::style::look().title_bar, |bar, height| bar.h(px(height)))
                    .on_close_window({
                        let this = cx.weak_entity();
                        move |_, window, cx| {
                            let _ = this.update(cx, |w, cx| {
                                if !w.ask_about_sql(window, cx, |w, _, cx| w.close_window(cx)) {
                                    w.close_window(cx);
                                }
                            });
                        }
                    })
                    .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .pr_4()
                        .justify_between()
                        .child(
                            h_flex()
                                .id("title-menu")
                                .gap_2()
                                // The menus, when open, before what the title bar reads out.
                                .flex_shrink_0()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(|_, _, cx| cx.stop_propagation())
                                // On macOS the menu bar is the system's. A narrow window keeps the room for the title.
                                .children(menu::bar(!shown.menu_bar_shown || window.viewport_size().width < RAIL_WINDOW, cx)),
                        )
                        .child(self.render_title(cx))
                        .child(
                            // Clicks on these buttons are not the title bar's: a quick
                            // second one would zoom the window as a double click, and a
                            // slight move while pressed would start dragging it.
                            h_flex()
                                .id("title-actions")
                                .min_w_0()
                                .overflow_hidden()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .gap_3()
                                .children(self.render_presenting(cx))
                                // Not read while saving power, so not shown: its numbers would be old.
                                // Nor while presenting: what the machine and the agents do is not for the audience.
                                .when(self.load_shown(&shown), |row| {
                                    row.child(
                                        div()
                                            .id("sysmon-open")
                                            .mr_2()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|w, _, window, cx| w.show_resources(window, cx)))
                                            .child(self.sysmon.clone()),
                                    )
                                })
                                .when(shown.show_tokens && !quiet && self.used.usage_shown.tokens > 0, |row| {
                                    row.child(
                                        div()
                                            .id("tokens-day")
                                            .test_support()
                                            .mr_2()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!("tokens 24h {}", usage::tokens(self.used.usage_shown.tokens)))
                                            .tooltip({
                                                let by_agent = self.used.usage_shown.by_agent.clone();
                                                move |window, cx| {
                                                    let mut told = "What the agents of the tasks open here took in the last 24 hours: input not read from the cache, and output".to_string();
                                                    for (name, n) in by_agent.iter() {
                                                        told.push_str(&format!("\n{name}: {}", usage::tokens(*n)));
                                                    }
                                                    gpui_kit::component::tooltip::Tooltip::new(told).build(window, cx)
                                                }
                                            }),
                                    )
                                })
                                .children((shown.show_tokens && !quiet).then(|| self.render_limits(cx)).flatten())
                                .children(self.render_update(cx).filter(|_| !presenting))
                                .children(self.render_behind(cx).filter(|_| !presenting))
                                .children(crate::db::guard::unlocked_until().map(|until| {
                                    Button::new("production-unlocked")
                                        .xsmall()
                                        .ghost()
                                        .label(format!("PRODUCTION unlocked {until}"))
                                        .text_color(crate::theme::signals(cx).bad)
                                        .tooltip("Statements run on production connections until then. Click to lock now")
                                        .on_click(|_, _, cx| crate::task::lock_now(cx))
                                }))
                                .children(crate::db::secret_ref::unlocked::files().into_iter().map(|(file, until)| {
                                    use crate::db::secret_ref::{Kdbx, unlocked};
                                    Button::new(SharedString::from(format!("kdbx-open-{}", file.display())))
                                        .xsmall()
                                        .ghost()
                                        .label(format!("{} open {}", Kdbx::file_name(&file), unlocked::until(until)))
                                        .tooltip("Connections read their passwords from this KeePass file without asking: its master password is held in memory until then. Click to lock it now")
                                        .on_click(move |_, _, cx| {
                                            unlocked::lock(&file);
                                            cx.refresh_windows();
                                        })
                                }))
                                .children(self.render_new_build(cx).filter(|_| !presenting))
                                .child(self.render_power_saving(cx))
                                .when(has_task, |bar| bar.child(
                                    Button::new("go-to-file")
                                        .xsmall()
                                        .ghost()
                                        .label("Go to file")
                                        .tooltip(format!("Go to file  {}", keymap::label("go_to_file")))
                                        .on_click(crate::learn::clicked("go_to_file", cx.listener(|this, _, window, cx| {
                                            this.finder(finder::FinderKind::Files, window, cx)
                                        }))),
                                ))
                                .when(has_task, |bar| bar.child(
                                    Button::new("find-in-files")
                                        .xsmall()
                                        .ghost()
                                        .label("Find")
                                        .tooltip(format!("Find in files  {}", keymap::label("find_in_files")))
                                        .on_click(crate::learn::clicked("find_in_files", cx.listener(|this, _, window, cx| {
                                            this.finder(finder::FinderKind::Grep, window, cx)
                                        }))),
                                ))
                                .child(self.render_space_switch(cx))
                                // The theme is in the menu and the command list: not a thing to have before the eyes all day.
                        ),
                ),
            )
            .child(
                div().relative().flex_1().min_h_0().child(
                    if rail && !self.sidebar.sidebar_rail {
                        // Presenting: the rail, as wide as it was, for the time the presentation lasts.
                        h_flex()
                            .size_full()
                            .child(div().w(self.sidebar.rail_width).h_full().flex_none().child(self.render_rail(cx)))
                            .child(div().flex_1().min_w_0().h_full().child(content))
                            .into_any_element()
                    } else {
                        // One divider for both: dragged narrow the sidebar is a rail, dragged wide the rail is
                        // the sidebar, and it is seen while dragging, not once the pointer lets go.
                        let dragged = |done: bool| {
                            let this = cx.weak_entity();
                            move |state: &Entity<gpui_kit::component::resizable::ResizableState>, _: &mut Window, cx: &mut App| {
                                if let Some(width) = state.read(cx).sizes().first().copied() {
                                    let _ = this.update(cx, |w, cx| w.sidebar_dragged(width, done, cx));
                                }
                            }
                        };
                        h_resizable("workspace")
                            .with_state(&self.sidebar.sidebar_split)
                            // Air: no line between the sidebar and the task: the room between them parts them, a grip
                            // in its middle.
                            .when(crate::style::look().plates, |group| {
                                group.with_handle_appearance(gpui_kit::component::resizable::resize_handle_appearance_grip())
                            })
                            .on_drag(dragged(false))
                            .on_resize(dragged(true))
                            .child(
                                resizable_panel()
                                    .size(if rail { self.sidebar.rail_width } else { self.sidebar.sidebar_width })
                                    .size_range(sidebar::RAIL_MIN..px(crate::style::look().sidebar_most))
                                    // Keeps its width when the window resizes.
                                    .fixed()
                                    .child(if rail {
                                        self.render_rail(cx).into_any_element()
                                    } else {
                                        let plates = crate::style::look().plates;
                                        // Air: its cards and blocks are its own room (8, with its zoom, in whole pixels) off
                                        // its sides: moved so they are the window's edge room off its left edge and half the
                                        // room between plates off the grip's middle, whatever the zoom.
                                        let inset = crate::sidebar::air_inset(cx);
                                        let (left, right) = (px(crate::state::AIR_EDGE) - inset, px(crate::state::grip_half()) - inset);
                                        div()
                                            .size_full()
                                            .when(plates, |sidebar| sidebar.relative().bg(crate::theme::air_ground(cx)))
                                            .child(div().map(|inner| if plates { inner.absolute().top_0().bottom_0().left(left).right(right) } else { inner.size_full() }).child(self.render_sidebar(cx)))
                                            .into_any_element()
                                    }),
                            )
                            .child(resizable_panel().child(content))
                            .into_any_element()
                    },
                )
                // The whole sidebar over the task, while the pointer is on the rail or on it.
                .when(rail && self.sidebar.sidebar_peek, |body| {
                    body.child(
                        div()
                            .id("sidebar-peek")
                            .absolute()
                            .top_0()
                            .left_0()
                            .bottom_0()
                            .w(self.sidebar.sidebar_width.max(px(220.)))
                            .bg(cx.theme().background)
                            .border_r_1()
                            .border_color(cx.theme().border)
                            .shadow_lg()
                            .occlude()
                            .test_support()
                            .on_hover(cx.listener(|this, hovered: &bool, window, cx| this.peek_sidebar(*hovered, window, cx)))
                            .child(
                                v_flex()
                                    .size_full()
                                    .child(div().flex_1().min_h_0().child(self.render_sidebar(cx))),
                            ),
                    )
                })
            .when_some(zoomed_pane, |body, pane| {
                    body.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .p(px(10.))
                            .bg(gpui_kit::black().opacity(0.35))
                            // What is under it takes no hover and no click.
                            .occlude()
                            .child(
                                div()
                                    .size_full()
                                    .rounded_md()
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .shadow_lg()
                                    .bg(cx.theme().background)
                                    .child(pane),
                            ),
                    )
                }),
            )
            // Learn the keys: a command's keys, done with the pointer.
            .children(crate::learn::overlay(cx))
            // Files dropped from a file manager anywhere but a terminal.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.open_dropped(paths.paths(), window, cx));
                }
            }))
            // Tab and panel keys, for the task in view.
            .on_action(cx.listener(|this, a: &task::ShowView, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.show_view(a.0, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::NextTab, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.cycle_tab(true, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::PrevTab, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.cycle_tab(false, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::RecentTab, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.recent_tab(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::CycleTabs, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.cycle_all_tabs(window, cx));
                }
            }))
            // Ctrl let go: the tab Ctrl+Tab came to is the one in front now.
            .on_modifiers_changed(cx.listener(|this, e: &gpui_kit::ModifiersChangedEvent, _, cx| {
                if !e.modifiers.control
                    && let Some(task) = this.active_view()
                {
                    task.update(cx, |t, _| t.end_switch());
                }
            }))
            .on_action(cx.listener(|this, _: &task::CloseTab, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.close_active(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::ReopenClosedTab, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.reopen_closed(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::NavigateBack, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.navigate(true, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::NavigateForward, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.navigate(false, window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &task::LastEditLocation, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.last_edit(window, cx));
                }
            }))
            .on_action(cx.listener(|this, a: &task::ShowSidePanel, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.show_side_panel(a.0, window, cx));
                }
            }))
            // Reached from the sidebar and a zoomed pane, where the task's own is not.
            .on_action(cx.listener(|this, _: &task::ShowBranches, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.branches_dialog(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &GoToFile, window, cx| this.finder(finder::FinderKind::Files, window, cx)))
            .on_action(cx.listener(|this, _: &SearchEverywhere, window, cx| {
                this.search_everywhere(window, cx);
            }))
            .on_action(cx.listener(|this, _: &InterfaceLarger, _, cx| this.step_interface_text(Some(1.), cx)))
            .on_action(cx.listener(|this, _: &InterfaceSmaller, _, cx| this.step_interface_text(Some(-1.), cx)))
            .on_action(cx.listener(|this, _: &InterfaceAsSystem, _, cx| this.step_interface_text(None, cx)))
            .on_action(cx.listener(|this, _: &GoToSymbol, window, cx| this.finder(finder::FinderKind::Symbols, window, cx)))
            .on_action(cx.listener(|this, _: &SwitchTheme, window, cx| this.theme_picker(window, cx)))
            // Reached when nothing inside the task holds focus (a placeholder, a list).
            .on_action(cx.listener(|this, _: &task::ToggleZoom, window, cx| {
                if let Some(task) = this.active_view() {
                    task.update(cx, |t, cx| t.toggle_zoom_focused(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FindInFiles, window, cx| this.finder(finder::FinderKind::Grep, window, cx)))
            .on_action(cx.listener(|this, _: &ReplaceInFiles, window, cx| this.replace_in_files(window, cx)))
            .on_action(cx.listener(|this, _: &Quit, window, cx| this.request_quit(window, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, _: &LanguageServerSettings, window, cx| {
                this.open_settings_at(settings_ui::LSP_PAGE, window, cx)
            }))
            .on_action(cx.listener(|this, _: &palette::CommandPalette, window, cx| this.command_palette(window, cx)))
            .on_action(cx.listener(|this, _: &palette::RecentPlaces, window, cx| this.recent_tasks(window, cx)))
            .on_action(cx.listener(|this, _: &palette::NextWaiting, window, cx| this.next_waiting(window, cx)))
            .on_action(cx.listener(|this, _: &NewTask, window, cx| this.new_task(window, cx)))
            .on_action(cx.listener(|this, _: &AskQuestion, window, cx| this.ask_question(window, cx)))
    }
}

actions!(ideae, [InterfaceLarger, InterfaceSmaller, InterfaceAsSystem, GoToFile, SearchEverywhere, GoToSymbol, FindInFiles, ReplaceInFiles, NewTask, AskQuestion, Quit, OpenSettings, LanguageServerSettings, SwitchTheme]);

impl Workspace {
    pub fn new_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.project_in_hand().or(self.first_project()) {
            self.new_task_dialog(project, window, cx);
        }
    }

    /// A question about the project in hand, asked aside of its main thread.
    pub fn ask_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.project_in_hand().or(self.first_project()) {
            self.ask_question_dialog(project, window, cx);
        }
    }

    /// Not while presenting: nothing is added to the window then.
    pub fn ask_for_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_presenting() {
            self.add_project_dialog(window, cx);
        }
    }

    /// A repository cloned and added.
    pub fn ask_for_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_presenting() {
            self.clone_project_dialog(window, cx);
        }
    }

    /// The same, of another machine.
    pub fn ask_for_remote_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_presenting() {
            self.add_remote_project_dialog(window, cx);
        }
    }

    pub fn toggle_presentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_presenting() { self.end_presentation(window, cx) } else { self.presentation_dialog(window, cx) }
    }

    fn finder(&mut self, kind: finder::FinderKind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.active_view() {
            task.update(cx, |t, cx| t.open_finder(kind, window, cx));
        }
    }

    fn replace_in_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.active_view() {
            task.update(cx, |t, cx| t.open_replace(window, cx));
        }
    }

    /// A subscription's limits as the agents last told them: those of the
    /// agent nearest to one, every agent's in the tooltip, put in words only
    /// when it opens (this is drawn every frame).
    fn render_limits(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        // Those past their reset are left out as they are drawn: time passes them, nothing else tells.
        fn live(at: u64, limits: &[meter::Limit], now: u64) -> impl Iterator<Item = &meter::Limit> {
            limits.iter().filter(move |l| !l.stale(at, now))
        }
        let now = state::now();
        let most = |at: u64, limits: &[meter::Limit]| live(at, limits, now).map(|l| l.used).fold(0., f32::max);
        let (_, at, shown) = self.used.usage_shown.limits.iter().filter(|(_, at, l)| live(*at, l, now).next().is_some()).max_by(|a, b| most(a.1, &a.2).total_cmp(&most(b.1, &b.2)))?;
        let text = live(*at, shown, now).map(|l| format!("{} {:.0}%", l.name, l.used)).collect::<Vec<_>>().join(" · ");
        let color = if most(*at, shown) >= 90. { cx.theme().warning } else { cx.theme().muted_foreground };
        let limits = self.used.usage_shown.limits.clone();
        Some(
            div()
                .id("plan-limits")
                .test_support()
                .mr_2()
                .text_xs()
                .text_color(color)
                .child(text)
                .tooltip(move |window, cx| {
                    let now = state::now();
                    let live: Vec<(String, Vec<meter::Limit>)> = limits
                        .iter()
                        .map(|(name, at, l)| (name.clone(), l.iter().filter(|l| !l.stale(*at, now)).cloned().collect::<Vec<_>>()))
                        .filter(|(_, l)| !l.is_empty())
                        .collect();
                    gpui_kit::component::tooltip::Tooltip::new(limits_told(&live, now)).build(window, cx)
                }),
        )
    }

    /// A newer release: one click downloads it and restarts.
    fn render_update(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let release = self.updates.update.as_ref()?;
        let label = if self.updates.updating {
            "↑ updating…".to_string()
        } else {
            format!("↑ update {}", update::when(&release.tag))
        };
        Some(
            Button::new("update")
                .xsmall()
                .ghost()
                .disabled(self.updates.updating)
                .label(label)
                .text_color(crate::theme::signals(cx).accent)
                .tooltip(format!(
                    "Release {} is out. Click to download it ({} MB) and restart; the agents go on.",
                    release.tag,
                    release.size / (1 << 20)
                ))
                .on_click(cx.listener(|this, _, window, cx| this.install_update(window, cx))),
        )
    }

    /// The checkout this was built from lacks commits of its main branch:
    /// one click pulls and builds them.
    fn render_behind(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let behind = self.updates.behind.as_ref()?;
        let branch = behind.base.split_once('/').map_or(behind.base.as_str(), |(_, b)| b);
        let label = if self.updates.rebuilding { "↓ building…".to_string() } else { format!("↓ {branch} +{}", behind.commits) };
        Some(
            Button::new("rebuild")
                .xsmall()
                .ghost()
                .disabled(self.updates.rebuilding)
                .label(label)
                .text_color(crate::theme::signals(cx).accent)
                .tooltip(format!(
                    "{} new commit{} on {}. Click to pull them and build (cargo build --release, a few minutes); ↻ new build then restarts into it.",
                    behind.commits,
                    if behind.commits == 1 { "" } else { "s" },
                    behind.base
                ))
                .on_click(cx.listener(|this, _, window, cx| this.rebuild_from_source(window, cx))),
        )
    }

    /// The binary was rebuilt since the app started: a restart runs it.
    fn render_new_build(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let new = self.build.new.as_ref()?;
        let running = match self.build.running_built() {
            Some(built) => format!("{}, built {}", build_watch::version(), build_watch::clock(built)),
            None => build_watch::version(),
        };
        let tip = format!(
            "Running: {running}\nOn disk: {}, built {}\nClick to restart into it. Agents resume their conversations.",
            new.version,
            build_watch::clock(new.built)
        );
        Some(
            Button::new("new-build")
                .xsmall()
                .ghost()
                .label(if self.updates.restarting { "↻ restarting…".to_string() } else { format!("↻ new build {}", build_watch::clock(new.built)) })
                .disabled(self.updates.restarting)
                .text_color(crate::theme::signals(cx).accent)
                .tooltip(tip)
                .on_click(cx.listener(|this, _, window, cx| this.restart(window, cx))),
        )
    }

    fn render_power_saving(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let saving = lsp::POWER_SAVING.load(std::sync::atomic::Ordering::Relaxed);
        Button::new("power-saving")
            .xsmall()
            .ghost()
            .icon(gpui_kit::component::IconName::Battery)
            // Always there, dim until it is on: the one switch of the app that is wanted in a hurry.
            .when(saving, |b| b.text_color(crate::theme::signals(cx).pending))
            .when(!saving, |b| b.text_color(cx.theme().muted_foreground.opacity(0.6)))
            .tooltip(if saving {
                "Power saving is on: no language servers, no background fetch, no pull request status, no load readout. Click to turn it off."
            } else {
                "Power saving: click to stop the language servers, the background fetch, the pull request status and the load readout."
            })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_power_saving(cx)))
    }

    /// The project and task in view.
    fn render_title(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self
            .active
            .as_ref()
            .and_then(|a| self.find(a))
            .map(|(pi, ti)| {
                let p = &self.projects[pi];
                let t = &p.tasks[ti];
                if t.main && t.title.is_empty() { format!("{} · {}", p.name, t.branch) } else { format!("{} · {}", p.name, t.label()) }
            })
            .unwrap_or_else(|| state::APP_ID.into());
        div().flex_1().min_w_0().px_3().truncate().text_sm().text_color(cx.theme().muted_foreground).child(title)
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let project = self.active_project().or(self.first_project());
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .text_color(cx.theme().muted_foreground)
            .child(if self.projects.is_empty() { "Add a project to start." } else { "Pick a task on the left, or start one." })
            .child(
                h_flex()
                    .gap_2()
                    .when(self.projects.is_empty(), |s| {
                        s.child(
                            Button::new("empty-add-project")
                                .small()
                                .outline()
                                .label("Add project…")
                                .on_click(cx.listener(|this, _, window, cx| this.add_project_dialog(window, cx))),
                        )
                        .child(
                            Button::new("empty-clone")
                                .small()
                                .ghost()
                                .label("Clone a repository…")
                                .on_click(cx.listener(|this, _, window, cx| this.clone_project_dialog(window, cx))),
                        )
                        .child(
                            Button::new("empty-add-remote-project")
                                .small()
                                .ghost()
                                .label("On another machine…")
                                .on_click(cx.listener(|this, _, window, cx| this.add_remote_project_dialog(window, cx))),
                        )
                    })
                    .when_some(project, |s, project| {
                        s.child(
                            Button::new("empty-main")
                                .small()
                                .outline()
                                .label("Open main thread")
                                .on_click(cx.listener(move |this, _, window, cx| this.open_main(project, window, cx))),
                        )
                        .child(
                            Button::new("empty-new-task")
                                .small()
                                .outline()
                                .label("New task…")
                                .on_click(crate::learn::clicked("new_task", cx.listener(move |this, _, window, cx| this.new_task_dialog(project, window, cx)))),
                        )
                    }),
            )
    }
}

/// gpui-cn puts a macOS-style overlay scrollbar on the shared base theme
/// (hidden between scrolls, faint thumb), and every theme rebuild, such as the
/// one for the OS appearance after the window opens, puts it back.
fn visible_scrollbars(cx: &mut App) {
    use gpui_kit::base::{ScrollbarMode, ScrollbarStyles, ScrollbarTheme, Theme};
    if cx.global::<Theme>().scrollbar.mode() == ScrollbarMode::Always {
        return;
    }
    let fg = gpui_kit::component::Theme::global(cx).muted_foreground;
    cx.global_mut::<Theme>().scrollbar = ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Always)
        .with_styles(
            ScrollbarStyles::default()
                .thumb(|s| s.bg(fg.opacity(0.5)))
                .thumb_hover(|s| s.bg(fg.opacity(0.8)))
                .thumb_active(|s| s.bg(fg.opacity(0.8))),
        );
}

/// The plan's limits of each agent, with when each starts again.
fn limits_told(limits: &[(String, Vec<meter::Limit>)], now: u64) -> String {
    let until = |at: u64| {
        let left = at.saturating_sub(now) / 60;
        match (left / 1440, left % 1440 / 60, left % 60) {
            (0, 0, m) => format!("{m}m"),
            (0, h, m) => format!("{h}h {m}m"),
            (d, h, _) => format!("{d}d {h}h"),
        }
    };
    let mut told = "The plan's limits, as the agents last told them".to_string();
    for (name, limits) in limits {
        told.push_str(&format!("\n{name}:"));
        for l in limits {
            let window = match l.name.as_str() {
                "5h" => "5 hours",
                "7d" => "week",
                "spend" => "spend limit",
                other => other,
            };
            told.push_str(&format!("\n  {window}: {:.0}% used", l.used));
            if l.resets > 0 {
                told.push_str(&format!(", starts again in {}", until(l.resets)));
            }
        }
    }
    told
}

fn main() {
    procs::tune_malloc();
    // Run by Claude Code hooks: forward the event and exit before any UI setup.
    let argv: Vec<String> = std::env::args().collect();
    // Before the file can change under a running process.
    let _ = build_watch::build_id();
    procs::tie_children();
    let _ = acp::host::NOTIFY.set(desktop::notify);
    #[cfg(unix)]
    if argv.get(1).map(String::as_str) == Some("--daemon") {
        if argv.get(2).map(String::as_str) == Some("--stdio") {
            daemon::bridge::run();
            return;
        }
        crash::install("daemon");
        let _ = daemon::server::NOTIFY.set(daemon::notify);
        daemon::server::SERVE_MCP.store(true, std::sync::atomic::Ordering::Relaxed);
        daemon::server::run(argv.get(2).map(String::as_str) == Some("--adopt"));
        return;
    }
    // Run by ssh as its SSH_ASKPASS: the question is the only argument.
    #[cfg(unix)]
    if std::env::var_os(askpass::MODE_ENV).is_some() && std::env::var_os(askpass::SOCK_ENV).is_some() {
        std::process::exit(askpass::run(argv.get(1..).unwrap_or_default()));
    }
    if argv.get(1).map(String::as_str) == Some("--acp-host") {
        crash::install("acp-host");
        acp::host::run_process();
        return;
    }
    if argv.get(1).map(String::as_str) == Some("--mcp") {
        crash::install("mcp");
        mcp::run_server();
        return;
    }
    if argv.get(1).map(String::as_str) == Some("--statusline") {
        std::process::exit(meter::run(argv.get(2..).unwrap_or_default()));
    }
    if argv.get(1).map(String::as_str) == Some("--opencode") {
        std::process::exit(ideae_core::opencode::run(argv.get(2..).unwrap_or_default()));
    }
    if argv.get(1).map(String::as_str) == Some("--own-ask") {
        std::process::exit(ideae_core::own::ask::run(argv.get(2..).unwrap_or_default()));
    }
    if argv.get(1).map(String::as_str) == Some("--hook") {
        agent::run_hook(argv.get(2..).unwrap_or_default());
        return;
    }
    if let Some(what) = argv.get(1).filter(|a| *a == "--install" || *a == "--uninstall") {
        let done = if what == "--install" { desktop::install() } else { desktop::uninstall() };
        match done {
            Ok(told) => println!("{told}"),
            Err(e) => {
                eprintln!("ideae {what}: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    // A ticket asked for (`ideae ticket DEV-1`, `ideae://ticket/DEV-1`): to the
    // window that runs, else this one takes it once it is up.
    let asked = match (argv.get(1).map(String::as_str), argv.get(2)) {
        (Some("ticket"), Some(key)) => Some(format!("ticket {key}")),
        (Some(link), _) if link.starts_with(&format!("{}://", deep_link::SCHEME)) => Some(link.to_string()),
        _ => None,
    };
    if let Some(line) = &asked {
        if deep_link::parse(line).is_none() {
            eprintln!("ideae: not a ticket's key or link: {line}");
            std::process::exit(2);
        }
        if deep_link::send(line) {
            return;
        }
        deep_link::deliver(line.clone());
    }
    secrets::preload();
    db::config::preload();
    db::tls::install_provider();
    db::scratch::start();
    mcp::preload();
    acp::spend::preload();
    let mut repos = Vec::new();
    // None: as Settings say; Some(None): --no-agent.
    let mut agent: Option<Option<String>> = None;
    let mut appearance: Option<Appearance> = None;
    let mut open_task: Option<PathBuf> = None;
    let mut args = std::env::args().skip(if asked.is_some() { argv.len() } else { 1 });
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--agent" => agent = Some(args.next()),
            "--no-agent" => agent = Some(None),
            "--task" => open_task = args.next().map(PathBuf::from),
            "--theme" => {
                appearance = args.next().and_then(|v| Appearance::parse(&v))
            }
            "--version" | "-V" => {
                println!("ideae {}", build_watch::version());
                return;
            }
            "--help" | "-h" => {
                println!("usage: ideae [--agent CMD | --no-agent] [--theme auto|light|dark] [--task PATH] [--version] [REPO... | ssh://[user@]host[:port]/path...]\n       ideae ticket KEY | {}://ticket/KEY   (the ticket's task, or a new one for it)\n       ideae --install | --uninstall   (list the app with the system's apps, or remove it)\nRepos join the project list, kept in {}.", deep_link::SCHEME, state::data_dir().join("state.json").display());
                return;
            }
            // A launcher passes what it opens as URLs (`%U`): a folder as file://.
            _ if arg.starts_with("file://") => repos.extend(deep_link::file_url_path(&arg)),
            _ => repos.push(PathBuf::from(arg)),
        }
    }
    crash::install("ideae");
    procs::adopt_shell_env();
    #[cfg(unix)]
    if std::env::var_os("IDEAE_NO_DAEMON").is_none() {
        daemon::client::dial_early();
    }
    std::thread::spawn(desktop::refresh_entry);
    procs::catch_quit_signals();

    menu::before_launch();
    ui_scale::set_at_start(ui_scale::interface_text(&state::settings()));
    let app = gpui_kit::Application::with_platform(std::rc::Rc::new(ui_scale::Scaled(gpui_kit::platform::current_platform(false)))).with_assets(task::Assets);
    // macOS hands a link of the app's scheme to the app, not to a new process.
    app.on_open_urls(|urls| {
        for url in urls {
            deep_link::deliver(url);
        }
    });
    app
        .run(move |cx| {
            gpui_kit::init(cx);
            ui_scale::read_system_text(cx);
            gpui_cn::init(cx);
            theme::init(cx);
            grammars::register();
            cx.bind_keys(gpui_cn::terminal::default_key_bindings());
            visible_scrollbars(cx);
            theme::place_notices(cx);
            cx.observe_global::<gpui_kit::base::Theme>(visible_scrollbars).detach();
            menu::init(cx);
            keymap::bind_all(cx);
            db::password::ask_master_with(task::ask_master_password);
            menu::install(cx);
            stalls::watch(cx);

            // A saved window larger than the screen it opens on (another
            // monitor, another scale) shrinks to fit.
            let screen = cx.primary_display().map(|d| d.bounds());
            let saved = state::load();
            let window_bounds = saved
                .window
                .clone()
                .filter(|w| w.width >= 400. && w.height >= 300.)
                .map(|w| {
                    let (mut width, mut height) = (px(w.width), px(w.height));
                    let mut origin = point(px(w.x), px(w.y));
                    if let Some(screen) = screen {
                        width = width.min(screen.size.width);
                        height = height.min(screen.size.height);
                        origin.x = origin.x.max(screen.origin.x).min(screen.origin.x + screen.size.width - width);
                        origin.y = origin.y.max(screen.origin.y).min(screen.origin.y + screen.size.height - height);
                    }
                    let bounds = Bounds::new(origin, size(width, height));
                    if w.fullscreen {
                        WindowBounds::Fullscreen(bounds)
                    } else if w.maximized {
                        WindowBounds::Maximized(bounds)
                    } else {
                        WindowBounds::Windowed(bounds)
                    }
                })
                .unwrap_or_else(|| WindowBounds::centered(None, size(px(1500.), px(920.)), cx));
            let requested = match window_bounds {
                WindowBounds::Windowed(b) => Some(b.origin),
                _ => None,
            };
            // Debug aid for runs that are only looked at: IDEAE_BEHIND opens
            // the window without taking the keyboard or coming to the front.
            let behind = std::env::var_os("IDEAE_BEHIND").is_some();
            let options = WindowOptions {
                window_bounds: Some(window_bounds),
                app_id: Some(state::APP_ID.into()),
                focus: !behind,
                ..TitleBar::window_options()
            };
            // Before the window, which tells the shell where its menus are.
            global_menu::start(cx);
            let opening = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    let mut workspace = Workspace::with_state(saved, repos, agent, appearance, window, cx);
                    workspace.placed_at(requested);
                    cx.set_global(menu::Target { window: window.window_handle(), workspace: cx.weak_entity() });
                    // Again with the window's spaces and state.
                    cx.defer(menu::install);
                    if let Some(task) = &open_task {
                        workspace.focus_task(task, window, cx);
                    }
                    workspace
                })
            });
            // The window opens on the app's next turn: its menu bar is made for it then.
            cx.spawn(async move |cx| match opening.await {
                Ok(_) => cx.update(|cx| {
                    menu::make_bar(cx);
                    if !behind {
                        cx.activate(true);
                    }
                }),
                Err(error) => {
                    eprintln!("ideae: the window did not open: {error:#}");
                    cx.update(|cx| cx.quit())
                }
            })
            .detach();
            // A quit signal (logout, kill) goes the same way as Exit.
            let signalled = procs::quit_signalled();
            cx.spawn(async move |cx| {
                signalled.await;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
