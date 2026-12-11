//! A prompt you sent that you wrote in other tasks before (prompts.rs):
//! offered over the agent's tab to keep as a rule its agents read, a skill
//! or a snippet, the kind its shape suggests first. Nothing is written but
//! at your click: a rule's lines and a snippet's are shown before they go
//! in, a skill opens in the editor unsaved.

use super::*;
use crate::prompts::Kind;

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
    /// The agent it was said to: the bar is over its tab.
    pub who: Who,
    /// How it is best kept, offered first.
    pub kind: Kind,
    /// Still being written in a chat, not sent yet.
    pub draft: bool,
    /// The space of the task's project, by name: a snippet may go there.
    pub space: Option<String>,
}

/// Where a rule goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuleOf {
    /// The repository's, in this task's worktree: reviewed and committed with it.
    Project,
    /// Yours, read by this kind of agent in every project.
    Mine,
}

pub fn reads_claude_files(kind: crate::agents::Kind) -> bool {
    matches!(kind, crate::agents::Kind::Claude | crate::agents::Kind::Glm)
}

/// The file of rules an agent of `kind` reads: in a worktree, or in your
/// home. None: that agent reads no such file of yours.
pub fn rule_file(profile: &crate::agents::Profile, of: RuleOf, root: &std::path::Path) -> Option<std::path::PathBuf> {
    use crate::agents::Kind;
    let kind = profile.kind;
    match of {
        RuleOf::Project => Some(root.join(if reads_claude_files(kind) { "CLAUDE.md" } else { "AGENTS.md" })),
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

/// The folder of a worktree's skills an agent of this profile reads:
/// Claude Code's `.claude/skills`, else the shared `.agents/skills`.
pub fn skills_dir(profile: &crate::agents::Profile, root: &std::path::Path) -> std::path::PathBuf {
    if reads_claude_files(profile.kind) { root.join(".claude").join("skills") } else { root.join(".agents").join("skills") }
}

/// The folders of skills a prompt may be kept in already: the worktree's
/// both, and yours in your home (Claude Code's, and the shared one).
pub fn skill_dirs(profile: &crate::agents::Profile, root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![root.join(".claude").join("skills"), root.join(".agents").join("skills")];
    dirs.extend(crate::agents::claude::config_dir(profile).map(|d| d.join("skills")));
    dirs.extend(std::env::home_dir().map(|h| h.join(".agents").join("skills")));
    dirs
}

/// Skills read at most, and the most of each.
pub const SKILLS_READ: usize = 200;
pub const SKILL_BYTES: u64 = 64 * 1024;

/// The texts of the skills in `dirs`: each folder's SKILL.md. Off the UI
/// thread; a remote task's own folders are read there.
pub fn read_skills(dirs: &[std::path::PathBuf]) -> Vec<String> {
    let mut texts = Vec::new();
    for dir in dirs {
        if crate::hosts::is_remote(dir) {
            let Ok(out) = crate::hostfs::run(dir, "sh", &["-c", "cat */SKILL.md 2>/dev/null | head -c 4000000"], &[], None) else { continue };
            texts.push(String::from_utf8_lossy(&out.stdout).into_owned());
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten().take(SKILLS_READ) {
            let file = entry.path().join("SKILL.md");
            if std::fs::metadata(&file).is_ok_and(|m| m.len() <= SKILL_BYTES)
                && let Ok(text) = std::fs::read_to_string(&file)
            {
                texts.push(text);
            }
        }
    }
    texts
}

/// `text` added at the end of `before`, a blank line between.
pub fn with_rule(before: &str, text: &str) -> String {
    let text = text.trim();
    if before.trim().is_empty() {
        return format!("{text}\n");
    }
    format!("{}\n\n{text}\n", before.trim_end())
}

/// The kinds in the order the bar offers them: the one its shape suggests first.
fn kinds_first(first: Kind) -> [Kind; 3] {
    match first {
        Kind::Rule => [Kind::Rule, Kind::Skill, Kind::Template],
        Kind::Skill => [Kind::Skill, Kind::Template, Kind::Rule],
        Kind::Template => [Kind::Template, Kind::Skill, Kind::Rule],
    }
}

impl TaskView {
    /// What ideae put in an agent's input itself (a review asked, a failed
    /// check told, a question an agent asked): not yours when it is sent.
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

    /// The part you wrote of what a chat's input holds, not sent yet: what
    /// ideae put there is still noted for when it is.
    pub fn own_part_of_draft(&self, text: &str) -> Option<String> {
        let put: Vec<String> = self.put.iter().filter(|p| text.contains(p.trim())).cloned().collect();
        crate::prompts::own_part(text, &put)
    }

    pub fn offer_rule(&mut self, offer: Offer, cx: &mut Context<Self>) {
        self.repeat = Some(offer);
        cx.notify();
    }

    /// What is being written in `who`'s chat looked at: offered, or an
    /// offer of before, of a draft, gone.
    pub fn offer_draft(&mut self, who: Who, offer: Option<Offer>, cx: &mut Context<Self>) {
        match offer {
            Some(offer) => self.repeat = Some(offer),
            None if self.repeat.as_ref().is_some_and(|o| o.draft && o.who == who) => self.repeat = None,
            None => return,
        }
        cx.notify();
    }

    /// What a prompt said again is compared with to tell whether it is kept
    /// already: the folders of skills, as this task's agent reads them.
    pub fn skill_dirs(&self) -> Vec<std::path::PathBuf> {
        skill_dirs(&self.agent_profile(), &self.root)
    }

    fn agent_profile(&self) -> crate::agents::Profile {
        self.agent.launch.as_ref().map(|l| l.profile.clone()).unwrap_or_else(crate::agents::Profile::claude_code)
    }

    /// Over the tab of the agent it was said to: what you wrote again, and
    /// how to keep it.
    pub(super) fn render_repeat_bar(&self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let offer = self.repeat.as_ref()?;
        (self.tabs.get(ix)?.agent? == offer.who).then_some(())?;
        let times = if offer.tasks == 1 { "1 other task".to_string() } else { format!("{} other tasks", offer.tasks) };
        let kind = self.agent_profile().kind;
        let mine = !crate::hosts::is_remote(&self.root) && rule_file(&self.agent_profile(), RuleOf::Mine, &self.root).is_some();
        let project_file = if reads_claude_files(kind) { "CLAUDE.md" } else { "AGENTS.md" };
        let said = if offer.draft {
            format!("You wrote this in {times} since {}: keep it as a {} rather than write it again?", crate::prompts::day_label(offer.since), offer.kind.word())
        } else {
            format!("You wrote this in {times} since {}: keep it as a {}?", crate::prompts::day_label(offer.since), offer.kind.word())
        };
        let skill_folder = if reads_claude_files(kind) { ".claude/skills" } else { ".agents/skills" };
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (n, k) in kinds_first(offer.kind).into_iter().enumerate() {
            let style = |b: Button| if n == 0 { b.outline() } else { b.ghost() };
            match k {
                Kind::Rule => {
                    buttons.push(
                        style(Button::new("repeat-project"))
                            .xsmall()
                            .label(format!("In {project_file}…"))
                            .tooltip("A rule of the repository, in this task's worktree: you see it before it is written, and it is reviewed and committed with the task")
                            .on_click(cx.listener(|this, _, window, cx| this.rule_dialog(RuleOf::Project, window, cx)))
                            .into_any_element(),
                    );
                    if mine {
                        buttons.push(
                            Button::new("repeat-mine")
                                .xsmall()
                                .ghost()
                                .label("My rule…")
                                .tooltip("Yours, in the agent's own file in your home: every project's agents of this kind read it")
                                .on_click(cx.listener(|this, _, window, cx| this.rule_dialog(RuleOf::Mine, window, cx)))
                                .into_any_element(),
                        );
                    }
                }
                Kind::Skill => buttons.push(
                    style(Button::new("repeat-skill"))
                        .xsmall()
                        .label("Skill…")
                        .tooltip(format!("A skill in {skill_folder} of this task's worktree, opened in the editor unsaved for you to word: the agent reads it when the task calls for it"))
                        .on_click(cx.listener(|this, _, window, cx| this.skill_draft(window, cx)))
                        .into_any_element(),
                ),
                Kind::Template => buttons.push(
                    style(Button::new("repeat-snippet"))
                        .xsmall()
                        .label("Snippet…")
                        .tooltip("A snippet of ideae, what changes made $1…$n: inserted from the palette (Insert snippet…) or a new task's prompt, for any agent; yours, a space's, the project's or the team's")
                        .on_click(cx.listener(|this, _, window, cx| this.snippet_dialog(window, cx)))
                        .into_any_element(),
                ),
            }
        }
        Some(
            h_flex()
                .id("repeat-offer")
                .test_support()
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
                .child(div().flex_1().min_w_0().truncate().child(said))
                .children(buttons)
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
        let target = match of {
            RuleOf::Project => RuleTarget {
                label: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                path,
                said: "Written in this task's worktree: it shows in Changes, and goes with the task's commit and review.",
            },
            RuleOf::Mine => RuleTarget { label: path.display().to_string(), path, said: MINE_SAID },
        };
        let view = cx.weak_entity();
        rule_dialog(
            vec![target],
            offer.text,
            Rc::new(move |path, text, _, cx| {
                let _ = view.update(cx, |t, cx| t.write_rule(path, text, cx));
            }),
            window,
            cx,
        );
    }

    /// The rule written off the UI thread, at the end of the file as it is
    /// then (not as the dialog read it).
    fn write_rule(&mut self, path: std::path::PathBuf, text: String, cx: &mut Context<Self>) {
        self.repeat = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let shown = path.display().to_string();
            let done = cx.background_spawn(async move { write_rule_file(&path, &text) }).await;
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

    /// A skill of the prompt, drafted in the editor in a folder of a name of
    /// its words that no skill has: written when you save it, never over one.
    fn skill_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(offer) = self.repeat.take() else { return };
        cx.notify();
        let dir = skills_dir(&self.agent_profile(), &self.root);
        let name = crate::prompts::name_of(&offer.text);
        cx.spawn_in(window, async move |this, cx| {
            let (name, path) = cx
                .background_spawn(async move {
                    let mut n = 1;
                    loop {
                        let candidate = if n == 1 { name.clone() } else { format!("{name}-{n}") };
                        let folder = dir.join(&candidate);
                        if n > 99 || crate::hostfs::stat(&folder).is_err() {
                            return (candidate, folder.join("SKILL.md"));
                        }
                        n += 1;
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let shown = path.strip_prefix(&this.root).map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
                this.open_draft(path, crate::prompts::skill_md(&name, &offer.text), window, cx);
                this.action = Some((true, format!("{shown}: a draft, written when you save it")));
                cx.notify();
            });
        })
        .detach();
    }

    /// The prompt as a snippet, what changes made `$1`…`$n`: its name, its
    /// words, the layer it goes in, and what is written there shown first.
    fn snippet_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::layers::Layer;
        use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
        let Some(offer) = self.repeat.clone() else { return };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("its name in the list"));
        name.update(cx, |i, cx| i.set_value(crate::prompts::name_of(&offer.text), window, cx));
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10));
        text.update(cx, |i, cx| i.set_value(crate::prompts::template_of(&offer.text), window, cx));
        let layer = Rc::new(std::cell::Cell::new(Layer::Global));
        let mut layers: Vec<(Layer, String, &'static str)> = vec![(Layer::Global, "Mine, every project".into(), "Kept in Settings: Settings → Agents lists it, for every project.")];
        if let Some(space) = offer.space.clone() {
            layers.push((Layer::Space, format!("Space {space}"), "Kept with the space: its projects have it; Settings for the space lists it."));
        }
        layers.push((Layer::Project, "This project, mine".into(), "Kept on this machine for this project alone: Project settings list it."));
        layers.push((
            Layer::Team,
            "Team (.ideae.toml)".into(),
            "Written in [prompts] of .ideae.toml in this task's worktree: it shows in Changes and goes with the task's commit and review; everyone has it once it is merged.",
        ));
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (name, text, layer, layers, view) = (name.clone(), text.clone(), layer.clone(), layers.clone(), view.clone());
            let keep = {
                let (name, text, layer, view) = (name.clone(), text.clone(), layer.clone(), view.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let id = name.read(cx).value().trim().to_string();
                    let body = text.read(cx).value().trim().to_string();
                    if id.is_empty() || body.is_empty() {
                        return;
                    }
                    window.close_dialog(cx);
                    let snippet = crate::layers::Snippet { id, text: body };
                    let _ = view.update(cx, |t, cx| t.keep_snippet(layer.get(), snippet, cx));
                }
            };
            dialog
                .title("Keep as a snippet")
                .w(px(640.))
                .content(move |content, _, cx| {
                    let muted = cx.theme().muted_foreground;
                    let now = layer.get();
                    let (id, body) = (name.read(cx).value().trim().to_string(), text.read(cx).value().trim().to_string());
                    let written = match now {
                        Layer::Team => {
                            let bare = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
                            let key = if bare { id.clone() } else { toml::Value::String(id.clone()).to_string() };
                            format!("[prompts]\n{key} = {}", toml::Value::String(body.clone()))
                        }
                        _ => format!("{id}:\n{body}"),
                    };
                    let mut choices = h_flex().gap_1();
                    for (l, label, _) in &layers {
                        let (l, layer) = (*l, layer.clone());
                        choices = choices.child(
                            Button::new(SharedString::from(format!("snippet-layer-{l:?}")))
                                .xsmall()
                                .outline()
                                .selected(now == l)
                                .label(label.clone())
                                .on_click(move |_, window, _| {
                                    layer.set(l);
                                    window.refresh();
                                }),
                        );
                    }
                    let about = layers.iter().find(|(l, _, _)| *l == now).map(|(_, _, about)| *about).unwrap_or_default();
                    let mono = cx.theme().mono_font_family.clone();
                    content.child(
                        v_flex()
                            .gap_2()
                            .child(div().text_xs().text_color(muted).child("What changes from task to task is $1…$n: asked when it is inserted, or left to fill."))
                            .child(h_flex().gap_3().child(div().w(px(60.)).flex_none().text_sm().child("Name")).child(div().id("snippet-name").test_support().flex_1().child(Input::new(&name))))
                            .child(Textarea::new(&text))
                            .child(choices)
                            .child(
                                v_flex()
                                    .id("snippet-written")
                                    .test_support()
                                    .max_h(px(180.))
                                    .overflow_y_scroll()
                                    .p_2()
                                    .rounded(cx.theme().radius)
                                    .bg(cx.theme().muted)
                                    .font_family(mono)
                                    .text_xs()
                                    .children(written.lines().map(|line| div().text_color(cx.theme().success).child(format!("+ {line}")).into_any_element()).collect::<Vec<_>>()),
                            )
                            .child(div().text_xs().text_color(muted).child(about)),
                    )
                })
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("snippet-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("snippet-keep").primary().label("Keep").on_click(keep)),
                )
        });
    }

    /// The team's in this worktree's `.ideae.toml`, off the UI thread; any
    /// other layer is the workspace's.
    fn keep_snippet(&mut self, layer: crate::layers::Layer, snippet: crate::layers::Snippet, cx: &mut Context<Self>) {
        self.repeat = None;
        cx.notify();
        if layer != crate::layers::Layer::Team {
            return cx.emit(TaskEvent::KeepSnippet { layer, snippet });
        }
        let path = self.root.join(crate::services::FILE);
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(async move {
                    let before = match crate::hostfs::read_to_string(&path) {
                        Ok(text) => text,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                        Err(e) => return Err(e.to_string()),
                    };
                    let after = crate::layers::with_team_snippet(&before, &snippet.id, &snippet.text)?;
                    crate::hostfs::write(&path, after.as_bytes()).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.action = Some(match done {
                    Ok(()) => (true, format!("Snippet added to {} in this worktree: the team has it once merged", crate::services::FILE)),
                    Err(e) => (false, format!("The snippet was not added: {e}")),
                });
                let _ = this.refresh_tx.try_send(());
                cx.notify();
            });
        })
        .detach();
    }
}

