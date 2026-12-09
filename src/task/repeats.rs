//! A prompt you sent that you wrote in other tasks before (prompts.rs):
//! offered over the agent's tab to keep as a rule its agents read, written
//! only at your click, the lines shown before they go in.

use super::*;

/// Texts ideae put in an agent's input itself, the last few: what of a
/// prompt sent is not yours.
const PUT_KEPT: usize = 8;

/// A prompt said again: offered to keep.
#[derive(Clone, Debug)]
pub struct Offer {
    pub text: String,
    pub tasks: usize,
    pub since: u32,
    /// The project, as the store keys it.
    pub project: String,
}

/// Where a rule goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuleOf {
    /// The repository's, in this task's worktree: reviewed and committed with it.
    Project,
    /// Yours, read by this kind of agent in every project.
    Mine,
}

/// The file of rules an agent of `kind` reads: in a worktree, or in your
/// home. None: that agent reads no such file of yours.
pub fn rule_file(profile: &crate::agents::Profile, of: RuleOf, root: &std::path::Path) -> Option<std::path::PathBuf> {
    use crate::agents::Kind;
    let kind = profile.kind;
    let claude = matches!(kind, Kind::Claude | Kind::Glm);
    match of {
        RuleOf::Project => Some(root.join(if claude { "CLAUDE.md" } else { "AGENTS.md" })),
        RuleOf::Mine => {
            let home = std::env::home_dir()?;
            // Where this profile's agent reads them: its own config folder if it has one.
            match kind {
                Kind::Claude | Kind::Glm => Some(crate::agents::claude::config_dir(profile)?.join("CLAUDE.md")),
                Kind::Codex => Some(crate::agents::codex::home(profile)?.join("AGENTS.md")),
                Kind::OpenCode => Some(home.join(".config/opencode/AGENTS.md")),
                _ => None,
            }
        }
    }
}

/// `text` added at the end of `before`, a blank line between.
pub fn with_rule(before: &str, text: &str) -> String {
    let text = text.trim();
    if before.trim().is_empty() {
        return format!("{text}\n");
    }
    format!("{}\n\n{text}\n", before.trim_end())
}

impl TaskView {
    /// What ideae put in an agent's input itself (a review asked, a failed
    /// check told): not yours when it is sent.
    pub(super) fn note_put(&mut self, text: &str) {
        if self.put.len() == PUT_KEPT {
            self.put.pop_front();
        }
        self.put.push_back(text.to_string());
    }

    /// The part of a prompt sent that you wrote; what ideae put there is
    /// forgotten once sent.
    pub fn own_part(&mut self, sent: &str) -> Option<String> {
        let put: Vec<String> = self.put.iter().filter(|p| sent.contains(p.trim())).cloned().collect();
        self.put.retain(|p| !put.contains(p));
        crate::prompts::own_part(sent, &put)
    }

    pub fn offer_rule(&mut self, offer: Offer, cx: &mut Context<Self>) {
        self.repeat = Some(offer);
        cx.notify();
    }

    fn agent_profile(&self) -> crate::agents::Profile {
        self.agent.launch.as_ref().map(|l| l.profile.clone()).unwrap_or_else(crate::agents::Profile::claude_code)
    }

