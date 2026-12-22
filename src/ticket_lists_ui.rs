//! Settings → Integrations' Ticket lists, the sidebar's Tickets: each a
//! name, the integration it asks and its query, or a saved filter of the
//! tracker's it follows (one of your starred, or a link to it); added,
//! changed, moved, removed, shared (share.rs), and tried before it is kept
//! (Check). Settings' until Save; yours alone, never a team's file.

mod share;
pub use share::{Add, export_dialog, export_one, import_dialog};

use std::{cell::RefCell, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    setting::{SettingField, SettingGroup, SettingItem},
    v_flex,
};
use gpui_kit::{TestSupportExt as _, prelude::FluentBuilder as _, *};

use crate::integrations::Integration;
use crate::integrations::search::{SavedFilter, filter_in};
use crate::layers_ui::{Layers, LayersDraft};
use crate::sidebar::DraggedRow;
use crate::state::{self, TicketList};

/// The integrations a list may ask: Jira's, of Settings and of every project.
pub fn choices(settings: &state::Settings, layers: &Layers) -> Vec<Integration> {
    let global = settings.integrations.iter().filter_map(|e| Integration::from_entry(e, crate::layers::Layer::Global));
    let projects = (0..layers.projects.len()).filter(|&pi| !layers.projects[pi].chats).flat_map(|pi| crate::integrations::of_entries(&layers.integrations(settings, pi)));
    crate::integrations::for_lists(global.chain(projects))
}

pub fn group(draft: &Rc<RefCell<state::Settings>>, layers: &LayersDraft) -> SettingGroup {
    let shown = {
        let (read, write) = (draft.clone(), draft.clone());
        SettingItem::new("Tickets in the sidebar", SettingField::switch(move |_| read.borrow().tickets_view, move |on, _| write.borrow_mut().tickets_view = on).default_value(true))
            .description("Beside Sessions, your lists and starred tickets with their sessions. Off: Sessions alone, nothing read; the lists and stars are kept.")
    };
    let (draft, layers) = (draft.clone(), layers.clone());
    let list = SettingItem::render(move |_, _, cx| {
        let muted = cx.theme().muted_foreground;
        let lists = draft.borrow().ticket_lists.clone();
        let known = choices(&draft.borrow(), &layers.borrow());
        let mut rows = v_flex().gap_1();
        // A row dragged as the sidebar's lists are: dropped on another's, just before it; below the last, last.
        let dropped = |to: usize| {
            let draft = draft.clone();
            move |row: &DraggedRow, window: &mut Window, _: &mut App| {
                if let DraggedRow::List { ix, .. } = row
                    && crate::workspace::tickets_view::moved(&mut draft.borrow_mut().ticket_lists, *ix, to)
                {
                    window.refresh();
                }
            }
        };
        for (ix, list) in lists.iter().enumerate() {
            let asks = known.iter().find(|i| i.id == list.integration).map_or_else(|| format!("{}: not set up", list.integration), |i| i.name.clone());
            let what = list.asks();
            let button = |what: &str, label: &str| Button::new(SharedString::from(format!("ticket-list-{what}-{ix}"))).xsmall().ghost().label(label.to_string());
            let edit = {
                let (draft, layers, list) = (draft.clone(), layers.clone(), list.clone());
                button("edit", "Edit…").on_click(move |_, window, cx| dialog(Editing::At(ix), list.clone(), draft.clone(), layers.clone(), None, window, cx))
            };
            let remove = {
                let draft = draft.clone();
                button("remove", "Remove").on_click(move |_, window, _| {
                    let lists = &mut draft.borrow_mut().ticket_lists;
                    if ix < lists.len() {
                        lists.remove(ix);
                    }
                    window.refresh();
                })
            };
            rows = rows.child(
                h_flex()
                    .id(SharedString::from(format!("ticket-list-row-{ix}")))
                    .test_support()
                    .gap_2()
                    .py_1()
                    .items_center()
                    .cursor_grab()
                    .on_drag(DraggedRow::List { ix, name: SharedString::from(list.name.clone()) }, |row, _, _, cx| cx.new(|_| row.clone()))
                    .drag_over::<DraggedRow>(move |s, row, _, cx| match row {
                        DraggedRow::List { ix: from, .. } if *from != ix => s.border_t_2().border_color(cx.theme().primary),
                        _ => s,
                    })
                    .on_drop(dropped(ix))
                    .child(v_flex().flex_1().min_w_0().child(div().text_sm().child(list.name.clone())).child(div().text_xs().text_color(muted).truncate().child(format!("{asks} · {what}"))))
                    .child(edit)
                    .child(remove),
            );
        }
        if lists.is_empty() {
            let none = if known.is_empty() { "None yet, and no Jira to ask: add one below, with a token." } else { "None yet." };
            rows = rows.child(div().text_xs().text_color(muted).child(none));
        } else {
            // Below the last: dropped there, last.
            rows = rows.child(
                div()
                    .id("ticket-list-end")
                    .test_support()
                    .h(px(10.))
                    .drag_over::<DraggedRow>(|s, _, _, cx| s.border_t_2().border_color(cx.theme().primary))
                    .on_drop(dropped(lists.len())),
            );
        }
        let (adding, layers) = (draft.clone(), layers.clone());
        let export = {
            let (lists, known) = (lists.clone(), known.clone());
            Button::new("ticket-list-export").small().ghost().label("Export lists…").disabled(lists.is_empty()).on_click(move |_, window, cx| export_dialog(lists.clone(), known.clone(), window, cx))
        };
        let import = {
            let draft = draft.clone();
            Button::new("ticket-list-import").small().ghost().label("Import lists…").on_click(move |_, window, cx| {
                let into = draft.clone();
                let add: Add = Rc::new(move |taken, window, _| {
                    into.borrow_mut().ticket_lists.extend(taken);
                    window.refresh();
                });
                import_dialog(draft.borrow().ticket_lists.clone(), known.clone(), add, window, cx)
            })
        };
        rows.child(
            h_flex()
                .pt_1()
                .gap_2()
                .child(Button::new("ticket-list-add").small().outline().label("Add a list…").on_click(move |_, window, cx| dialog(Editing::New, TicketList::default(), adding.clone(), layers.clone(), None, window, cx)))
                .child(export)
                .child(import),
        )
    });
    SettingGroup::new()
        .title("Ticket lists")
        .description("The sidebar's Tickets: your tickets as your queries find them, each with its sessions and a way to start one. Read with the integration's token; asked again every 5 minutes while Tickets is open. The first Jira set up brings one, your open tickets: a list as yours are.")
        .item(shown)
        .item(list)
}