/// What a rule in your own file of an agent means.
pub const MINE_SAID: &str = "Written in your own file of this agent: every project's agents of this kind read it from their next session.";

/// A file a rule may go in, as the rule's dialog offers it.
#[derive(Clone)]
pub struct RuleTarget {
    pub label: String,
    pub path: std::path::PathBuf,
    /// What writing there means.
    pub said: &'static str,
}

/// `text` at the end of the file at `path`, as it is now. Not for the UI thread.
pub fn write_rule_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let before = crate::hostfs::read_to_string(path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        crate::hostfs::create_dir_all(dir)?;
    }
    crate::hostfs::write(path, with_rule(&before, text).as_bytes())
}

/// The dialog of a rule: its words to change, the file it goes in (one of
/// `targets`, chosen when there are several) and that file's end with the
/// rule after it. `add` has the file and the words at Add; nothing is
/// written before.
pub fn rule_dialog(targets: Vec<RuleTarget>, text: String, add: Rc<dyn Fn(std::path::PathBuf, String, &mut Window, &mut App)>, window: &mut Window, cx: &mut App) {
    if targets.is_empty() {
        return;
    }
    let paths: Vec<std::path::PathBuf> = targets.iter().map(|t| t.path.clone()).collect();
    window
        .spawn(cx, async move |cx| {
            let befores: Vec<Rc<str>> = cx
                .background_spawn(async move { paths.iter().map(|p| crate::hostfs::read_to_string(p).unwrap_or_default()).collect::<Vec<String>>() })
                .await
                .into_iter()
                .map(Rc::from)
                .collect();
            let _ = cx.update(|window, cx| {
                let input = cx.new(|cx| gpui_kit::component::input::TextareaState::new(window, cx).auto_grow(2, 8));
                input.update(cx, |i, cx| i.set_value(text.clone(), window, cx));
                let chosen = Rc::new(std::cell::Cell::new(0usize));
                let (targets, befores) = (Rc::new(targets), Rc::new(befores));
                window.open_dialog(cx, move |dialog, _, _| {
                    let (input, targets, befores, chosen, add) = (input.clone(), targets.clone(), befores.clone(), chosen.clone(), add.clone());
                    let on_add = {
                        let (input, targets, chosen) = (input.clone(), targets.clone(), chosen.clone());
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let text = input.read(cx).value().trim().to_string();
                            if text.is_empty() {
                                return;
                            }
                            window.close_dialog(cx);
                            add(targets[chosen.get()].path.clone(), text, window, cx);
                        }
                    };
                    let title = if targets.len() == 1 { format!("Add a rule to {}", targets[0].label) } else { "Add a rule".to_string() };
                    dialog
                        .title(title)
                        .w(px(640.))
                        .content(move |content, _, cx| {
                            let muted = cx.theme().muted_foreground;
                            let text = input.read(cx).value().trim().to_string();
                            let ix = chosen.get();
                            let (target, before) = (&targets[ix], &befores[ix]);
                            // The file's last lines as they are, and the rule after them.
                            let tail: Vec<String> = before.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().map(str::to_string).collect();
                            let mono = cx.theme().mono_font_family.clone();
                            content.child(
                                v_flex()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child("Word it as a standing rule; it is added at the end of the file."))
                                    .child(gpui_kit::component::input::Textarea::new(&input))
                                    .when(targets.len() > 1, |form| {
                                        form.child(h_flex().gap_1().children(targets.iter().enumerate().map(|(n, t)| {
                                            let chosen = chosen.clone();
                                            Button::new(SharedString::from(format!("rule-where-{n}")))
                                                .xsmall()
                                                .label(t.label.clone())
                                                .tooltip(t.path.display().to_string())
                                                .when(n == ix, |b| b.primary())
                                                .when(n != ix, |b| b.outline())
                                                .on_click(move |_, window, _| {
                                                    chosen.set(n);
                                                    window.refresh();
                                                })
                                        })))
                                    })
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
                                            .when(tail.is_empty(), |d| d.child(div().text_color(muted).child(format!("{} is new", target.path.display()))))
                                            .children(tail.into_iter().map(|line| div().text_color(muted).child(format!("  {line}"))))
                                            .when(!before.trim().is_empty(), |d| d.child(div().text_color(cx.theme().success).child("+")))
                                            .children(text.lines().map(|line| div().text_color(cx.theme().success).child(format!("+ {line}")))),
                                    )
                                    .child(div().text_xs().text_color(muted).child(target.said)),
                            )
                        })
                        .footer(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(Button::new("rule-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                                .child(Button::new("rule-add").primary().label("Add").on_click(on_add)),
                        )
                });
            });
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::{Kind, RuleOf, kinds_first, rule_file, skills_dir, with_rule};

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
        assert_eq!(skills_dir(&of(Kind::Claude), root), root.join(".claude/skills"));
        assert_eq!(skills_dir(&of(Kind::Codex), root), root.join(".agents/skills"));
    }

    #[test]
    fn the_kind_its_shape_suggests_is_offered_first() {
        assert_eq!(kinds_first(super::Kind::Skill)[0], super::Kind::Skill);
        assert_eq!(kinds_first(Kind::Template), [Kind::Template, Kind::Skill, Kind::Rule]);
        assert_eq!(kinds_first(Kind::Rule)[0], Kind::Rule);
    }
}
