//! A chat's permissions, the window's side: the answers under a question
//! with why it is asked, what you always allow in a project (kept here,
//! not by the agent, whose own "always" may be wider than it says), and
//! the list of it.

use super::*;
use crate::acp::policy::told;
use crate::acp::thread::Permission;

/// What is always allowed, or whether the model is asked, changed: the
/// hosts of the open chats are told.
pub struct ChatRules;

impl gpui::Global for ChatRules {}

/// How long the agent's model has to look at a command; most of it is the
/// model thinking.
const JUDGE_SECS: u64 = 40;

pub fn judge_secs() -> u64 {
    if crate::state::with_settings(|s| s.judge_commands) { JUDGE_SECS } else { 0 }
}

pub fn auto_unanswered_secs() -> u64 {
    crate::state::with_settings(|s| u64::from(s.auto_unanswered_minutes) * 60)
}

fn key_of(root: &std::path::Path) -> String {
    crate::project_config::project_of(root).display().to_string()
}

pub fn always_in(root: &std::path::Path) -> Vec<String> {
    let project = key_of(root);
    crate::state::with_settings(|s| s.always_allowed.get(&project).cloned().unwrap_or_default())
}

fn change(root: &std::path::Path, change: impl FnOnce(&mut Vec<String>), cx: &mut App) {
    let project = key_of(root);
    let mut settings = crate::state::settings();
    let rules = settings.always_allowed.entry(project.clone()).or_default();
    change(rules);
    if rules.is_empty() {
        settings.always_allowed.remove(&project);
    }
    crate::state::set_settings(settings);
    cx.set_global(ChatRules);
}

/// What you always allow in the project of the task at `root`, each to be
/// taken back.
pub(super) fn list_dialog(root: PathBuf, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let (muted, border, mono) = (cx.theme().muted_foreground, cx.theme().border, cx.theme().mono_font_family.clone());
        let rules = always_in(&root);
        let (list, clear) = (root.clone(), root.clone());
        let any = !rules.is_empty();
        dialog
            .title("Always allowed in this project")
            .w(px(560.))
            .content(move |content, _, _| {
                let rows = rules.iter().enumerate().map(|(n, rule)| {
                    let (root, rule) = (list.clone(), rule.clone());
                    h_flex()
                        .gap_2()
                        .py_1()
                        .border_b_1()
                        .border_color(border)
                        .child(div().flex_1().min_w_0().text_sm().font_family(mono.clone()).child(told(&rule)))
                        .child(Button::new(("always-remove", n)).xsmall().ghost().label("Remove").on_click(move |_, window, cx| {
                            change(&root, |rules| rules.retain(|r| *r != rule), cx);
                            window.refresh();
                        }))
                });
                content.child(
                    v_flex()
                        .gap_2()
                        .child(div().text_sm().text_color(muted).child(if any {
                            "Chat agents of this project's tasks do these without asking. A * is any arguments that stay in the worktree."
                        } else {
                            "Nothing yet. The Always button of an agent's question adds what it says; it is asked for no more in this project's tasks."
                        }))
                        .child(div().id("always-list").max_h(px(360.)).overflow_y_scroll().children(rows)),
                )
            })
            .footer(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .when(any, |d| {
                        d.child(Button::new("always-clear").outline().label("Remove all").on_click(move |_, window, cx| {
                            change(&clear, Vec::clear, cx);
                            window.refresh();
                        }))
                    })
                    .child(Button::new("always-close").primary().label("Close").on_click(|_, window, cx| window.close_dialog(cx))),
            )
    });
}

impl ChatView {
    pub(super) fn send_rules(&self) {
        // A host not there yet, or a conversation only read, has none to tell.
        if self.readonly.is_none() && self.thread.status.live() {
            self.send(ToHost::Rules { always: always_in(&self.spec.cwd), judge_secs: judge_secs(), auto_unanswered_secs: auto_unanswered_secs() });
        }
    }

    /// Why it is asked, and the answers to it. The agent's own "always" is
    /// not among them where ideae answers for it: it would keep it for
    /// itself, wider and out of sight.
    pub(super) fn render_answers(&self, ix: usize, permission: &Permission, cx: &mut Context<Self>) -> AnyElement {
        let request = permission.request;
        let muted = cx.theme().muted_foreground;
        let once = permission.options.iter().find(|o| o.kind == "allow_once").map(|o| o.id.clone());
        let own_always = once.is_none() || (self.own_auto() && permission.always.is_empty());
        let mut buttons: Vec<Button> = Vec::new();
        for (n, option) in permission.options.iter().enumerate().filter(|(_, o)| own_always || o.kind != "allow_always") {
            let id = option.id.clone();
            let key = answer_key(&option.kind).map(|k| format!("  {}", crate::keys::label(&format!("Alt+{}", k.to_uppercase())))).unwrap_or_default();
            let button = Button::new(("chat-answer", ix * 16 + n)).xsmall().label(format!("{}{key}", option.name));
            let button = if option.kind == "allow_once" { button.primary() } else { button.outline() };
            buttons.push(button.on_click(cx.listener(move |this, _, _, _| this.send(ToHost::Answer { request, option: Some(id.clone()) }))));
        }
        if let (Some(once), false) = (once, permission.always.is_empty()) {
            let rules = permission.always.clone();
            let what = rules.iter().map(|r| told(r)).collect::<Vec<_>>().join(", ");
            let at = 1.min(buttons.len());
            buttons.insert(
                at,
                Button::new(("chat-always", ix))
                    .xsmall()
                    .outline()
                    .label(format!("Always: {}", ideae_core::text::ellipsized(&what, 60)))
                    .tooltip(format!("Allow it, and from now on in this project's tasks without asking: {what}. Listed under ⋯."))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(ToHost::Answer { request, option: Some(once.clone()) });
                        let (root, rules) = (this.spec.cwd.clone(), rules.clone());
                        // Every chat is told, this one too: out of its update.
                        cx.defer(move |cx| {
                            change(&root, |kept| kept.extend(rules.into_iter().filter(|r| !kept.contains(r)).collect::<Vec<_>>()), cx);
                        });
                    })),
            );
        }
        v_flex()
            .gap_1()
            .children(permission.why.clone().map(|why| div().min_w_0().text_color(muted).child(why)))
            .child(h_flex().gap_2().pt_1().flex_wrap().items_center().children(buttons).children(permission.until.map(|until| {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
                let left = until.saturating_sub(now).div_ceil(1000);
                h_flex()
                    .gap_1()
                    .items_center()
                    .text_color(muted)
                    .child(format!("Declined in {}:{:02}", left / 60, left % 60))
                    .child(
                        Button::new(("chat-answer-wait", ix))
                            .xsmall()
                            .ghost()
                            .label("Wait for me")
                            .tooltip("No time limit on this question. With one, the agent is told why it was asked and goes on without it; Settings → Agents sets how long.")
                            .on_click(cx.listener(move |this, _, _, _| this.send(ToHost::Wait { request }))),
                    )
            })))
            .into_any_element()
    }
}
