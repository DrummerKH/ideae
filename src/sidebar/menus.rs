//! The rows' menus: a project's and a task's, their items' marks, waiting while one is up.

use super::*;
use crate::commands::ProjectCommand;

impl Workspace {
    /// What a project's menu offers: from its row in the list (a right click, and its +) and from the rail.
    pub(super) fn project_menu(&self, pi: usize) -> impl Fn(PopupMenu, WeakEntity<Workspace>) -> PopupMenu + Clone + 'static {
        let p = &self.projects[pi];
        let merged = p.tasks.iter().filter(|t| !t.main && t.live.side.is_none() && t.live.busy.is_none() && t.live.pr.as_ref().is_some_and(|pr| pr.state == crate::pr::PrState::Merged)).count();
        // Which agent its new tasks run, when there is a choice.
        let profiles: Vec<(String, String)> = crate::state::with_settings(|s| if s.several_agents() { s.agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect() } else { Vec::new() });
        let project_agent = p.settings.agent.clone();
        // Not chosen here: what its space says, or Settings.
        let inherited = match p.resolved.from.agent {
            crate::layers::Layer::Space => format!("New tasks: as its space says ({})", Workspace::describe_value("agent", p.values())),
            _ => "New tasks: the default agent".to_string(),
        };
        let stale = if self.is_presenting() { 0 } else { p.merged_branches.len() };
        let closed_questions = p.tasks.iter().any(|t| t.main && t.questions.iter().any(|q| q.closed > 0));
        let chats = p.chats;
        let menu = move |menu: PopupMenu, this: WeakEntity<Workspace>| {
            // Chats: no main checkout, review, branches or settings of a project to speak of.
            if chats {
                let new = this.clone();
                return menu
                    .item(PopupMenuItem::new("New chat").icon(menu_icon("square-plus")).on_click(move |_, window, cx| {
                        let _ = new.update(cx, |w, cx| w.new_chat(String::new(), String::new(), String::new(), window, cx));
                    }))
                    .item(PopupMenuItem::new("From an archived chat…").icon(menu_icon("archive-restore")).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |w, cx| w.archived_dialog(Some(pi), window, cx));
                    }));
            }
            let (profiles, project_agent, agent_w, inherited) = (profiles.clone(), project_agent.clone(), this.clone(), inherited.clone());
            let (settings, insights) = (this.clone(), this.clone());
            let (a, b, d) = (this.clone(), this.clone(), this.clone());
            let (archived, ask, asked, review) = (this.clone(), this.clone(), this.clone(), this.clone());
            let stale_w = this;
            menu.item(PopupMenuItem::new("Open main thread").icon(menu_icon("house")).on_click(move |_, window, cx| {
                let _ = a.update(cx, |w, cx| w.open_main(pi, window, cx));
            }))
            .separator()
            .item(PopupMenuItem::new("New task…").icon(menu_icon("square-plus")).on_click(move |_, window, cx| {
                let _ = b.update(cx, |w, cx| w.new_task_dialog(pi, window, cx));
                crate::learn::used("new_task", window, cx);
            }))
            .item(PopupMenuItem::new("Ask a question…").icon(menu_icon("message-circle-question-mark")).on_click(move |_, window, cx| {
                let _ = ask.update(cx, |w, cx| w.ask_question_dialog(pi, window, cx));
                crate::learn::used("ask_question", window, cx);
            }))
            .item(PopupMenuItem::new(crate::commands::sentence(ProjectCommand::Review.name())).icon(menu_icon("eye")).on_click(move |_, window, cx| {
                let _ = review.update(cx, |w, cx| w.project_command_at(pi, ProjectCommand::Review, window, cx));
            }))
            // What was: closed questions, archived tasks.
            .separator()
            .when(closed_questions, |menu| {
                menu.item(PopupMenuItem::new("Closed questions…").icon(menu_icon("history")).on_click(move |_, window, cx| {
                    let _ = asked.update(cx, |w, cx| w.closed_questions_dialog(pi, window, cx));
                }))
            })
            .item(PopupMenuItem::new("From an archived task…").icon(menu_icon("archive-restore")).on_click(move |_, window, cx| {
                let _ = archived.update(cx, |w, cx| w.archived_dialog(Some(pi), window, cx));
            }))
            // Only when there is something to clean up, and how much.
            .when(merged > 0 || stale > 0, |menu| menu.separator())
            .when(merged > 0, |menu| {
                menu.item(PopupMenuItem::new(format!("Archive {merged} merged task{}…", if merged == 1 { "" } else { "s" })).icon(menu_icon("archive")).on_click(move |_, window, cx| {
                    let _ = d.update(cx, |w, cx| w.project_command_at(pi, ProjectCommand::ArchiveMerged, window, cx));
                }))
            })
            .when(stale > 0, |menu| {
                menu.item(PopupMenuItem::new(format!("Delete remote branches of my merged PRs ({stale})…")).icon(menu_icon("git-branch-minus")).on_click(move |_, window, cx| {
                    let _ = stale_w.update(cx, |w, cx| w.merged_branches_dialog(pi, window, cx));
                }))
            })
            .separator()
            .when(!chats, |menu| {
                menu.item(PopupMenuItem::new("Insights").icon(menu_icon("lightbulb")).on_click(move |_, window, cx| {
                    let _ = insights.update(cx, |w, cx| w.insights(pi, window, cx));
                }))
            })
            .item(PopupMenuItem::new("Project settings…").icon(menu_icon("settings")).on_click(move |_, window, cx| {
                let _ = settings.update(cx, |w, cx| w.project_settings(pi, window, cx));
            }))
            .separator()
            .map(|mut menu| {
                if profiles.is_empty() {
                    return menu;
                }
                let w = agent_w.clone();
                menu = menu.item(PopupMenuItem::new(inherited).checked(project_agent.is_none()).on_click(move |_, _, cx| {
                    let _ = w.update(cx, |w, cx| w.set_project_agent(pi, None, cx));
                }));
                for (id, name) in &profiles {
                    let (to, w) = (id.clone(), agent_w.clone());
                    menu = menu.item(PopupMenuItem::new(format!("New tasks: {name}")).checked(project_agent.as_ref() == Some(id)).on_click(move |_, _, cx| {
                        let _ = w.update(cx, |w, cx| w.set_project_agent(pi, Some(to.clone()), cx));
                    }));
                }
                menu.separator()
            })
        };
        menu
    }

    /// What a right click on a task offers: the same from its row in the list and from the rail.
    pub(super) fn task_menu(&self, pi: usize, ti: usize, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let task_title = self.task_title(pi, ti, cx);
        let t = &self.projects[pi].tasks[ti];
        let path = t.path.clone();
        let several = crate::state::with_settings(|s| s.several_agents());
        let this = cx.weak_entity();
        let (starred, main) = (t.starred, t.main);
        let (ready, side) = (t.live.busy.is_none(), t.live.side.is_some());
        let can_continue = several && t.live.side.is_none() && ready;
        let hand = crate::commands::InHand { chat: self.projects[pi].chats, ..crate::commands::InHand::basic(t) };
        let can = move |what| hand.allows(what);
        let named = move |what: T| what.in_row(hand.on(what));
        use crate::commands::TaskCommand as T;
        let menu_path = path.clone();
        let branch = t.branch.clone();
        let ticket = t.ticket().cloned().filter(|_| crate::state::with_settings(|s| s.tickets));
        // A chat: taken into a project, put into a space; no branch or variants of its own to speak of.
        let chat = self.projects[pi].chats;
        let chat_spaces: Vec<(Option<String>, String, bool)> = match chat {
            true => std::iter::once((None, "All Spaces Only".to_string()))
                .chain(self.spaces.iter().map(|s| (Some(s.id.clone()), format!("Space {}", s.name))))
                .map(|(id, name)| {
                    let on = t.chat_space == id;
                    (id, name, on)
                })
                .collect(),
            false => Vec::new(),
        };
        let menu = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let (ticket, open_w, open_p, link_w, link_p) = (ticket.clone(), this.clone(), menu_path.clone(), this.clone(), menu_path.clone());
            let (follow_w, follow_p) = (this.clone(), menu_path.clone());
            let star_w = this.clone();
            let (g, pg) = (this.clone(), menu_path.clone());
            let branch = branch.clone();
            // The model's commands (commands.rs) on this row's task.
            let run = |what: T| {
                let (w, p) = (this.clone(), menu_path.clone());
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let _ = w.update(cx, |w, cx| w.task_command_at(&p, what, window, cx));
                }
            };
            // What it is called and how it is found; its variants; its end.
            menu.when(can(T::Rename), |m| {
                m.item(PopupMenuItem::new(named(T::Rename)).icon(menu_icon("pencil")).on_click(run(T::Rename)))
            })
            .when(can(T::Note), |m| m.item(PopupMenuItem::new(named(T::Note)).icon(menu_icon("notepad-text")).on_click(run(T::Note))))
            .item(PopupMenuItem::new(named(T::Star)).icon(menu_icon(if starred { "star-off" } else { "star" })).on_click(run(T::Star)))
            // A colleague's branch made a task of outside Review…, or a review no more.
            .when(can(T::Review), |m| m.item(PopupMenuItem::new(named(T::Review)).icon(menu_icon("eye")).on_click(run(T::Review))))
            .item(crate::copying::item(named(T::CopyTitle), task_title.clone()).icon(menu_icon("copy")))
            .when(can(T::CopyBranchName), |m| {
                m.item(PopupMenuItem::new(named(T::CopyBranchName)).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(branch.clone()));
                }))
            })
            .when(chat, |m| {
                let (w, p) = (this.clone(), menu_path.clone());
                let mut m = m.separator().item(PopupMenuItem::new("To a project…").icon(menu_icon("folder-open")).on_click(move |_, window, cx| {
                    let _ = w.update(cx, |w, cx| w.to_project_dialog(&p, window, cx));
                }));
                // Of more than All: which space shows it.
                if chat_spaces.len() > 1 {
                    for (id, name, on) in chat_spaces.clone() {
                        let (w, p) = (this.clone(), menu_path.clone());
                        m = m.item(PopupMenuItem::new(name).checked(on).on_click(move |_, window, cx| {
                            let _ = w.update(cx, |w, cx| w.set_chat_space(&p, id.clone(), window, cx));
                        }));
                    }
                }
                // Into the system's trash, which Windows has none of here: archived there.
                if ready && !cfg!(windows) {
                    let (w, p) = (this.clone(), menu_path.clone());
                    m = m.item(PopupMenuItem::new("Delete chat…").icon(menu_icon("trash")).on_click(move |_, window, cx| {
                        let _ = w.update(cx, |w, cx| w.delete_chat_dialog(&p, window, cx));
                    }));
                }
                m
            })
            // Its ticket: opened, its link and key copied; a link added by hand.
            .when_some(ticket, |m, ticket| {
                let key = ticket.key.clone();
                m.separator()
                    .item(PopupMenuItem::new(format!("Open {key}")).icon(menu_icon("external-link")).on_click(move |_, window, cx| {
                        let _ = open_w.update(cx, |w, cx| w.open_ticket(&open_p, window, cx));
                    }))
                    .when(!ticket.url.is_empty(), |m| m.item(crate::copying::item("Copy ticket link", ticket.url.clone())))
                    .item(crate::copying::item("Copy ticket key", key.clone()))
                    .when(crate::state::with_settings(|s| s.tickets_view), |m| {
                        let starred = crate::workspace::tickets_view::is_starred(&key);
                        let (key, integration) = (key.clone(), ticket.integration.clone());
                        m.item(PopupMenuItem::new(format!("{} ticket {key}", if starred { "Unstar" } else { "Star" })).icon(menu_icon(if starred { "star-off" } else { "star" })).on_click(move |_, window, cx| {
                            let _ = star_w.update(cx, |w, cx| w.star_ticket(&key, &integration, window, cx));
                        }))
                    })
                    .item(PopupMenuItem::new("New task for this ticket…").on_click(move |_, window, cx| {
                        let _ = follow_w.update(cx, |w, cx| w.new_task_for_ticket(&follow_p, window, cx));
                    }))
            })
            .when(!main && !side, |m| {
                m.item(PopupMenuItem::new("Add a link…").on_click(move |_, window, cx| {
                    let _ = link_w.update(cx, |w, cx| w.add_link_dialog(&link_p, window, cx));
                }))
            })
            .when(can(T::AnotherVariant), |m| {
                m.separator()
                    .item(PopupMenuItem::new(named(T::AnotherVariant)).icon(menu_icon("git-fork")).on_click(run(T::AnotherVariant)))
                    .when(can(T::KeepVariant), |m| m.item(PopupMenuItem::new(named(T::KeepVariant)).on_click(run(T::KeepVariant))))
            })
            .when(can_continue, |m| {
                m.when(main, |m| m.separator()).item(PopupMenuItem::new("Continue with another agent…").icon(menu_icon("bot")).on_click(move |_, window, cx| {
                    let _ = g.update(cx, |w, cx| w.continue_with_dialog(&pg, crate::task::Who::Main, window, cx));
                }))
            })
            .when(can(T::Pause) || can(T::Archive) || can(T::RemoveSide), |m| m.separator())
            // Pause stops what runs and keeps the task; Archive is the end
            // of one, which a restore takes up again.
            .when(can(T::Pause), |m| m.item(PopupMenuItem::new(named(T::Pause)).icon(menu_icon("pause")).on_click(run(T::Pause))))
            // Archived and kept, back on a day: a task to come back to.
            .when(can(T::Defer), |m| m.item(PopupMenuItem::new(named(T::Defer)).icon(menu_icon("clock")).on_click(run(T::Defer))))
            .when(can(T::Archive) || can(T::RemoveSide), |m| {
                let end = if side { T::RemoveSide } else { T::Archive };
                m.item(PopupMenuItem::new(named(end)).icon(menu_icon(if side { "trash" } else { "archive" })).on_click(run(end)))
            })
        };
        menu
    }

    /// What a right click on a question offers: the same from its row in the list and from the rail.
    pub(super) fn question_menu(&self, path: &std::path::Path, q: &crate::state::QuestionState, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let (n, title, answer, path, this) = (q.id, q.title.clone(), q.answer.clone(), path.to_path_buf(), cx.weak_entity());
        // Closed, it has no agent to change until it is asked again.
        let can_continue = q.closed == 0 && crate::state::with_settings(|s| s.several_agents());
        move |menu, _, _| {
            let (note_w, note_p, go_w, go_p) = (this.clone(), path.clone(), this.clone(), path.clone());
            menu.item(PopupMenuItem::new("Note…").icon(menu_icon("notepad-text")).on_click(move |_, window, cx| {
                let _ = note_w.update(cx, |w, cx| w.question_memo_dialog(&note_p, n, window, cx));
            }))
            .item(crate::copying::item("Copy title", title.clone()))
            .when(!answer.is_empty(), |menu| menu.item(crate::copying::item("Copy answer", answer.clone())))
            .when(can_continue, |menu| {
                menu.separator().item(PopupMenuItem::new("Continue with another agent…").icon(menu_icon("bot")).on_click(move |_, window, cx| {
                    let _ = go_w.update(cx, |w, cx| w.continue_with_dialog(&go_p, crate::task::Who::Question(n), window, cx));
                }))
            })
        }
    }
}

/// Waits while a context menu is up, a minute at the most (one whose owner
/// went away is never told closed). Whether there was one to wait for.
pub(crate) async fn menu_waited_out(cx: &mut AsyncApp) -> bool {
    let mut waited = false;
    for _ in 0..300 {
        if !gpui_kit::component::menu::context_menu_open() {
            break;
        }
        waited = true;
        cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
    }
    waited
}

/// A menu item's mark: one of Lucide's drawings in assets/side-icons, by name.
pub(crate) fn menu_icon(name: &str) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::empty().path(SharedString::from(format!("side-icons/{name}.svg")))
}
