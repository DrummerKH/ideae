//! Insights of a project: what its agents' past sessions show together
//! (ideae-core's sessions index) and what ideae saw in its tasks as it
//! happened (insights/events.rs), each finding with what to do about it,
//! in a tab of its main checkout (task/insights.rs); tokens and money by
//! day under them. Read in the background when the tab opens, and once an
//! hour for the sidebar's count of new findings; nothing is applied by
//! itself.

use super::*;
use crate::insights::{self as ins, Read, events::Event, tokens::Billing};
use ideae_core::sessions::{self, Action};
use std::collections::{BTreeSet, HashMap};

/// Days the charts cover.
const CHART_DAYS: u32 = 30;

/// What Insights follows as it happens, and the new findings of each project.
#[derive(Default)]
pub struct Watch {
    /// The rule of each task's last tool call: the permission it may ask.
    calls: HashMap<PathBuf, String>,
    /// A permission asked: its rule, and since when.
    asked: HashMap<PathBuf, (String, u64)>,
    /// Findings not seen yet, by project: since its tab was last opened.
    pub new: HashMap<PathBuf, usize>,
    counting: bool,
}

/// What a read needs, taken on the UI thread.
struct Job {
    root: PathBuf,
    folders: Vec<PathBuf>,
    remote: bool,
    /// Claude Code's folders, each with how its agents are paid for.
    configs: Vec<(PathBuf, Billing)>,
    /// Profiles' names by id, for what chat agents cost.
    names: HashMap<String, String>,
    /// Its tasks' sessions, questions and archives: every agent's transcripts.
    wanted: crate::session_files::Wanted,
    /// Prompts of before given to what you repeat, once.
    backfill: bool,
}


/// A task's folder is the project's: one of its tasks', or a worktree beside its checkout.
fn of_project(root: &Path, folders: &[PathBuf], path: &Path) -> bool {
    if folders.iter().any(|f| f == path) {
        return true;
    }
    let (root, path) = (crate::agents::claude::project_dir(root), crate::agents::claude::project_dir(path));
    path.starts_with(&format!("{root}-worktrees-"))
}

/// The project's cards, charts and the keys of all its findings. Not for the UI thread.
fn read(job: &Job) -> (Read, Vec<String>) {
    let files = ins::files(&job.root);
    let hidden = ins::keys(&files.hidden);
    let now = crate::state::now();
    let (found, sessions_read, index) = if job.remote {
        (Vec::new(), 0, ins::tokens::Index::default())
    } else {
        let (found, read) = crate::session_files::read(&job.wanted, job.backfill);
        let claude: Vec<PathBuf> = crate::session_files::find(&job.wanted).into_iter().filter(|t| t.kind == sessions::Kind::Claude).map(|t| t.path).collect();
        (found, read, ins::tokens::update(&files.tokens, &claude))
    };
    let own = ins::events::findings(&ins::events::read(&files.events), now);
    let all = ins::cards(found, own, &BTreeSet::new());
    let keys: Vec<String> = all.iter().map(|c| c.finding.key.clone()).filter(|k| !hidden.contains(k)).collect();
    let cards = all.into_iter().filter(|c| !hidden.contains(&c.finding.key)).collect();
    let reported: Vec<(u32, String, f64)> = crate::acp::spend::by_day(|r| of_project(&job.root, &job.folders, r))
        .into_iter()
        .map(|(day, id, usd)| (day, job.names.get(&id).cloned().unwrap_or(id), usd))
        .collect();
    let used: Vec<(u32, String, ins::tokens::Tokens)> = crate::acp::spend::tokens_by_day(|r| of_project(&job.root, &job.folders, r))
        .into_iter()
        .map(|(day, id, model, tokens)| (day, if model.is_empty() { job.names.get(&id).cloned().unwrap_or(id) } else { model }, tokens))
        .collect();
    let billing = |path: &Path| job.configs.iter().find(|(dir, _)| path.starts_with(dir)).map_or(Billing::Subscription, |(_, b)| *b);
    let charts = ins::tokens::charts(&index, billing, &reported, &used, (now / 86_400) as u32, CHART_DAYS);
    let cards: Vec<ins::Card> = cards;
    (Read { lost: ins::lost(&cards), cards, sessions: sessions_read, charts, remote: job.remote }, keys)
}

