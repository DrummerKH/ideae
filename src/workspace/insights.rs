//! Insights of a project: what its agents' past sessions show together
//! (ideae-core's sessions index), each finding with its evidence and a task
//! to do about it. Read in the background when opened; nothing is applied
//! by itself.

use super::*;
use ideae_core::sessions::{self, Finding};
use gpui_kit::component::StyledExt as _;
use std::collections::BTreeSet;

/// Transcripts read at most: the latest.
const MOST: usize = 300;

/// Where a project's index and the findings you hid are kept.
fn files_of(project: &Path) -> (PathBuf, PathBuf) {
    let name = format!("{:016x}", sessions::hash(project.to_string_lossy().as_bytes()));
    let dir = crate::state::state_dir().join("insights");
    (dir.join(format!("{name}.json")), dir.join(format!("{name}.hidden")))
}

fn hidden(file: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(file).map(|t| t.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

/// Claude Code's transcripts of the project's folders: its checkout, its
/// tasks' worktrees, and worktrees beside it of tasks gone. Not for the UI
/// thread.
fn transcripts(config_dirs: &[PathBuf], folders: &[PathBuf], root: &Path) -> Vec<PathBuf> {
    let names: BTreeSet<String> = folders.iter().map(|f| crate::agents::claude::project_dir(f)).collect();
    let beside = format!("{}-worktrees-", crate::agents::claude::project_dir(root));
    let mut found: Vec<(u64, PathBuf)> = Vec::new();
    for config in config_dirs {
        let Ok(dirs) = std::fs::read_dir(config.join("projects")) else { continue };
        for dir in dirs.flatten() {
            let name = dir.file_name().to_string_lossy().into_owned();
            if !names.contains(&name) && !name.starts_with(&beside) {
                continue;
            }
            let Ok(files) = std::fs::read_dir(dir.path()) else { continue };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().is_some_and(|e| e == "jsonl") {
                    let at = file.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                    found.push((at, path));
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().take(MOST).map(|(_, p)| p).collect()
}

impl Workspace {
    /// The project's insights, read and shown.
    pub fn insights(&mut self, pi: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(pi) else { return };
        if crate::hosts::is_remote(&p.path) {
            return window.push_notification(Notification::info("Insights read agents' sessions on this machine: a project on another machine has none here."), cx);
        }
        let root = p.path.clone();
        let folders: Vec<PathBuf> = p.tasks.iter().map(|t| t.path.clone()).chain([root.clone()]).collect();
        let config_dirs: Vec<PathBuf> = {
            let mut dirs: Vec<PathBuf> = crate::state::with_settings(|s| {
                s.agents.iter().filter(|a| matches!(a.kind, crate::agents::Kind::Claude | crate::agents::Kind::Glm)).filter_map(crate::agents::claude::config_dir).collect()
            });
            dirs.extend(crate::agents::claude::config_dir(&crate::agents::Profile::claude_code()));
            dirs.sort();
            dirs.dedup();
            dirs
        };
        cx.spawn_in(window, async move |this, cx| {
            let job = root.clone();
            let (found, read) = cx
                .background_spawn(async move {
                    let (index_file, hidden_file) = files_of(&job);
                    let files = transcripts(&config_dirs, &folders, &job);
                    let index = sessions::update(&index_file, &files);
                    (sessions::findings(&index, &hidden(&hidden_file)), index.files.len())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(pi) = this.projects.iter().position(|p| p.path == root) {
                    this.insights_dialog(pi, found, read, window, cx);
                }
            });
        })
        .detach();
    }

    fn insights_dialog(&mut self, pi: usize, found: Vec<Finding>, read: usize, window: &mut Window, cx: &mut Context<Self>) {
        let p = &self.projects[pi];
        let (root, name) = (p.path.clone(), p.name.clone());
        let found = Rc::new(RefCell::new(found));
        let this = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let (found, root, this) = (found.clone(), root.clone(), this.clone());
            dialog.title(format!("Insights of {name}")).w(px(680.)).content(move |content, _, cx| {
                let muted = cx.theme().muted_foreground;
                let about = format!("What {read} of its agents' sessions show together (Claude Code's, on this machine), each with a task to do about it.");
                let content = content.child(div().text_xs().text_color(muted).child(about));
                let list = found.borrow().clone();
                if list.is_empty() {
                    return content.child(div().py_4().text_sm().text_color(muted).child("Nothing stands out: no command that fails again and again, no result too large, no file every task changes."));
                }
                let cards = list.into_iter().enumerate().map(|(ix, f)| {
                    let (make, hide) = ((this.clone(), root.clone(), f.clone()), (found.clone(), root.clone(), f.key.clone()));
                    v_flex()
                        .id(SharedString::from(format!("insight-{ix}")))
                        .gap_1()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(div().text_sm().font_semibold().child(f.title.clone()))
                        .children(f.lines.iter().map(|l| div().text_xs().text_color(muted).child(l.clone())))
                        .child(
                            h_flex()
                                .gap_2()
                                .pt_1()
                                .child(Button::new(SharedString::from(format!("insight-task-{ix}"))).xsmall().label("Make a task…").tooltip("A new task with this to do, its prompt written: change it before it starts").on_click(move |_, window, cx| {
                                    let (this, root, f) = (&make.0, &make.1, &make.2);
                                    window.close_dialog(cx);
                                    let _ = this.update(cx, |w, cx| {
                                        if let Some(pi) = w.projects.iter().position(|p| &p.path == root) {
                                            w.new_task_dialog_with(pi, Some((f.task.clone(), f.prompt.clone())), window, cx);
                                        }
                                    });
                                }))
                                .child(Button::new(SharedString::from(format!("insight-hide-{ix}"))).xsmall().ghost().label("Hide").tooltip("Not shown again for this project").on_click(move |_, window, cx| {
                                    let (found, root, key) = (&hide.0, &hide.1, hide.2.clone());
                                    found.borrow_mut().retain(|f| f.key != key);
                                    let file = files_of(root).1;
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
                                    window.refresh();
                                })),
                        )
                });
                content.child(v_flex().id("insights").gap_2().max_h(px(520.)).overflow_y_scroll().children(cards))
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::transcripts;

    #[test]
    fn a_project_s_transcripts_are_its_folders_and_its_worktrees_beside_it() {
        let dir = std::env::temp_dir().join(format!("ideae-insights-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for name in ["-w-app", "-w-app-worktrees-fix-it", "-w-app2", "-elsewhere-task"] {
            std::fs::create_dir_all(dir.join("projects").join(name)).unwrap();
            std::fs::write(dir.join("projects").join(name).join("s.jsonl"), "").unwrap();
        }
        let found = transcripts(&[dir.clone()], &[std::path::PathBuf::from("/elsewhere/task")], std::path::Path::new("/w/app"));
        let mut names: Vec<String> = found.iter().map(|p| p.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["-elsewhere-task", "-w-app-worktrees-fix-it"], "the checkout itself is among the folders given, not found by its name");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
