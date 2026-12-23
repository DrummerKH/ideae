//! Settings applied: what a change sets going, the theme and appearance.

use super::*;

impl Workspace {
    /// The interface text a point larger or smaller, or as the system's (Ctrl+Alt+=, -, 0).
    pub fn step_interface_text(&mut self, by: Option<f32>, cx: &mut Context<Self>) {
        let mut settings = state::settings();
        crate::ui_scale::step(&mut settings, by);
        self.apply_settings(settings, cx);
    }

    /// New settings: they go to the state, and what they change now
    /// changes (new tasks' agent, language servers of open files).
    pub fn apply_settings(&mut self, mut new: state::Settings, cx: &mut Context<Self>) {
        let old = state::settings();
        // Not in the dialog: what was always allowed while it was open stays.
        new.always_allowed = old.always_allowed.clone();
        let licence = new.lsp_licence.take().map(|key| key.trim().to_string()).filter(|key| key != crate::agents::MASK);
        let licence_changed = licence.as_ref().is_some_and(|key| crate::secrets::get(crate::lsp::INTELEPHENSE_LICENCE).as_ref() != Some(key));
        match licence.as_deref() {
            Some("") => crate::secrets::remove(crate::lsp::INTELEPHENSE_LICENCE),
            Some(key) => crate::secrets::set(crate::lsp::INTELEPHENSE_LICENCE, key),
            None => {}
        }
        state::set_settings(new.clone());
        self.resolve_projects(cx);
        // The keys of profiles that are gone.
        for scope in crate::secrets::scopes() {
            if scope.starts_with("lsp:") || crate::integrations::secret_store::is_token_scope(&scope) {
                continue;
            }
            let (profile, name) = scope.split_once('/').unwrap_or_default();
            if !new.agents.iter().any(|p| p.id == profile && p.secrets.contains(name)) {
                crate::secrets::remove(&scope);
            }
        }
        self.on_settings_changed(&old, &new, licence_changed, cx);
        let _ = self.recount_usage();
        self.save_later(cx);
        cx.notify();
    }

    /// What changes now when settings change, here or in another window
    /// (elsewhere.rs): the look, keys, language servers, agents' settings.
    /// `servers_again`: the language servers start again whatever changed.
    pub(crate) fn on_settings_changed(&mut self, old: &state::Settings, new: &state::Settings, servers_again: bool, cx: &mut Context<Self>) {
        if !cfg!(test) {
            gpui_kit::base::input::HUMP_WORDS.store(new.hump_words, std::sync::atomic::Ordering::Relaxed);
        }
        // Lists changed in Settings or another window: Tickets reads them at its next tick.
        if (old.tickets, old.tickets_view, &old.ticket_lists) != (new.tickets, new.tickets_view, &new.ticket_lists) {
            self.tickets.stale = true;
        }
        if (old.theme.as_str(), old.dark_theme(), old.color_blind) != (new.theme.as_str(), new.dark_theme(), new.color_blind) {
            theme::choose(&new.theme, new.dark_theme(), cx);
            theme::set_color_blind(new.color_blind);
            theme::apply_everywhere(self.appearance, cx);
        }
        if old.inlay_hints != new.inlay_hints || old.blame_at_line_end != new.blame_at_line_end || old.line_blame != new.line_blame {
            for view in self.views() {
                view.update(cx, |t, cx| t.code_settings_changed(cx));
            }
        }
        if old.notices_at != new.notices_at {
            theme::place_notices(cx);
        }
        if old.code_font != new.code_font {
            theme::set_code_font(&new.code_font, cx);
        }
        if old.ligatures != new.ligatures {
            theme::set_ligatures(new.ligatures, cx);
        }
        if old.interface_text != new.interface_text {
            let size = crate::ui_scale::interface_text(new);
            // Out of this window's update: every window is told, this one too.
            cx.defer(move |cx| crate::ui_scale::set(size, cx));
        }
        if theme::terminal_appearance(old) != theme::terminal_appearance(new) {
            let appearance = theme::terminal_appearance(new);
            for view in self.views() {
                view.update(cx, |t, cx| t.set_terminal_appearance(&appearance, cx));
            }
        }
        if old.tabs_in_side != new.tabs_in_side {
            for view in self.views() {
                view.update(cx, |t, cx| t.tabs_panel_setting(cx));
            }
        }
        if old.gutter_since_base != new.gutter_since_base {
            for view in self.views() {
                view.update(cx, |t, cx| t.reload_gutters(cx));
            }
        }
        if old.style != new.style {
            for view in self.views() {
                view.update(cx, |t, cx| t.style_changed(cx));
            }
            cx.refresh_windows();
        }
        if old.diff_ignore_whitespace != new.diff_ignore_whitespace {
            cx.set_global(crate::task::DiffWhitespace);
        }
        if old.judge_commands != new.judge_commands || old.always_allowed != new.always_allowed || old.auto_unanswered_minutes != new.auto_unanswered_minutes {
            cx.set_global(crate::task::ChatRules);
        }
        if old.diff_expand_lines != new.diff_expand_lines {
            cx.set_global(gpui_kit::component::diff::DiffExpansionLines(new.diff_expand_lines as usize));
            cx.refresh_windows();
        }
        if old.keys != new.keys {
            crate::keymap::rebind(old, cx);
            // Out of this window's update: the menus read the window.
            cx.defer(crate::menu::install);
        }
        if old.agent_lsp != new.agent_lsp {
            if let Some(bridge) = &self._bridge {
                let _ = bridge.write_settings();
            }
        }
        if old.lsp_off != new.lsp_off || old.lsp_choice != new.lsp_choice || old.lsp_separate != new.lsp_separate || servers_again {
            for view in self.views() {
                view.update(cx, |t, cx| {
                    t.set_language_servers(false, cx);
                    if !crate::lsp::POWER_SAVING.load(std::sync::atomic::Ordering::Relaxed) {
                        t.set_language_servers(true, cx);
                    }
                });
            }
        }
        crate::predict::settings_changed(old, new, cx);
    }