/// Your starred filters of an integration, as read for it.
#[derive(Clone)]
enum Starred {
    Reading(String),
    Read(String, Result<Vec<SavedFilter>, String>),
}

/// What Check found of a query: how many tickets, or what was wrong.
#[derive(Clone)]
enum Checked {
    Asking,
    Found(usize, bool),
    Failed(String),
}

/// What the dialog does with the list it is given.
#[derive(Clone, Copy, PartialEq)]
pub enum Editing {
    New,
    At(usize),
}

/// What follows a list kept, past the draft: the sidebar's dialog puts it in Settings at once.
pub type Kept = Rc<dyn Fn(&mut Window, &mut App)>;

/// Adds a list, or changes the one at its place: in `draft`, then `kept`.
pub fn dialog(editing: Editing, start: TicketList, draft: Rc<RefCell<state::Settings>>, layers: LayersDraft, kept: Option<Kept>, window: &mut Window, cx: &mut App) {
    let known = choices(&draft.borrow(), &layers.borrow());
    // One to ask: the one it had, else the first known.
    let chosen = Rc::new(RefCell::new(Some(start.integration.clone()).filter(|id| !id.is_empty()).or_else(|| known.first().map(|i| i.id.clone())).unwrap_or_default()));
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("What it is: Waiting for review"));
    name.update(cx, |i, cx| i.set_value(start.name.clone(), window, cx));
    let query = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).placeholder("assignee = currentUser() AND statusCategory = \"In Progress\" ORDER BY priority DESC"));
    query.update(cx, |i, cx| i.set_value(start.query.clone(), window, cx));
    // Or a saved filter: one of your starred, or a link to any.
    let by_filter = Rc::new(std::cell::Cell::new(!start.filter.is_empty()));
    let filter = cx.new(|cx| InputState::new(window, cx).placeholder("A link to a filter, or its id"));
    filter.update(cx, |i, cx| i.set_value(start.filter.clone(), window, cx));
    let starred: Rc<RefCell<Option<Starred>>> = Rc::default();
    let checked: Rc<RefCell<Option<Checked>>> = Rc::default();
    let error: Rc<RefCell<Option<&'static str>>> = Rc::default();
    // The chosen integration's starred filters, read once for it while Filter is shown.
    let read_starred = {
        let (known, starred) = (known.clone(), starred.clone());
        Rc::new(move |id: &str, window: &mut Window, cx: &mut App| {
            let Some(integration) = known.iter().find(|i| i.id == id).cloned().filter(|i| i.kind.saved_filters()) else { return };
            if matches!(&*starred.borrow(), Some(Starred::Reading(at) | Starred::Read(at, _)) if *at == integration.id) {
                return;
            }
            *starred.borrow_mut() = Some(Starred::Reading(integration.id.clone()));
            let found = crate::integrations::secret_store::with_token(&integration, cx, crate::integrations::search::starred_filters);
            let (starred, handle, at) = (starred.clone(), window.window_handle(), integration.id.clone());
            cx.spawn(async move |cx| {
                let found = found.await.map_err(|e| e.to_string());
                // Read for the one still chosen, not one left meanwhile.
                if matches!(&*starred.borrow(), Some(Starred::Reading(now)) if *now == at) {
                    *starred.borrow_mut() = Some(Starred::Read(at, found));
                }
                let _ = handle.update(cx, |_, window, _| window.refresh());
            })
            .detach();
        })
    };
    if by_filter.get() {
        read_starred(&chosen.borrow(), window, cx);
    }
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let signals = crate::theme::signals(cx);
        let (name, query, filter, by_filter, starred, read_starred, chosen, checked, error, draft, kept) = (name.clone(), query.clone(), filter.clone(), by_filter.clone(), starred.clone(), read_starred.clone(), chosen.clone(), checked.clone(), error.clone(), draft.clone(), kept.clone());
        let editing_now = editing != Editing::New;
        let kind_of = {
            let known = known.clone();
            move |id: &str| known.iter().find(|i| i.id == id).map(|i| i.kind)
        };
        let save = {
            let (name, query, filter, by_filter, chosen, error, kind_of) = (name.clone(), query.clone(), filter.clone(), by_filter.clone(), chosen.clone(), error.clone(), kind_of.clone());
            move |window: &mut Window, cx: &mut App| {
                let integration = chosen.borrow().clone();
                let followed = if by_filter.get() { kind_of(&integration).and_then(|kind| filter_in(kind, &filter.read(cx).value())) } else { None };
                let list = TicketList {
                    name: name.read(cx).value().trim().to_string(),
                    query: if by_filter.get() { String::new() } else { query.read(cx).value().trim().to_string() },
                    filter: followed.clone().unwrap_or_default(),
                    integration,
                };
                let missing = match () {
                    _ if list.name.is_empty() => Some("A name is needed: the head of its group in the sidebar."),
                    _ if list.integration.is_empty() => Some("An integration to ask is needed: add a Jira below, with a token."),
                    _ if by_filter.get() && followed.is_none() => Some("A filter is needed: one of your starred, or a link to it."),
                    _ if !by_filter.get() && list.query.is_empty() => Some("A query is needed."),
                    _ => None,
                };
                if missing.is_some() {
                    *error.borrow_mut() = missing;
                    window.refresh();
                    return;
                }
                let mut settings = draft.borrow_mut();
                match editing {
                    Editing::At(ix) if ix < settings.ticket_lists.len() => settings.ticket_lists[ix] = list,
                    _ => settings.ticket_lists.push(list),
                }
                drop(settings);
                window.close_dialog(cx);
                window.refresh();
                if let Some(kept) = &kept {
                    kept(window, cx);
                }
            }
        };
        let check = {
            let (query, filter, by_filter, chosen, checked, known) = (query.clone(), filter.clone(), by_filter.clone(), chosen.clone(), checked.clone(), known.clone());
            move |window: &mut Window, cx: &mut App| {
                let Some(integration) = known.iter().find(|i| *i.id == *chosen.borrow()).cloned() else { return };
                let (text, followed) = if by_filter.get() {
                    (String::new(), filter_in(integration.kind, &filter.read(cx).value()).unwrap_or_default())
                } else {
                    (query.read(cx).value().trim().to_string(), String::new())
                };
                if text.is_empty() && followed.is_empty() {
                    return;
                }
                *checked.borrow_mut() = Some(Checked::Asking);
                window.refresh();
                let found = crate::integrations::secret_store::with_token(&integration, cx, move |i, token| crate::integrations::search::list(i, &text, &followed, token, crate::integrations::search::MOST));
                let (checked, handle) = (checked.clone(), window.window_handle());
                cx.spawn(async move |cx| {
                    let found = found.await;
                    *checked.borrow_mut() = Some(match found {
                        Ok(found) => Checked::Found(found.tickets.len(), found.more),
                        Err(e) => Checked::Failed(e.to_string()),
                    });
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                })
                .detach();
            }
        };
        let mut integrations = h_flex().flex_wrap().gap_1();
        for (n, i) in known.iter().enumerate() {
            let (chosen_now, id, by_filter, read_starred) = (chosen.clone(), i.id.clone(), by_filter.clone(), read_starred.clone());
            let label = if i.connected { i.name.clone() } else { format!("{} · no token", i.name) };
            integrations = integrations.child(Button::new(("ticket-list-integration", n)).xsmall().outline().selected(*chosen.borrow() == i.id).label(label).on_click(move |_, window, cx| {
                *chosen_now.borrow_mut() = id.clone();
                if by_filter.get() {
                    read_starred(&id, window, cx);
                }
                window.refresh();
            }));
        }
        let filters_here = known.iter().find(|i| *i.id == *chosen.borrow()).is_some_and(|i| i.kind.saved_filters());
        let source = |n: &'static str, label: &'static str, filtered: bool| {
            let (by_filter, read_starred, chosen) = (by_filter.clone(), read_starred.clone(), chosen.clone());
            Button::new(n).xsmall().outline().selected(by_filter.get() == filtered).disabled(filtered && !filters_here).label(label).on_click(move |_, window, cx| {
                by_filter.set(filtered);
                if filtered {
                    read_starred(&chosen.borrow(), window, cx);
                }
                window.refresh();
            })
        };
        let sources = h_flex().gap_1().child(source("ticket-list-by-query", "Query", false)).child(source("ticket-list-by-filter", "Saved filter", true));
        // The starred filters: one clicked is followed, named after it when the list has no name yet.
        let now_followed = kind_of(&chosen.borrow()).and_then(|kind| filter_in(kind, &filter.read(cx).value()));
        let mut favourites = h_flex().flex_wrap().gap_1();
        match starred.borrow().clone() {
            Some(Starred::Read(at, Ok(found))) if at == *chosen.borrow() => {
                if found.is_empty() {
                    favourites = favourites.child(div().text_xs().text_color(muted).child("None starred: star a filter in the tracker, or give its link below."));
                }
                for (n, f) in found.into_iter().enumerate() {
                    let (filter, name) = (filter.clone(), name.clone());
                    let on = now_followed.as_deref() == Some(f.id.as_str());
                    favourites = favourites.child(Button::new(("ticket-list-starred", n)).xsmall().outline().selected(on).label(f.name.clone()).tooltip(state::list_asks(&f.query, "")).on_click(move |_, window, cx| {
                        filter.update(cx, |i, cx| i.set_value(f.id.clone(), window, cx));
                        if name.read(cx).value().trim().is_empty() {
                            name.update(cx, |i, cx| i.set_value(f.name.clone(), window, cx));
                        }
                        window.refresh();
                    }));
                }
            }
            Some(Starred::Read(at, Err(why))) if at == *chosen.borrow() => favourites = favourites.child(div().text_xs().text_color(signals.bad).child(why)),
            _ => favourites = favourites.child(div().text_xs().text_color(muted).child("Reading your starred filters…")),
        }
        if known.is_empty() {
            integrations = integrations.child(div().text_xs().text_color(signals.bad).child("No Jira is set up: add one in Integrations, below, with a token."));
        }
        let told = match checked.borrow().clone() {
            None => None,
            Some(Checked::Asking) => Some(("Asking…".to_string(), muted)),
            Some(Checked::Found(0, _)) => Some(("Finds no tickets now.".to_string(), muted)),
            Some(Checked::Found(n, more)) => Some((format!("Finds {n}{} ticket{}.", if more { "+" } else { "" }, if n == 1 && !more { "" } else { "s" }), signals.good)),
            Some(Checked::Failed(why)) => Some((why, signals.bad)),
        };
        let label = |text: &'static str| div().w(px(90.)).flex_none().text_sm().child(text);
        let (save_ok, save_btn) = { let save = Rc::new(save); (save.clone(), save) };
        dialog
            .title(if editing_now { "Ticket list" } else { "Add a ticket list" })
            .w(px(620.))
            // What was typed stays till Cancel or Save: a click beside it, to look something up, does not close it.
            .overlay_closable(false)
            .on_ok(move |_, window, cx| {
                save_ok(window, cx);
                false
            })
            .child(
                v_flex()
                    .gap_2()
                    .child(h_flex().gap_3().child(label("Name")).child(div().id("ticket-list-name").test_support().flex_1().child(Input::new(&name))))
                    .child(h_flex().gap_3().items_start().child(label("Integration")).child(div().flex_1().child(integrations)))
                    .child(h_flex().gap_3().items_center().child(label("Source")).child(sources))
                    .when(!by_filter.get(), |form| form.child(h_flex().gap_3().items_start().child(label("Query")).child(div().id("ticket-list-query").test_support().flex_1().child(Textarea::new(&query)))))
                    .when(by_filter.get(), |form| {
                        form.child(
                            h_flex()
                                .gap_3()
                                .items_start()
                                .child(label("Filter"))
                                .child(v_flex().flex_1().gap_2().child(div().id("ticket-list-starred").test_support().child(favourites)).child(div().id("ticket-list-filter").test_support().child(Input::new(&filter)))),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().w(px(90.)).flex_none())
                            .child(Button::new("ticket-list-check").xsmall().outline().label("Check").on_click(move |_, window, cx| check(window, cx)))
                            .when_some(told, |row, (text, color)| row.child(div().id("ticket-list-checked").test_support().flex_1().min_w_0().text_xs().text_color(color).child(text))),
                    )
                    .when_some(*error.borrow(), |form, e| form.child(div().text_xs().text_color(signals.bad).child(e)))
                    .child(div().text_xs().text_color(muted).child(if by_filter.get() {
                        "Follows the filter: changed in the tracker, it changes here, its order too. Whoever you share it with needs to be let see it there. The first 100 tickets are shown."
                    } else {
                        "Jira's JQL, as its search takes it: bounded (who or what it is about), with its ORDER BY for the order in the sidebar. The first 100 tickets are shown."
                    })),
            )
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1())
                    .child(Button::new("ticket-list-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("ticket-list-save").primary().label(if editing_now { "Keep" } else { "Add" }).on_click(move |_, window, cx| save_btn(window, cx))),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::{Layers, choices, state};

    #[test]
    fn a_query_is_shown_on_one_line() {
        assert_eq!(state::list_asks("assignee = currentUser()\n  AND status = \"In review\"\n", ""), "assignee = currentUser() AND status = \"In review\"");
        assert_eq!(state::list_asks("ignored", "10042"), "filter 10042", "a saved filter, by its id");
    }

    #[test]
    fn the_integrations_a_list_may_ask() {
        let entry = |id: &str, kind: &str| crate::layers::Entry { id: id.into(), kind: Some(kind.into()), url: Some(format!("https://{id}.example.com")), keys: Some(vec!["DEV".into()]), ..Default::default() };
        let settings = state::Settings { integrations: vec![entry("acme", "jira"), entry("gl", "gitlab")], ..Default::default() };
        let team = crate::layers::Overrides { integrations: vec![entry("corp", "jira"), entry("acme", "jira")], ..Default::default() };
        let project = |name: &str, team: crate::layers::Overrides, chats: bool| crate::layers_ui::ProjectDraft { path: name.into(), name: name.into(), space: None, settings: Default::default(), team, chats };
        let layers = Layers { spaces: Vec::new(), projects: vec![project("app", team.clone(), false), project("chats", team, true)] };
        assert_eq!(choices(&settings, &layers).iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["acme", "corp"], "Jira's, of Settings and a team's file, each once");
    }
}