    /// Over the main agent's tab: what you wrote again, and where to keep it.
    pub(super) fn render_repeat_bar(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.tabs.get(ix)?.agent? == Who::Main).then_some(())?;
        let offer = self.repeat.as_ref()?;
        let times = if offer.tasks == 1 { "1 other task".to_string() } else { format!("{} other tasks", offer.tasks) };
        let kind = self.agent_profile().kind;
        let mine = !crate::hosts::is_remote(&self.root) && rule_file(&self.agent_profile(), RuleOf::Mine, &self.root).is_some();
        let project_file = if matches!(kind, crate::agents::Kind::Claude | crate::agents::Kind::Glm) { "CLAUDE.md" } else { "AGENTS.md" };
        Some(
            h_flex()
                .id("repeat-offer")
                .flex_none()
                .gap_2()
                .px_3()
                .py_1()
                .text_xs()
                .bg(cx.theme().muted)
                .border_b_1()
                .border_color(cx.theme().border)
                .tooltip({
                    let text = offer.text.clone();
                    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                })
                .child(div().flex_1().min_w_0().truncate().child(format!("You wrote this in {times} since {}: keep it as a rule?", crate::prompts::day_label(offer.since))))
                .child(
                    Button::new("repeat-project")
                        .xsmall()
                        .outline()
                        .label(format!("In {project_file}…"))
                        .tooltip("A rule of the repository, in this task's worktree: you see it before it is written, and it is reviewed and committed with the task")
                        .on_click(cx.listener(|this, _, window, cx| this.rule_dialog(RuleOf::Project, window, cx))),
                )
                .when(mine, |bar| {
                    bar.child(
                        Button::new("repeat-mine")
                            .xsmall()
                            .ghost()
                            .label("My rule…")
                            .tooltip("Yours, in the agent's own file in your home: every project's agents of this kind read it")
                            .on_click(cx.listener(|this, _, window, cx| this.rule_dialog(RuleOf::Mine, window, cx))),
                    )
                })
                .child(
                    Button::new("repeat-mute")
                        .xsmall()
                        .ghost()
                        .label("Not again")
                        .tooltip("Not offered again for this, nor for what is like it")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(offer) = this.repeat.take() {
                                cx.background_spawn(async move { crate::prompts::Store::here().mute(&offer.project, &offer.text) }).detach();
                            }
                            cx.notify();
                        })),
                )
                .child(Button::new("repeat-close").xsmall().ghost().label("×").on_click(cx.listener(|this, _, _, cx| {
                    this.repeat = None;
                    cx.notify();
                })))
                .into_any_element(),
        )
    }

    /// The rule to add, as you word it, and the file's end with it: written
    /// at Add, not before.
    fn rule_dialog(&mut self, of: RuleOf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offer) = self.repeat.clone() else { return };
        let Some(path) = rule_file(&self.agent_profile(), of, &self.root) else { return };
        let read_path = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let before = cx.background_spawn(async move { crate::hostfs::read_to_string(&read_path).unwrap_or_default() }).await;
            let _ = this.update_in(cx, |_, window, cx| {
                let input = cx.new(|cx| gpui_kit::component::input::TextareaState::new(window, cx).auto_grow(2, 8));
                input.update(cx, |i, cx| i.set_value(offer.text.clone(), window, cx));
                let view = cx.weak_entity();
                let shown = match of {
                    RuleOf::Project => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    RuleOf::Mine => path.display().to_string(),
                };
                let said = match of {
                    RuleOf::Project => "Written in this task's worktree: it shows in Changes, and goes with the task's commit and review.",
                    RuleOf::Mine => "Written in your own file of this agent: every project's agents of this kind read it from their next session.",
                };
                let before: Rc<str> = before.into();
                window.open_dialog(cx, move |dialog, _, _| {
                    let (input, view, path, before) = (input.clone(), view.clone(), path.clone(), before.clone());
                    let add = {
                        let (input, view, path) = (input.clone(), view.clone(), path.clone());
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let text = input.read(cx).value().trim().to_string();
                            if text.is_empty() {
                                return;
                            }
                            window.close_dialog(cx);
                            let _ = view.update(cx, |t, cx| t.write_rule(path.clone(), text, cx));
                        }
                    };
                    dialog
                        .title(format!("Add a rule to {shown}"))
                        .w(px(640.))
                        .content(move |content, _, cx| {
                            let muted = cx.theme().muted_foreground;
                            let text = input.read(cx).value().trim().to_string();
                            // The file's last lines as they are, and the rule after them.
                            let tail: Vec<String> = before.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().map(str::to_string).collect();
                            let mono = cx.theme().mono_font_family.clone();
                            content.child(
                                v_flex()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("Word it as a standing rule; it is added at the end of the file."))
                                    .child(gpui_kit::component::input::Textarea::new(&input))
                                    .child(
                                        v_flex()
                                            .id("rule-diff")
                                            .max_h(px(220.))
                                            .overflow_y_scroll()
                                            .p_2()
                                            .rounded(cx.theme().radius)
                                            .bg(cx.theme().muted)
                                            .font_family(mono)
                                            .text_xs()
                                            .when(tail.is_empty(), |d| d.child(div().text_color(muted).child(format!("{} is new", path.display()))))
                                            .children(tail.into_iter().map(|line| div().text_color(muted).child(format!("  {line}"))))
                                            .when(!before.trim().is_empty(), |d| d.child(div().text_color(cx.theme().success).child("+")))
                                            .children(text.lines().map(|line| div().text_color(cx.theme().success).child(format!("+ {line}")))),
                                    )
                                    .child(div().text_xs().text_color(muted).child(said)),
                            )
                        })
                        .footer(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(Button::new("rule-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                                .child(Button::new("rule-add").primary().label("Add").on_click(add)),
                        )
                });
            });
        })
        .detach();
    }

    /// The rule written off the UI thread, at the end of the file as it is
    /// then (not as the dialog read it).
    fn write_rule(&mut self, path: std::path::PathBuf, text: String, cx: &mut Context<Self>) {
        self.repeat = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let shown = path.display().to_string();
            let done = cx
                .background_spawn(async move {
                    let before = crate::hostfs::read_to_string(&path).unwrap_or_default();
                    if let Some(dir) = path.parent().filter(|_| !crate::hosts::is_remote(&path)) {
                        std::fs::create_dir_all(dir)?;
                    }
                    crate::hostfs::write(&path, with_rule(&before, &text).as_bytes())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.action = Some(match done {
                    Ok(()) => (true, format!("Rule added to {shown}")),
                    Err(e) => (false, format!("The rule was not added: {e}")),
                });
                let _ = this.refresh_tx.try_send(());
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{RuleOf, rule_file, with_rule};

    #[test]
    fn a_rule_goes_at_the_end_a_blank_line_before_it() {
        assert_eq!(with_rule("", "  Run the check first. "), "Run the check first.\n");
        assert_eq!(with_rule("# Rules\n- one\n\n\n", "Run the check first."), "# Rules\n- one\n\nRun the check first.\n");
    }

    #[test]
    fn each_agent_reads_its_own_file() {
        use crate::agents::Kind;
        let root = std::path::Path::new("/w/t");
        let of = |kind: Kind| crate::agents::Profile { kind, ..crate::agents::Profile::claude_code() };
        assert_eq!(rule_file(&of(Kind::Claude), RuleOf::Project, root).unwrap(), root.join("CLAUDE.md"));
        assert_eq!(rule_file(&of(Kind::Codex), RuleOf::Project, root).unwrap(), root.join("AGENTS.md"));
        assert!(rule_file(&of(Kind::Codex), RuleOf::Mine, root).unwrap().ends_with(".codex/AGENTS.md"));
        assert_eq!(rule_file(&of(Kind::Kimi), RuleOf::Mine, root), None);
        let mut work = of(Kind::Claude);
        work.env.insert("CLAUDE_CONFIG_DIR".into(), "/cfg/work".into());
        assert_eq!(rule_file(&work, RuleOf::Mine, root).unwrap(), std::path::Path::new("/cfg/work/CLAUDE.md"), "the profile's own folder");
    }
}
