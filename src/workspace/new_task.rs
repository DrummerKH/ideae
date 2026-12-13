//! A new task: its dialog (title, prompt, base, variants, agents; a ticket's key or a request's link), what is in
//! its way (a branch or worktree there already), its worktree made.

use super::*;

impl Workspace {
    /// Why a task of this title cannot be made in the project: one is on its
    /// branch already. Asked by New task before it closes, not to lose what was typed.
    fn title_in_the_way(&self, project: usize, title: &str) -> Option<String> {
        let p = self.projects.get(project)?;
        let branch = naming::branch_name_as(title, &p.values().branch);
        self.task_in_the_way(project, &git::task_worktree_dir(&p.path, &branch), &branch)
    }

    /// Asks for a title and, if you like, what to tell the agent; then makes
    /// the branch and worktree.
    pub fn new_task_dialog(&mut self, project: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.new_task_dialog_with(project, None, window, cx)
    }

    /// New task, its title and prompt filled in: a follow-up of a ticket's task.
    pub fn new_task_dialog_with(&mut self, project: usize, filled: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::{Textarea, TextareaState};
        use gpui_kit::component::menu::DropdownMenu as _;
        let prefill = filled;
        let Some(p) = self.projects.get(project) else { return };
        let name = p.name.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("What is it about? DEV-123 Fix login, or plain words"));
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder(if state::settings().send_new_prompt {
                    "For the agent, optional: sent once it is up.\nScreenshots and files: paste or drop them here"
                } else {
                    "For the agent, optional: put into its prompt for you to finish and send.\nScreenshots and files: paste or drop them here"
                })
        });
        // Files for the agent: written into the worktree once it is made.
        let tray = crate::attach::Tray::default();
        // How many variants of the task, and what each one's agent alone is told.
        let count = Rc::new(std::cell::Cell::new(1usize));
        let notes: Vec<Entity<InputState>> = (1..=variants::MOST as u32)
            .map(|v| {
                let hint = match v {
                    1 => "optional, for this agent alone: \"the smallest patch that works\"",
                    2 => "optional: \"refactor what is in the way\"",
                    _ => "optional",
                };
                cx.new(|cx| InputState::new(window, cx).placeholder(format!("{}: {hint}", variants::letter(v))))
            })
            .collect();
        // The agent of each: the project's to start with.
        let first_agent = self.project_agent(project);
        let agents: Vec<Rc<RefCell<String>>> = (0..variants::MOST).map(|_| Rc::new(RefCell::new(first_agent.clone()))).collect();
        // The title, the prompt, the variants' notes and agents, when it can be made.
        let filled_in = {
            let (input, prompt, count, notes, agents, tray) = (input.clone(), prompt.clone(), count.clone(), notes.clone(), agents.clone(), tray.clone());
            move |cx: &App| {
                let title = input.read(cx).value().trim().to_string();
                let text = prompt.read(cx).value().trim().to_string();
                let notes: Vec<String> = notes.iter().take(count.get()).map(|n| n.read(cx).value().trim().to_string()).collect();
                let agents: Vec<String> = agents.iter().take(count.get()).map(|a| a.borrow().clone()).collect();
                // Variants are sent their prompt: there has to be one, files at least.
                (!title.is_empty() && (notes.len() < 2 || !text.is_empty() || !tray.is_empty())).then_some((title, text, notes, agents))
            }
        };
        let this = cx.weak_entity();
        // A ticket in the title fills the prompt, unless you wrote one yourself.
        // Left as it was filled, it is sent: there is nothing to finish.
        let filled: Rc<RefCell<String>> = Rc::default();
        let filled_by_dialog = filled.clone();
        let as_filled = {
            let filled = filled.clone();
            move |text: &str| !text.is_empty() && text == filled.borrow().trim()
        };
        let submit = {
            let (this, filled_in, as_filled, tray) = (this.clone(), filled_in.clone(), as_filled.clone(), tray.clone());
            move |window: &mut Window, cx: &mut App| {
                let Some((title, text, notes, agents)) = filled_in(cx) else { return };
                if let Some(why) = this.upgrade().and_then(|w| w.read(cx).title_in_the_way(project, &title)).filter(|_| notes.len() < 2) {
                    window.push_notification(Notification::error(why).title("Could not create the task"), cx);
                    return;
                }
                window.close_dialog(cx);
                let send = as_filled(&text);
                let _ = this.update(cx, |this, cx| {
                    this.send_next_prompt = send;
                    this.next_files = tray.take();
                    this.create_task(project, title, text, notes, agents, window, cx)
                });
            }
        };
        // The same, of no project: a chat, taken into one later.
        let as_chat = {
            let (this, input, prompt, agents, as_filled, tray) = (this.clone(), input.clone(), prompt.clone(), agents.clone(), as_filled.clone(), tray.clone());
            Rc::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let title = input.read(cx).value().trim().to_string();
                let text = prompt.read(cx).value().trim().to_string();
                let agent = agents[0].borrow().clone();
                window.close_dialog(cx);
                let send = as_filled(&text);
                let _ = this.update(cx, |w, cx| {
                    w.send_next_prompt = send;
                    w.next_files = tray.take();
                    w.new_chat(title, text, agent, window, cx);
                });
            })
        };
        // Runs inside this entity's update, so it cannot go through `submit`.
        let on_enter = {
            let (filled_in, tray) = (filled_in.clone(), tray.clone());
            move |this: &mut Self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
                // Ctrl+Enter in the prompt; Enter in the title is the dialog's.
                let InputEvent::PressEnter { secondary: true, .. } = event else { return };
                if let Some((title, text, notes, agents)) = filled_in(cx) {
                    if let Some(why) = this.title_in_the_way(project, &title).filter(|_| notes.len() < 2) {
                        window.push_notification(Notification::error(why).title("Could not create the task"), cx);
                        return;
                    }
                    window.close_dialog(cx);
                    this.send_next_prompt = as_filled(&text);
                    this.next_files = tray.take();
                    this.create_task(project, title, text, notes, agents, window, cx);
                }
            }
        };
        // Kept by the dialog and gone with it: detached, they would hold the inputs they listen to for good.
        let mut listening = Vec::new();
        // A key that came from a link (Jira, Linear), and the prompt made from
        // it: the title set to the key afterwards gives the same.
        let from_link: Rc<RefCell<Option<(String, String)>>> = Rc::default();
        let fetch: Rc<RefCell<Option<Task<()>>>> = Rc::default();
        let repo = p.path.clone();
        let integrations = crate::integrations::of_resolved(&p.resolved);
        let template = p.values().branch.clone();
        let snippets: Rc<Vec<crate::layers::Snippet>> = Rc::new(p.resolved.prompts.iter().map(|(s, _)| s.clone()).collect());
        let keyed_history = p.keys_in_history == Some(true);
        // origin's branches as last fetched, read once as the dialog opens, no
        // network: what Create will start from is said before it. origin is asked
        // meanwhile, for Create.
        let on_origin: Rc<RefCell<OnOrigin>> = Rc::default();
        {
            let (repo, on_origin) = (repo.clone(), on_origin.clone());
            cx.spawn_in(window, async move |_, cx| {
                // On the app's executor: a thread of its own would wake the dialog
                // from outside it, which a test's scheduler takes for a race.
                let read = cx
                    .background_spawn(async move {
                        // origin asked now, while the title is typed: Create finds its answer and waits on no network.
                        if crate::hostfs::reachable(&repo) {
                            git::ask_origin(&repo);
                        }
                        OnOrigin::read(&repo)
                    })
                    .await;
                *on_origin.borrow_mut() = read;
                let _ = cx.update(|window, _| window.refresh());
            })
            .detach();
        }
        // The same ticket's task, open or archived: one ticket, one task.
        let existing: Rc<RefCell<Option<Existing>>> = Rc::default();
        let read_texts: Rc<RefCell<std::collections::HashMap<String, String>>> = Rc::default();
        // And its pictures, fetched once.
        let read_pictures: Rc<RefCell<std::collections::HashMap<String, Vec<crate::attach::Attachment>>>> = Rc::default();
        let archived: Rc<RefCell<Vec<(String, crate::archive::Archived)>>> = Rc::default();
        {
            // Read once, off the UI thread, as the dialog opens: no network, the archives here.
            let (root, project_path, archived) = (self.archive_dir.clone(), repo.clone(), archived.clone());
            cx.spawn(async move |_, cx| {
                let found = cx
                    .background_spawn(async move {
                        crate::archive::list(&root)
                            .into_iter()
                            .filter(|a| a.meta.project == project_path)
                            .flat_map(|a| {
                                let mut keys: Vec<String> = a.meta.links.iter().filter(|l| l.is_ticket()).map(|l| l.key.clone()).collect();
                                keys.extend(crate::integrations::tickets::key_at_start(&a.meta.title).map(str::to_string));
                                keys.extend(crate::integrations::tickets::keys_in(&a.meta.branch));
                                keys.dedup();
                                keys.into_iter().map(move |k| (k, a.clone()))
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                *archived.borrow_mut() = found;
            })
            .detach();
        }
        {
            let prompt = prompt.clone();
            let (existing, archived, integrations, read_texts) = (existing.clone(), archived.clone(), integrations.clone(), read_texts.clone());
            let (tray, read_pictures) = (tray.clone(), read_pictures.clone());
            listening.push(cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let title = input.read(cx).value().trim().to_string();
                let key = crate::integrations::tickets::ticket_in(&title, &integrations).filter(|f| f.own_issue.is_none()).map(|f| f.ticket.key);
                // A ticket's pictures go with its key in the title.
                if tray.keep_ticket(key.as_deref()) {
                    window.refresh();
                }
                *existing.borrow_mut() = key.and_then(|key| {
                    let open = this.projects.iter().flat_map(|p| &p.tasks).find(|t| {
                        !t.main && (t.links.iter().any(|l| l.is_ticket() && l.key == key) || crate::integrations::tickets::key_at_start(&t.title) == Some(key.as_str()))
                    });
                    match open {
                        Some(t) => Some(Existing::Open(key, t.path.clone(), t.label())),
                        None => archived.borrow().iter().find(|(k, _)| *k == key).map(|(_, a)| Existing::Archived(key, a.clone())),
                    }
                });
                window.refresh();
                let current = prompt.read(cx).value().to_string();
                if !current.trim().is_empty() && current != *filled.borrow() {
                    return;
                }
                let set = |text: String, window: &mut Window, cx: &mut App| {
                    *filled.borrow_mut() = text.clone();
                    prompt.update(cx, |p, cx| p.set_value(text, window, cx));
                };
                // A link pasted: the key names the task, the link goes to the agent.
                // A Linear link has the issue's words too: the branch is named at once.
                // Filled now: the title set from here is no change the input tells of.
                let found = crate::integrations::tickets::ticket_in(&title, &integrations);
                if let Some(found) = found.as_ref().filter(|f| f.pasted.is_some() && f.ticket.kind.is_some_and(|k| k.keyed())) {
                    *fetch.borrow_mut() = None;
                    let (key, url) = (found.ticket.key.clone(), found.pasted.clone().unwrap_or_default());
                    let told = told_of(found, keyed_history);
                    *from_link.borrow_mut() = Some((key.clone(), told.clone()));
                    set(told, window, cx);
                    let named = if found.words.is_empty() { key } else { format!("{key} {}", found.words) };
                    let short = title.replace(&url, &named).split_whitespace().collect::<Vec<_>>().join(" ");
                    let input = input.clone();
                    window.defer(cx, move |window, cx| input.update(cx, |i, cx| i.set_value(short, window, cx)));
                    return;
                }
                // An issue of the project's own repository: `#12`, or its link.
                let own = found.as_ref().and_then(|f| f.own_issue.or_else(|| f.ticket.kind.filter(|k| !k.keyed()).and_then(|_| f.ticket.key.rsplit_once('#')?.1.parse().ok())));
                if let Some(key) = found.as_ref().filter(|f| f.ticket.kind.is_none_or(|k| k.keyed()) && f.own_issue.is_none()).map(|f| f.ticket.key.clone()) {
                    *fetch.borrow_mut() = None;
                    let linked = from_link.borrow().clone().filter(|(k, _)| *k == key).map(|(_, told)| told);
                    // A ticket read already in this dialog: its words again, not asked twice.
                    let read_before = read_texts.borrow().get(&key).cloned();
                    set(read_before.clone().or(linked).unwrap_or_else(|| told_of(found.as_ref().expect("found"), keyed_history)), window, cx);
                    if let Some(pictures) = read_pictures.borrow().get(&key).filter(|_| read_before.is_some()) {
                        tray.set_ticket(&key, pictures);
                    }
                    // Read with your token, once typing pauses: the ticket's title names the task and its
                    // branch at once, its words go into the prompt you see.
                    let reader = found.as_ref().and_then(|f| f.ticket.integration.clone()).and_then(|id| integrations.iter().find(|i| i.id == id && i.connected).cloned());
                    if let Some(reader) = reader.filter(|_| read_before.is_none()) {
                        let (input, prompt, filled, this, read_texts) = (input.clone(), prompt.clone(), filled.clone(), cx.weak_entity(), read_texts.clone());
                        let (tray, read_pictures, integrations) = (tray.clone(), read_pictures.clone(), integrations.clone());
                        let task = window.spawn(cx, async move |cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                            let Ok(read) = this.update_in(cx, |w, window, cx| w.read_ticket(reader.clone(), key.clone(), window, cx)) else { return };
                            let Ok(body) = read.await else { return };
                            let told = cx.update(|window, cx| {
                                let typed = input.read(cx).value().trim().to_string();
                                let current = prompt.read(cx).value().to_string();
                                let told = current.trim().is_empty() || current == *filled.borrow();
                                if told {
                                    let url = reader.tracker().map(|t| t.url_for(&body.key)).unwrap_or_default();
                                    let text = crate::integrations::read::told(&body, reader.kind, &url);
                                    read_texts.borrow_mut().insert(key.clone(), text.clone());
                                    read_texts.borrow_mut().insert(body.key.clone(), text.clone());
                                    *filled.borrow_mut() = text.clone();
                                    prompt.update(cx, |p, cx| p.set_value(text, window, cx));
                                }
                                if typed == key && !body.title.is_empty() {
                                    input.update(cx, |i, cx| i.set_value(format!("{} {}", body.key, body.title), window, cx));
                                }
                                told
                            });
                            // Its pictures, a bug's screenshot, with the words it gave the prompt.
                            if !told.unwrap_or(false) || body.pictures.is_empty() {
                                return;
                            }
                            let Ok(fetched) = this.update(cx, |w, cx| w.ticket_pictures(reader.clone(), body.key.clone(), body.pictures.clone(), cx)) else { return };
                            let pictures = fetched.await;
                            read_pictures.borrow_mut().insert(key.clone(), pictures.clone());
                            read_pictures.borrow_mut().insert(body.key.clone(), pictures.clone());
                            let _ = cx.update(|window, cx| {
                                // By the key the title names now: the ticket's own, or the one typed.
                                let named = crate::integrations::tickets::ticket_in(input.read(cx).value().trim(), &integrations).map(|f| f.ticket.key);
                                if let Some(named) = named.filter(|n| *n == key || *n == body.key) {
                                    tray.set_ticket(&named, &pictures);
                                    window.refresh();
                                }
                            });
                        });
                        *fetch.borrow_mut() = Some(task);
                    }
                } else if let Some(number) = own {
                    let (repo, input, prompt, filled) = (repo.clone(), input.clone(), prompt.clone(), filled.clone());
                    let task = window.spawn(cx, async move |cx| {
                        cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                        let issue = cx.background_spawn(crate::procs::on_thread(move || repo_issue(&repo, number))).await;
                        let Some((issue_title, body)) = issue else { return };
                        let _ = cx.update(|window, cx| {
                            let current = prompt.read(cx).value().to_string();
                            if !current.trim().is_empty() && current != *filled.borrow() {
                                return;
                            }
                            let text = format!("Issue #{number}: {issue_title}\n\n{}\n", body.trim());
                            *filled.borrow_mut() = text.clone();
                            prompt.update(cx, |p, cx| p.set_value(text, window, cx));
                            // Only the reference typed: the issue's title names the task.
                            let typed = input.read(cx).value().trim().to_string();
                            if typed == format!("#{number}") {
                                input.update(cx, |i, cx| i.set_value(format!("#{number} {issue_title}"), window, cx));
                            }
                        });
                    });
                    *fetch.borrow_mut() = Some(task);
                } else if !filled.borrow().is_empty() {
                    set(String::new(), window, cx);
                }
            }));
        }
        // Ctrl+Enter creates it from the title too, as from the prompt.
        let on_title_enter = on_enter.clone();
        listening.push(cx.subscribe_in(&input, window, move |this, _, event: &InputEvent, window, cx| on_title_enter(this, event, window, cx)));
        listening.push(cx.subscribe_in(&prompt, window, move |this, _, event: &InputEvent, window, cx| on_enter(this, event, window, cx)));
        let listening = Rc::new(listening);
        let focused = std::rc::Rc::new(std::cell::Cell::new(false));
        let this_for_existing = cx.weak_entity();
        // A ticket's link copied before New task: offered, not put in unasked.
        let from_clipboard = if prefill.is_none() && state::with_settings(|s| s.tickets) {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .map(|text| text.trim().to_string())
                .filter(|text| text.len() < 2048 && text.starts_with("http") && !text.contains(char::is_whitespace))
                .and_then(|url| crate::integrations::tickets::ticket_of_url(&url, &integrations).map(|f| (f.ticket.key, url)))
        } else {
            None
        };
        // Filled in: the title as typed (its ticket read from it), then the prompt over what that gave.
        if let Some((title, mut text)) = prefill {
            // Set here, the title tells no change: its ticket's prompt is made here too.
            if text.is_empty()
                && let Some(found) = crate::integrations::tickets::ticket_in(&title, &integrations).filter(|f| f.own_issue.is_none())
            {
                text = told_of(&found, keyed_history);
                *filled_by_dialog.borrow_mut() = text.clone();
            }
            input.update(cx, |i, cx| i.set_value(title, window, cx));
            let prompt = prompt.clone();
            if !text.is_empty() {
                window.defer(cx, move |window, cx| prompt.update(cx, |p, cx| p.set_value(text, window, cx)));
            }
        }
        window.open_dialog(cx, move |dialog, _, cx| {
            let (input, prompt, submit, focused) = (input.clone(), prompt.clone(), submit.clone(), focused.clone());
            let (same, go) = (existing.borrow().clone(), this_for_existing.clone());
            let (template, on_origin, snippets) = (template.clone(), on_origin.clone(), snippets.clone());
            let clipboard = from_clipboard.clone().filter(|_| input.read(cx).value().trim().is_empty());
            let (count, notes, agents, tray) = (count.clone(), notes.clone(), agents.clone(), tray.clone());
            let attach = tray.button("new-task-attach");
            let _ = &listening;
            let many = count.get();
            let several = state::with_settings(|s| s.several_agents());
            let muted = cx.theme().muted_foreground;
            dialog
                .title(format!("New task in {name}"))
                .w(px(640.))
                // Enter in the title reaches the dialog, which closes on it, its listeners with it.
                .on_ok({
                    let submit = submit.clone();
                    move |_, window, cx| {
                        submit(window, cx);
                        false
                    }
                })
                .content(move |content, window, cx| {
                    if !focused.replace(true) {
                        let input = input.clone();
                        window.defer(cx, move |window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
                    }
                    content.child(tray.target(
                        v_flex()
                            .gap_2()
                            .child(Input::new(&input))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(branch_hint(&input.read(cx).value(), &template)),
                            )
                            // Not to be missed: someone's work may be on it.
                            .when_some(origin_note(&input.read(cx).value(), &template, &on_origin.borrow()), |form, (said, find)| {
                                let go = go.clone();
                                form.child(
                                    h_flex()
                                        .id("on-origin")
                                        .test_support()
                                        .gap_2()
                                        .items_center()
                                        // Wrapped, the button kept in the dialog.
                                        .child(div().flex_1().min_w_0().text_xs().text_color(cx.theme().warning).child(said))
                                        .child(Button::new("review-instead").flex_none().xsmall().outline().label("Review instead…").tooltip("A colleague's work: review it in a task marked a review, not go on with it").on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            let find = find.clone();
                                            let _ = go.update(cx, |w, cx| w.review_dialog_with(project, Some(find), window, cx));
                                        })),
                                )
                            })
                            .when_some(same.clone(), |form, same| form.child(existing_row(same, go.clone(), cx)))
                            .when_some(clipboard.clone(), |form, (key, url)| {
                                let input = input.clone();
                                form.child(
                                    h_flex()
                                        .gap_2()
                                        .child(div().flex_1().text_xs().text_color(cx.theme().muted_foreground).child(format!("Copied: {key}")))
                                        .child(Button::new("clipboard-ticket").xsmall().outline().label(format!("Create from {key}")).on_click(move |_, window, cx| {
                                            input.update(cx, |i, cx| i.set_value(url.clone(), window, cx));
                                        })),
                                )
                            })
                            .child(Textarea::new(&prompt))
                            .children(tray.row("new-task-file", cx))
                            .when(!snippets.is_empty(), |form| {
                                let (snippets, prompt) = (snippets.clone(), prompt.clone());
                                form.child(
                                    h_flex().child(
                                        Button::new("new-task-snippet")
                                            .xsmall()
                                            .ghost()
                                            .label("Insert snippet ▾")
                                            .tooltip("A prompt kept, at the cursor; its $1…$n are yours to fill")
                                            .dropdown_menu(move |mut menu, _, _| {
                                                for snippet in snippets.iter() {
                                                    let (prompt, text) = (prompt.clone(), snippet.text.clone());
                                                    menu = menu.item(gpui_kit::component::menu::PopupMenuItem::new(snippet.id.clone()).on_click(move |_, window, cx| {
                                                        prompt.update(cx, |p, cx| {
                                                            p.insert(text.clone(), window, cx);
                                                            p.focus(window, cx);
                                                        });
                                                    }));
                                                }
                                                menu
                                            }),
                                    ),
                                )
                            })
                            .when(many == 1 && (several || agents_ui::model_picker("probe", agents[0].clone()).is_some()), |form| {
                                form.child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(div().text_sm().child("Agent"))
                                        .child(agents_ui::picker("new-task-agent", agents[0].clone()))
                                        .children(agents_ui::model_picker("new-task-model", agents[0].clone())),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(div().mr_1().text_sm().child("Variants"))
                                    .children((1..=variants::MOST).map(|n| {
                                        let count = count.clone();
                                        Button::new(("variants", n)).xsmall().ghost().label(n.to_string()).selected(many == n).on_click(
                                            move |_, window, _| {
                                                count.set(n);
                                                window.refresh();
                                            },
                                        )
                                    }))
                                    .child(div().ml_2().min_w_0().text_xs().text_color(cx.theme().muted_foreground).child(if many > 1 {
                                        format!("{many} agents get the prompt right away and try it at once, each in a worktree of its own; you keep one.")
                                    } else {
                                        "More than one: several agents try it at once, and you keep the best.".to_string()
                                    })),
                            )
                            .when(many > 1, |form| {
                                // Ways to tell them apart, a click each: into the first line that is empty.
                                let ways = [
                                    ("Smallest patch", "Do it with the smallest patch that works."),
                                    ("Failing test first", "Write a failing test first, then make it pass."),
                                    ("Refactor on the way", "Refactor what is in the way before making the change."),
                                    ("Question the premise", "First question whether the task is the right fix; say so if another is better, and do that."),
                                ];
                                form.children(notes.iter().zip(&agents).take(many).enumerate().map(|(ix, (note, agent))| {
                                    h_flex()
                                        .gap_2()
                                        .child(div().flex_1().child(Input::new(note).small()))
                                        .when(several, |row| row.child(agents_ui::picker(("variant-agent", ix), agent.clone())))
                                        .children(agents_ui::model_picker(("variant-model", ix), agent.clone()))
                                })).child(
                                    h_flex().gap_1().children(ways.into_iter().enumerate().map(|(ix, (name, text))| {
                                        let notes: Vec<Entity<InputState>> = notes.iter().take(many).cloned().collect();
                                        Button::new(("way", ix)).xsmall().ghost().label(name).tooltip(text).on_click(move |_, window, cx| {
                                            if let Some(empty) = notes.iter().find(|note| note.read(cx).value().trim().is_empty()) {
                                                empty.update(cx, |input, cx| input.set_value(text, window, cx));
                                            }
                                        })
                                    })),
                                ).when(
                                    prompt.read(cx).value().trim().is_empty() && tray.is_empty(),
                                    |form| {
                                        form.child(
                                            div()
                                                .text_xs()
                                                .text_color(crate::theme::signals(cx).pending)
                                                .child("Variants need a prompt: it is sent to every agent as it is."),
                                        )
                                    },
                                )
                            }),
                        cx,
                    ))
                })
                .footer({
                    let submit = submit.clone();
                    let as_chat = as_chat.clone();
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(attach)
                        .when(many == 1, |row| {
                            row.child(
                                Button::new("create-chat")
                                    .ghost()
                                    .label("No project: a chat")
                                    .tooltip("The same as a chat of no project, in a folder of its own: taken into a project later, its conversation with it")
                                    .on_click(move |e, window, cx| as_chat(e, window, cx)),
                            )
                        })
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(muted).child(crate::keys::label("Ctrl+Enter")))
                        .child(
                            Button::new("create-task")
                                .primary()
                                .label(if many > 1 { format!("Create {many} variants") } else { "Create".to_string() })
                                .on_click(move |_, window, cx| submit(window, cx)),
                        )
                })
        });
    }

    /// `notes` has what each variant's agent alone is told: two or more
    /// make as many variants of the task (variants.rs). `agents`: the
    /// profile each runs; none given, the project's.
    /// A task has a worktree of its own. A folder without git becomes a
    /// repository for it; while there is no commit to start from, or it
    /// cannot be one (no git, another version control), the work is done in
    /// the folder, by the project's main task.
    pub(super) fn create_task(&mut self, project: usize, title: String, prompt: String, notes: Vec<String>, agents: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        // Taken now, for this task alone, whatever way it is made.
        let given = std::mem::take(&mut self.send_next_prompt);
        let files = std::mem::take(&mut self.next_files);
        let Some(repo) = self.projects.get(project).map(|p| p.path.clone()) else { return };
        // A remote project's: made there as here, once its host is connected (git, its
        // files and its .ideae.toml are read and written there).
        if crate::hosts::is_remote(&repo) {
            let key = repo.clone();
            return self.with_host(&repo, window, cx, Box::new(move |this, window, cx| {
                // By its path: the list may have changed while its host was connected.
                if let Some(project) = this.project_at(&key) {
                    this.create_worktree_task(project, title, prompt, notes, agents, given, files, window, cx)
                }
            }));
        }
        cx.spawn_in(window, async move |this, cx| {
            let folder = repo.clone();
            let has_commit = cx.background_spawn(async move { git::adopt(&folder) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(project) = this.project_at(&repo) else { return };
                if has_commit {
                    return this.create_worktree_task(project, title, prompt, notes, agents, given, files, window, cx);
                }
                this.open_main(project, window, cx);
                let view = this.entry_mut(&repo).and_then(|entry| entry.live.view.clone());
                if let (false, Some(view)) = (prompt.is_empty() && files.is_empty(), view) {
                    view.update(cx, |t, cx| t.queue_prompt_with(prompt, files, given || state::settings().send_new_prompt, window, cx));
                }
                let told = "Tasks get a worktree of their own from a git commit. There is none here yet, so this one works right in the folder.";
                window.push_notification(Notification::info(told).title("Working in the folder"), cx);
            });
        })
        .detach();
    }
}