    /// Draws with a theme at once, and keeps it as the one set for the side
    /// drawn now, light or dark: for the list that shows each as it is gone
    /// through.
    pub fn use_theme(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut settings = state::settings();
        let dark = cx.theme().mode.is_dark();
        let (mut light_side, mut dark_side) = (settings.theme.clone(), settings.dark_theme().to_string());
        *if dark { &mut dark_side } else { &mut light_side } = name.to_string();
        theme::choose(&light_side, &dark_side, cx);
        theme::apply(self.appearance, window, cx);
        if (settings.theme.as_str(), settings.dark_theme()) != (light_side.as_str(), dark_side.as_str()) {
            settings.dark_theme = if dark_side == light_side { String::new() } else { dark_side };
            settings.theme = light_side;
            state::set_settings(settings);
            self.save_later(cx);
        }
        cx.notify();
    }

    /// The themes in a list: each shows as it is gone through; Enter
    /// keeps the one reached, Esc goes back to the one there was.
    pub fn theme_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::command::{Command, CommandItem, CommandState};
        let before = theme::family(cx);
        let command = cx.new(|cx| CommandState::new(window, cx));
        let this = cx.weak_entity();
        let focused = Rc::new(std::cell::Cell::new(false));
        window.open_dialog(cx, move |dialog, _, _| {
            let (command, this, focused) = (command.clone(), this.clone(), focused.clone());
            dialog.close_button(false).p_0().w(px(360.)).content(move |content, window, cx| {
                if !focused.replace(true) {
                    let command = command.clone();
                    window.defer(cx, move |window, cx| command.read(cx).focus_handle(cx).focus(window, cx));
                }
                let now = theme::family(cx);
                let (shown, back) = (this.clone(), this.clone());
                content.child(
                    Command::new(&command)
                        .bordered(false)
                        .placeholder("Theme…")
                        .items(theme::FAMILIES.iter().map(|family| CommandItem::new().label(family.name).checked(family.name == now)))
                        .on_select(move |index, window, cx| {
                            if let Some(family) = theme::FAMILIES.get(index.row) {
                                let _ = shown.update(cx, |w, cx| w.use_theme(family.name, window, cx));
                            }
                        })
                        .on_confirm(|_, window, cx| window.close_dialog(cx))
                        .on_cancel(move |window, cx| {
                            let _ = back.update(cx, |w, cx| w.use_theme(before, window, cx));
                        }),
                )
            })
        });
    }

    pub fn set_appearance(&mut self, appearance: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        self.appearance = appearance;
        theme::apply(appearance, window, cx);
        self.save_later(cx);
        cx.notify();
    }
}