/// How Claude Code of `profile` is paid for: by the token on a key (or
/// another provider's), else a subscription.
pub(crate) fn billing(profile: &crate::agents::Profile) -> Billing {
    let key = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"].iter().any(|k| profile.var(k).is_some());
    if key || matches!(profile.kind, crate::agents::Kind::Glm | crate::agents::Kind::Own) { Billing::Tokens } else { Billing::Subscription }
}

impl Workspace {
    /// What the project's past sessions are found by: its tasks' sessions
    /// and questions, what ideae put in their agents' input.
    pub fn sessions_wanted(&self, pi: usize) -> Option<crate::session_files::Wanted> {
        let p = self.projects.get(pi)?;
        let tasks = p.tasks.iter().map(|t| crate::session_files::TaskSessions { path: t.path.clone(), sessions: t.sessions.clone(), questions: t.questions.clone(), key: if t.group.is_empty() { t.path.display().to_string() } else { format!("group:{}", t.group) } }).collect();
        let put = p.tasks.iter().map(|t| t.prompt.clone()).filter(|t| !t.is_empty()).collect();
        Some(crate::session_files::Wanted::new(&p.path, tasks, put))
    }

    fn insight_job(&self, pi: usize) -> Option<Job> {
        let p = self.projects.get(pi)?;
        let root = p.path.clone();
        let folders: Vec<PathBuf> = p.tasks.iter().map(|t| t.path.clone()).chain([root.clone()]).collect();
        let (configs, names) = crate::state::with_settings(|s| {
            let mut configs: Vec<(PathBuf, Billing)> = s
                .agents
                .iter()
                .filter(|a| matches!(a.kind, crate::agents::Kind::Claude | crate::agents::Kind::Glm))
                .filter_map(|a| Some((crate::agents::claude::config_dir(a)?, billing(a))))
                .collect();
            let plain = crate::agents::Profile::claude_code();
            configs.extend(crate::agents::claude::config_dir(&plain).map(|d| (d, billing(&plain))));
            let names = s.agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
            (configs, names)
        });
        let mut seen = BTreeSet::new();
        let configs = configs.into_iter().filter(|(d, _)| seen.insert(d.clone())).collect();
        let wanted = self.sessions_wanted(pi)?;
        let backfill = crate::state::with_settings(|s| s.offer_rules);
        Some(Job { remote: crate::hosts::is_remote(&root), root, folders, configs, names, wanted, backfill })
    }

    /// The project's Insights tab, in its main checkout, read again.
    pub fn insights(&mut self, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(pi) else { return };
        let (root, name) = (p.path.clone(), p.name.clone());
        match p.tasks.iter().find(|t| t.main) {
            Some(main) => {
                let path = main.path.clone();
                self.switch(&path, window, cx);
            }
            None => self.open_main(pi, window, cx),
        }
        let Some(view) = self.view_of(&root) else { return };
        let workspace = cx.weak_entity();
        let tab = view.update(cx, |t, cx| t.show_insights(root.clone(), name, workspace, window, cx));
        self.insight_tabs_read(&root, tab, window, cx);
    }

    /// The tab's project read again (Read again).
    pub fn read_insights(&mut self, project: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.view_of(project).and_then(|v| v.read(cx).insights_tab());
        if let Some(tab) = tab {
            self.insight_tabs_read(project, tab, window, cx);
        }
    }