/// What a new task's agent is told of the ticket its title names.
fn told_of(found: &crate::integrations::tickets::Found, keyed_history: bool) -> String {
    let what = match found.ticket.kind {
        Some(kind) => format!("{} issue", kind.label()),
        None => "Ticket".to_string(),
    };
    let key = &found.ticket.key;
    let told = match &found.ticket.url {
        Some(url) => format!("{what} {key} ({url}): read it, its description and comments, and do what it asks."),
        None => format!("{what} {key}: read it, its description and comments, and do what it asks."),
    };
    // Where the project's commits carry keys, its tracker finds them by it.
    if keyed_history && crate::integrations::tickets::is_key(key) { format!("{told} Start each commit's subject with {key}.") } else { told }
}

/// An issue's title and body, asked of the project's code host (GitHub,
/// GitLab) from here: its repository read where it is, here or on its host.
fn repo_issue(repo: &Path, number: u64) -> Option<(String, String)> {
    crate::integrations::code_host(repo).and_then(|host| host.issue(repo, number)).ok()
}

/// A task of the same ticket as the one being made: open, or archived.
#[derive(Clone)]
enum Existing {
    Open(String, PathBuf, String),
    Archived(String, crate::archive::Archived),
}

/// Under a new task's title: the ticket has a task already; go to it, or
/// restore it. Making a new one anyway is the dialog's own button.
fn existing_row(same: Existing, this: WeakEntity<Workspace>, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let (said, button): (String, Button) = match same {
        Existing::Open(key, path, label) => (
            format!("{key} has a task already: {label}."),
            Button::new("same-ticket-switch").xsmall().outline().label("Switch to it").on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let _ = this.update(cx, |w, cx| w.switch(&path, window, cx));
            }),
        ),
        Existing::Archived(key, item) => (
            format!("{key} was worked on in an archived task: {}.", item.meta.title),
            Button::new("same-ticket-restore").xsmall().outline().label("Restore…").on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let item = item.clone();
                let _ = this.update(cx, |w, cx| w.restore_dialog(item, window, cx));
            }),
        ),
    };
    h_flex()
        .id("same-ticket")
        .test_support()
        .gap_2()
        .child(div().flex_1().text_xs().text_color(muted).child(said))
        .child(button)
}

/// origin's branches as last fetched: by name, and by the ticket keys in
/// their names, the latest first.
#[derive(Default)]
struct OnOrigin {
    named: std::collections::HashMap<String, git::OriginBranch>,
    keyed: std::collections::HashMap<String, Vec<String>>,
}

impl OnOrigin {
    fn read(repo: &Path) -> Self {
        Self::from_branches(git::origin_branches(repo))
    }

    fn from_branches(branches: Vec<git::OriginBranch>) -> Self {
        let mut on = Self::default();
        for branch in branches {
            for key in crate::integrations::tickets::keys_in(&branch.name) {
                on.keyed.entry(key).or_default().push(branch.name.clone());
            }
            on.named.insert(branch.name.clone(), branch);
        }
        on
    }
}

fn branch_hint(title: &str, template: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        "The branch name comes from the title.".into()
    } else if crate::integrations::tickets::key_at_start(title) == Some(title) {
        format!("Branch: {}. The title is named from what its agent reads in the issue", naming::preview(title, template))
    } else {
        let branch = naming::preview(title, template);
        format!("Branch: {branch}")
    }
}

/// What origin has of the branch a title makes, told apart from the branch's
/// line: that branch, which the task then starts from; or others of its key.
/// With what to look for in Review… instead: someone's work is reviewed there.
fn origin_note(title: &str, template: &str, origin: &OnOrigin) -> Option<(String, String)> {
    let title = title.trim();
    if title.is_empty() {
        return None;
    }
    let branch = naming::preview(title, template);
    let by = |b: &git::OriginBranch| format!("last commit by {}, {}", b.author, b.when);
    if let Some(there) = origin.named.get(&branch) {
        return Some((format!("{branch} is on origin already ({}): Create starts the task on it, from its commits.", by(there)), branch));
    }
    let key = crate::integrations::tickets::key_at_start(title)?;
    let others: Vec<&git::OriginBranch> = origin.keyed.get(key).into_iter().flatten().filter_map(|name| origin.named.get(name)).collect();
    let first = others.first()?;
    let more = match others.len() - 1 {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Some((format!("{key} has {} on origin ({}){more}: Create makes {branch} beside it.", first.name, by(first)), key.to_string()))
}

#[cfg(test)]
#[path = "new_task/tests/origin_hint.rs"]
mod origin_hint_tests;

// They script a repository with bash, which Windows lacks or has as WSL's.
#[cfg(all(test, unix))]
#[path = "new_task/tests/in_the_way.rs"]
mod in_the_way_tests;

#[cfg(test)]
#[path = "new_task/tests/ticket.rs"]
mod ticket_tests;

#[cfg(all(test, unix))]
#[path = "new_task/tests/attached.rs"]
mod attached_tests;