    fn insight_tabs_read(&mut self, project: &Path, tab: Entity<crate::task::InsightsView>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pi) = self.project_at(project) else { return };
        let Some(job) = self.insight_job(pi) else { return };
        tab.update(cx, |v, cx| v.reading(cx));
        let root = project.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let (read, keys) = cx
                .background_spawn(async move {
                    let (read, keys) = read(&job);
                    // Seen now: the sidebar counts what comes after.
                    let seen = ins::files(&job.root).seen;
                    if let Some(dir) = seen.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&seen, keys.join("\n"));
                    (read, keys)
                })
                .await;
            drop(keys);
            let _ = tab.update(cx, |v, cx| v.loaded(read, cx));
            let _ = this.update(cx, |this, cx| {
                if this.insight.new.remove(&root).is_some() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Each project's findings counted against those seen when its tab
    /// was last opened: the sidebar's number. In the background, a project
    /// after another; skipped while a count is under way.
    pub(super) fn count_new_insights(&mut self, cx: &mut Context<Self>) {
        if self.insight.counting {
            return;
        }
        let jobs: Vec<Job> = (0..self.projects.len()).filter_map(|pi| self.insight_job(pi)).collect();
        if jobs.is_empty() {
            return;
        }
        self.insight.counting = true;
        cx.spawn(async move |this, cx| {
            let counted = cx
                .background_spawn(async move {
                    jobs.iter()
                        .map(|job| {
                            let (_, keys) = read(job);
                            let seen = ins::keys(&ins::files(&job.root).seen);
                            (job.root.clone(), ins::new_since(&keys, &seen))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.insight.counting = false;
                let new: HashMap<PathBuf, usize> = counted.into_iter().filter(|(_, n)| *n > 0).collect();
                if new != this.insight.new {
                    this.insight.new = new;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// New findings of the project, for its row in the sidebar.
    pub fn new_insights(&self, pi: usize) -> usize {
        self.projects.get(pi).and_then(|p| self.insight.new.get(&p.path)).copied().unwrap_or(0)
    }

    /// A task of a card: gone to, when it is still here.
    pub fn go_to_task(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.find(path).is_some() {
            self.switch(path, window, cx);
        } else {
            window.push_notification(Notification::info("That task is not here any more: archived, or deleted."), cx);
        }
    }

    /// A card's button.
    pub fn insight_action(&mut self, project: &Path, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pi) = self.project_at(project) else { return };
        match action {
            Action::Task { title, prompt } => self.new_task_dialog_with(pi, Some((title, prompt)), window, cx),
            Action::Rule { text } => self.insight_rule(pi, text, window, cx),
            Action::AskWhy { transcript, prompt } => {
                let prompt = format!("{prompt}\n\nThe session's transcript, JSON lines (read what you need of it, not all at once): {}", transcript.display());
                self.ask_about(pi, prompt, "Why it went so".into(), window, cx);
            }
            Action::Allow { rule } => self.insight_allow(pi, rule, window, cx),
        }
    }

    /// A rule for the project's agents: in its checkout's CLAUDE.md or
    /// AGENTS.md (the project's agent's), or your own file of that agent.
    fn insight_rule(&mut self, pi: usize, text: String, window: &mut Window, cx: &mut Context<Self>) {
        use crate::task::{RuleOf, RuleTarget};
        let p = &self.projects[pi];
        let root = p.path.clone();
        let (agents, default) = crate::agents::profiles_for(&root);
        let profile = crate::agents::resolve(&agents, &[], Some(&p.values().agent), &default).cloned().unwrap_or_else(crate::agents::Profile::claude_code);
        let mut targets = Vec::new();
        if let Some(path) = crate::task::rule_file(&profile, RuleOf::Project, &root) {
            targets.push(RuleTarget {
                label: format!("The project's {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                path,
                said: "Written in the project's main checkout: it shows in its Changes, to commit there.",
            });
        }
        if !crate::hosts::is_remote(&root) {
            if let Some(path) = crate::task::rule_file(&profile, RuleOf::Mine, &root) {
                targets.push(RuleTarget { label: "My own".into(), path, said: crate::task::MINE_SAID });
            }
        }
        crate::task::rule_dialog(
            targets,
            text,
            Rc::new(move |path, text, window, cx| {
                window
                    .spawn(cx, async move |cx| {
                        let shown = path.display().to_string();
                        let done = cx.background_spawn(async move { crate::task::write_rule_file(&path, &text) }).await;
                        let _ = cx.update(|window, cx| {
                            window.push_notification(
                                match done {
                                    Ok(()) => Notification::success(format!("Rule added to {shown}")),
                                    Err(e) => Notification::error(format!("The rule was not added: {e}")),
                                },
                                cx,
                            )
                        });
                    })
                    .detach();
            }),
            window,
            cx,
        );
    }

    /// `rule` in the project's `.claude/settings.json`, the change shown
    /// first; written at Allow, to the file as it is then.
    fn insight_allow(&mut self, pi: usize, rule: String, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.projects[pi].path.join(".claude").join("settings.json");
        let read_file = file.clone();
        let rule_read = rule.clone();
        cx.spawn_in(window, async move |_, cx| {
            let (before, after) = cx
                .background_spawn(async move {
                    let before = crate::hostfs::read_to_string(&read_file).unwrap_or_default();
                    let after = ins::allow::with_allow(&before, &rule_read);
                    (before, after)
                })
                .await;
            let _ = cx.update(|window, cx| {
                let after = match after {
                    Ok(Some(after)) => after,
                    Ok(None) => return window.push_notification(Notification::info(format!("{rule} is allowed in .claude/settings.json already.")), cx),
                    Err(e) => return window.push_notification(Notification::error(format!("Nothing written: .claude/settings.json is as you left it, {e}.")).title("Allow"), cx),
                };
                let changed = Rc::new(ins::allow::changed_lines(&before, &after));
                let (file, rule) = (file.clone(), rule.clone());
                window.open_dialog(cx, move |dialog, _, _| {
                    let (changed, file, rule) = (changed.clone(), file.clone(), rule.clone());
                    let shown_file = file.display().to_string();
                    dialog
                        .title(format!("Allow {rule}"))
                        .w(px(640.))
                        .content(move |content, _, cx| {
                            let muted = cx.theme().muted_foreground;
                            let mono = cx.theme().mono_font_family.clone();
                            content.child(
                                v_flex()
                                    .gap_2()
                                    .child(div().text_xs().text_color(muted).child(format!(
                                        "Claude Code's agents of this project stop asking for it: {} gets it in permissions.allow.",
                                        shown_file
                                    )))
                                    .child(
                                        v_flex()
                                            .id("allow-diff")
                                            .max_h(px(260.))
                                            .overflow_y_scroll()
                                            .p_2()
                                            .rounded(cx.theme().radius)
                                            .bg(cx.theme().muted)
                                            .font_family(mono)
                                            .text_xs()
                                            .children(changed.iter().map(|(mark, line)| {
                                                let color = match mark {
                                                    '+' => cx.theme().success,
                                                    '-' => cx.theme().danger,
                                                    _ => muted,
                                                };
                                                div().text_color(color).child(format!("{mark} {line}"))
                                            })),
                                    )
                                    .child(div().text_xs().text_color(muted).child("The file is the team's, in the main checkout: it shows in its Changes, to commit there.")),
                            )
                        })
                        .footer({
                            let (file, rule) = (file.clone(), rule.clone());
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(Button::new("allow-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                                .child(Button::new("allow-write").primary().label("Allow").on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let (file, rule) = (file.clone(), rule.clone());
                                    window
                                        .spawn(cx, async move |cx| {
                                            let shown = rule.clone();
                                            let done = cx
                                                .background_spawn(async move {
                                                    let before = crate::hostfs::read_to_string(&file).unwrap_or_default();
                                                    match ins::allow::with_allow(&before, &rule)? {
                                                        None => Ok(()),
                                                        Some(after) => {
                                                            if let Some(dir) = file.parent().filter(|_| !crate::hosts::is_remote(&file)) {
                                                                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                                                            }
                                                            crate::hostfs::write(&file, after.as_bytes()).map_err(|e| e.to_string())
                                                        }
                                                    }
                                                })
                                                .await;
                                            let _ = cx.update(|window, cx| {
                                                window.push_notification(
                                                    match done {
                                                        Ok(()) => Notification::success(format!("{shown} allowed in .claude/settings.json")),
                                                        Err(e) => Notification::error(format!("Not allowed: {e}")),
                                                    },
                                                    cx,
                                                )
                                            });
                                        })
                                        .detach();
                                }))
                        })
                });
            });
        })
        .detach();
    }

    /// The project of a task, and the task's title.
    fn insight_of(&self, task: &Path) -> Option<(PathBuf, String)> {
        let (pi, ti) = self.find(task)?;
        Some((self.projects[pi].path.clone(), self.projects[pi].tasks[ti].label()))
    }

    /// The project's check after an agent's turn, as it went.
    pub(super) fn note_check(&mut self, task: &Path, failed: bool, command: &str, line: &str) {
        if let Some((project, title)) = self.insight_of(task) {
            ins::note(&project, Event::Check { task: task.to_path_buf(), title, failed, command: command.to_string(), line: line.to_string() });
        }
    }

    /// A request's CI as its host told, when it ended.
    pub(super) fn note_ci(&mut self, task: &Path, pr: Option<&crate::pr::Pr>) {
        use crate::pr::Checks;
        let Some(pr) = pr.filter(|pr| matches!(pr.checks, Checks::Passed | Checks::Failed)) else { return };
        let before = self.entry_mut(task).and_then(|e| e.live.pr.clone());
        if before.is_some_and(|b| b.checks == pr.checks && b.failed == pr.failed) {
            return;
        }
        if let Some((project, title)) = self.insight_of(task) {
            // A run that passed failed at nothing that counts (a job allowed to fail, one retried).
            let failed = match pr.checks {
                Checks::Failed if pr.failed.is_empty() => vec!["CI".to_string()],
                Checks::Failed => pr.failed.clone(),
                _ => Vec::new(),
            };
            ins::note(&project, Event::Ci { task: task.to_path_buf(), title, failed });
        }
    }

    /// Pairs of tasks newly found to conflict.
    pub(super) fn note_clashes(&mut self, found: &HashMap<(PathBuf, PathBuf), std::sync::Arc<Vec<String>>>) {
        for ((a, b), files) in found {
            if files.is_empty() || self.overlap.clashes.get(&(a.clone(), b.clone())) == Some(files) {
                continue;
            }
            let (Some((project, ta)), Some((_, tb))) = (self.insight_of(a), self.insight_of(b)) else { continue };
            ins::note(&project, Event::Conflict { tasks: vec![a.clone(), b.clone()], titles: vec![ta, tb], files: files.to_vec() });
        }
    }

    /// A task's agent asking for permission, and how long it waited for it.
    pub(super) fn watch_permission(&mut self, event: &agent::HookEvent) {
        let task = &event.task;
        let asking = event.event == "Notification" && (event.kind.as_deref() == Some("permission_prompt") || event.message.as_deref().is_some_and(|m| m.contains("permission")));
        if asking {
            if let Some(rule) = self.insight.calls.get(task).cloned() {
                self.insight.asked.entry(task.clone()).or_insert((rule, crate::state::now()));
            }
            return;
        }
        if let Some((rule, since)) = self.insight.asked.remove(task) {
            let secs = crate::state::now().saturating_sub(since);
            if let Some((project, title)) = self.insight_of(task) {
                ins::note(&project, Event::Waited { task: task.clone(), title, rule, secs });
            }
        }
        if event.event == "PreToolUse" {
            match event.tool().and_then(|tool| ins::allow::allow_rule(tool, event.said.as_deref())) {
                Some(rule) => self.insight.calls.insert(task.clone(), rule),
                None => self.insight.calls.remove(task),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::of_project;
    use std::path::{Path, PathBuf};

    #[test]
    fn what_a_chat_agent_cost_is_its_project_s_by_the_task_s_folder() {
        let folders = [PathBuf::from("/elsewhere/task")];
        assert!(of_project(Path::new("/w/app"), &folders, Path::new("/elsewhere/task")));
        assert!(of_project(Path::new("/w/app"), &folders, Path::new("/w/app.worktrees/fix-it")));
        assert!(!of_project(Path::new("/w/app"), &folders, Path::new("/w/app2")));
    }
}
