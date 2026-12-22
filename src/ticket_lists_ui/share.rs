//! Ticket lists shared as text: those chosen exported to the clipboard to send (one at once from its menu), taken from the clipboard
//! or pasted. Each says its tracker by its kind and address, so it goes to the integration of yours at that address
//! (its id is yours alone); nothing is added until you say so.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    notification::Notification,
    v_flex,
};
use gpui_kit::{TestSupportExt as _, prelude::FluentBuilder as _, *};
use serde::{Deserialize, Serialize};

use crate::integrations::{Integration, Kind};
use crate::state::TicketList;

/// A list as it is sent: its tracker by kind and address, not by an id of yours.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Shared {
    pub name: String,
    /// The tracker's kind, as the settings say it: `jira`.
    pub tracker: String,
    pub url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub query: String,
    /// A saved filter of the tracker's, by its id: followed, not copied.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub filter: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Sheet {
    list: Vec<Shared>,
}

const HEAD: &str = "# Ticket lists of ideae: Tickets' ⋯ → Import lists… takes them.\n";

/// The text that carries `lists`; those of an integration not set up are left out.
pub fn text_of(lists: &[TicketList], known: &[Integration]) -> String {
    let list = lists
        .iter()
        .filter_map(|l| {
            let tracker = known.iter().find(|i| i.id == l.integration)?;
            let query = if l.filter.is_empty() { l.query.trim().to_string() } else { String::new() };
            Some(Shared { name: l.name.clone(), tracker: tracker.kind.word().into(), url: tracker.base.clone(), query, filter: l.filter.clone() })
        })
        .collect();
    format!("{HEAD}\n{}", toml::to_string_pretty(&Sheet { list }).unwrap_or_default())
}

/// The lists in `text`, as a chat shows it too (in a block of code); those that say too little are left out.
pub fn read(text: &str) -> Vec<Shared> {
    let text = text.lines().filter(|l| !l.trim_start().starts_with("```")).collect::<Vec<_>>().join("\n");
    let Ok(sheet) = toml::from_str::<Sheet>(&text) else { return Vec::new() };
    sheet.list.into_iter().filter(|l| !l.name.trim().is_empty() && Kind::parse(&l.tracker).is_some() && !l.url.trim().is_empty() && (!l.query.trim().is_empty() || !l.filter.trim().is_empty())).collect()
}

/// Your integration of a list's tracker: the one at its address, one with a token first.
pub fn tracker_of<'a>(kind: &str, url: &str, known: &'a [Integration]) -> Option<&'a Integration> {
    let (kind, base) = (Kind::parse(kind)?, crate::integrations::normal_base(url)?);
    let same = |i: &&Integration| i.kind == kind && i.base.eq_ignore_ascii_case(&base);
    known.iter().filter(same).find(|i| i.connected).or_else(|| known.iter().find(same))
}

/// What becomes of a list taken in.
#[derive(Clone, Debug, PartialEq)]
pub enum Fate {
    Added(TicketList),
    /// Its name was taken: under another.
    Renamed(TicketList),
    /// One of yours asks the same of the same tracker: that one, by its name.
    Have(String),
    /// No integration of yours is at its address.
    NoTracker,
}

/// What becomes of each of `shared` beside `have`: one asking the same is not added twice, a name taken gets a number.
pub fn fates(shared: &[Shared], have: &[TicketList], known: &[Integration]) -> Vec<Fate> {
    let base_of = |id: &str| known.iter().find(|i| i.id == id).map(|i| (i.kind, i.base.to_lowercase()));
    let mut lists: Vec<TicketList> = have.to_vec();
    shared
        .iter()
        .map(|s| {
            let Some(tracker) = tracker_of(&s.tracker, &s.url, known) else { return Fate::NoTracker };
            let mut list = TicketList { name: s.name.trim().to_string(), integration: tracker.id.clone(), query: s.query.trim().to_string(), filter: s.filter.trim().to_string() };
            let at = Some((tracker.kind, tracker.base.to_lowercase()));
            if let Some(same) = lists.iter().find(|l| base_of(&l.integration) == at && l.asks() == list.asks()) {
                return Fate::Have(same.name.clone());
            }
            let taken = |name: &str| lists.iter().any(|l| l.name.eq_ignore_ascii_case(name));
            let renamed = taken(&list.name);
            if renamed {
                let name = (2..).map(|n| format!("{} ({n})", list.name)).find(|n| !taken(n)).unwrap_or_default();
                list.name = name;
            }
            lists.push(list.clone());
            if renamed { Fate::Renamed(list) } else { Fate::Added(list) }
        })
        .collect()
}

fn exported(lists: &[TicketList], known: &[Integration], window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text_of(lists, known)));
    let what = if lists.len() == 1 { format!("\"{}\" exported to the clipboard", lists[0].name) } else { format!("{} lists exported to the clipboard", lists.len()) };
    window.push_notification(Notification::info(format!("{what}: send it; Import lists… in Tickets' ⋯ takes it.")), cx);
}

/// One list exported at once, from its menu.
pub fn export_one(list: TicketList, known: &[Integration], window: &mut Window, cx: &mut App) {
    if !known.iter().any(|i| i.id == list.integration) {
        window.push_notification(Notification::error(format!("Its integration, {}, is not set up: nothing to send.", list.integration)), cx);
        return;
    }
    exported(&[list], known, window, cx);
}

/// Export lists…: all chosen at first, those of an integration not set up apart.
pub fn export_dialog(lists: Vec<TicketList>, known: Vec<Integration>, window: &mut Window, cx: &mut App) {
    let chosen = Rc::new(RefCell::new(lists.iter().map(|l| known.iter().any(|i| i.id == l.integration)).collect::<Vec<bool>>()));
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let mut rows = v_flex().gap_2();
        for (n, l) in lists.iter().enumerate() {
            let tracker = known.iter().find(|i| i.id == l.integration);
            let flag = chosen.clone();
            let about = tracker.map_or_else(|| format!("{}: not set up, not sent", l.integration), |i| format!("{} · {}", i.name, l.asks()));
            rows = rows.child(
                v_flex()
                    .child(Checkbox::new(("ticket-share", n)).label(l.name.clone()).disabled(tracker.is_none()).checked(chosen.borrow()[n]).on_click(move |on, window, _| {
                        flag.borrow_mut()[n] = *on;
                        window.refresh();
                    }))
                    .child(div().pl(px(24.)).text_xs().text_color(muted).truncate().child(about)),
            );
        }
        let picked: Vec<TicketList> = lists.iter().zip(chosen.borrow().iter()).filter(|(_, on)| **on).map(|(l, _)| l.clone()).collect();
        let count = picked.len();
        let known = known.clone();
        dialog
            .title("Export ticket lists")
            .w(px(560.))
            .child(v_flex().gap_3().child(div().text_sm().text_color(muted).child("Their names, trackers by address and queries or filters, as text to the clipboard to send. Your tokens stay here; a list's own query with your name in it finds your tickets for them too.")).child(rows))
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1())
                    .child(Button::new("ticket-share-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("ticket-share-export").primary().disabled(count == 0).label(if count == 1 { "Export 1 list".to_string() } else { format!("Export {count} lists") }).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        exported(&picked, &known, window, cx);
                    })),
            )
    });
}

/// What Import does with the lists it adds.
pub type Add = Rc<dyn Fn(Vec<TicketList>, &mut Window, &mut App)>;

/// Import lists…: those of the clipboard's text; without any there, a field to paste it in. Each to your tracker at
/// its address; chosen, added with Add.
pub fn import_dialog(have: Vec<TicketList>, known: Vec<Integration>, add: Add, window: &mut Window, cx: &mut App) {
    let clipboard = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    let from_clipboard = read(&clipboard);
    let pasting = from_clipboard.is_empty();
    // The lists read and what becomes of each: worked out as the text changes, not as it is drawn.
    let judged = {
        let (have, known) = (have.clone(), known.clone());
        move |shared: Vec<Shared>| {
            let fates = fates(&shared, &have, &known);
            (shared, fates)
        }
    };
    let found = Rc::new(RefCell::new(judged(from_clipboard)));
    let area = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 10).placeholder("Paste the lists' text here: as Export lists… gave it"));
    let read_into = found.clone();
    cx.subscribe(&area, move |area, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            *read_into.borrow_mut() = judged(read(&area.read(cx).value()));
        }
    })
    .detach();
    let skipped: Rc<RefCell<Vec<usize>>> = Rc::default();
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let signals = crate::theme::signals(cx);
        let found = found.borrow();
        let (shared, fates) = &*found;
        let mut rows = v_flex().gap_2();
        for (n, (s, fate)) in shared.iter().zip(fates).enumerate() {
            let takes = matches!(fate, Fate::Added(_) | Fate::Renamed(_));
            let flag = skipped.clone();
            let tracker = tracker_of(&s.tracker, &s.url, &known).map_or_else(|| format!("{} {}", Kind::parse(&s.tracker).map_or("", |k| k.label()), crate::integrations::host_of(&s.url)), |i| i.name.clone());
            let (note, color) = match fate {
                Fate::Added(_) => (None, muted),
                Fate::Renamed(l) => (Some(format!("As \"{}\": the name is yours already.", l.name)), muted),
                Fate::Have(name) => (Some(format!("Yours already: \"{name}\".")), muted),
                Fate::NoTracker => (Some(format!("No {tracker} is set up here: add it in Settings → Integrations, then import again.")), signals.bad),
            };
            rows = rows.child(
                v_flex()
                    .id(SharedString::from(format!("ticket-import-row-{n}")))
                    .test_support()
                    .child(Checkbox::new(("ticket-import", n)).label(s.name.clone()).disabled(!takes).checked(takes && !skipped.borrow().contains(&n)).on_click(move |on, window, _| {
                        let mut skipped = flag.borrow_mut();
                        skipped.retain(|&k| k != n);
                        if !*on {
                            skipped.push(n);
                        }
                        window.refresh();
                    }))
                    .child(div().pl(px(24.)).text_xs().text_color(muted).truncate().child(format!("{tracker} · {}", crate::state::list_asks(&s.query, &s.filter))))
                    .when_some(note, |row, note| row.child(div().pl(px(24.)).text_xs().text_color(color).child(note))),
            );
        }
        let taken: Vec<TicketList> = fates
            .iter()
            .enumerate()
            .filter(|(n, _)| !skipped.borrow().contains(n))
            .filter_map(|(_, fate)| match fate {
                Fate::Added(l) | Fate::Renamed(l) => Some(l.clone()),
                _ => None,
            })
            .collect();
        let count = taken.len();
        let add = add.clone();
        let said = match () {
            _ if !pasting => "From the clipboard. Each goes to your integration at its tracker's address; your tokens read it.",
            _ if shared.is_empty() => "The clipboard holds no lists: paste their text.",
            _ => "Each goes to your integration at its tracker's address; your tokens read it.",
        };
        dialog
            .title("Import ticket lists")
            .w(px(560.))
            .overlay_closable(false)
            .child(
                v_flex()
                    .gap_3()
                    .child(div().text_sm().text_color(muted).child(said))
                    .when(pasting, |form| form.child(div().id("ticket-import-text").test_support().child(Textarea::new(&area))))
                    .child(rows),
            )
            .footer(
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1())
                    .child(Button::new("ticket-import-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("ticket-import-add").primary().disabled(count == 0).label(if count == 1 { "Add 1 list".to_string() } else { format!("Add {count} lists") }).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        add(taken.clone(), window, cx);
                    })),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::{Fate, Integration, Kind, Shared, TicketList, fates, read, text_of, tracker_of};

    fn jira(id: &str, base: &str, connected: bool) -> Integration {
        Integration { id: id.into(), kind: Kind::Jira, name: format!("Jira {id}"), base: base.into(), keys: vec!["DEV".into()], from: crate::layers::Layer::Global, account: String::new(), connected, agent_read: false }
    }

    fn list(name: &str, integration: &str, query: &str, filter: &str) -> TicketList {
        TicketList { name: name.into(), integration: integration.into(), query: query.into(), filter: filter.into() }
    }

    #[test]
    fn lists_go_as_text_and_come_back() {
        let mine = [jira("work", "https://acme.atlassian.net", true)];
        let lists = [
            list("Review", "work", "status = Review\nAND assignee = currentUser()\nORDER BY Rank", ""),
            list("Ревью «команды»", "work", "", "10042"),
            list("Gone", "elsewhere", "project = X", ""),
        ];
        let text = text_of(&lists, &mine);
        assert!(text.starts_with("# Ticket lists of ideae"), "{text}");
        assert!(!text.contains("work") && !text.contains("elsewhere"), "no ids of yours: {text}");
        let back = read(&format!("```toml\n{text}\n```"));
        assert_eq!(back.len(), 2, "the one not set up left out; a chat's fences read past: {text}");
        assert_eq!((back[0].tracker.as_str(), back[0].url.as_str(), back[0].query.as_str()), ("jira", "https://acme.atlassian.net", "status = Review\nAND assignee = currentUser()\nORDER BY Rank"));
        assert_eq!((back[1].name.as_str(), back[1].filter.as_str(), back[1].query.as_str()), ("Ревью «команды»", "10042", ""));
        assert_eq!(read("Not lists at all"), Vec::new());
        assert_eq!(read("[[list]]\nname = \"No tracker\"\nquery = \"x\""), Vec::new(), "one that says too little");
    }

    #[test]
    fn a_list_goes_to_the_tracker_at_its_address() {
        let theirs = [jira("team", "https://acme.atlassian.net", false), jira("own", "https://ACME.atlassian.net", true), jira("other", "https://corp.example.com/jira", true)];
        assert_eq!(tracker_of("jira", "https://acme.atlassian.net/", &theirs).map(|i| i.id.as_str()), Some("own"), "its address, one with a token first");
        assert_eq!(tracker_of("jira", "https://corp.example.com/jira", &theirs).map(|i| i.id.as_str()), Some("other"));
        assert_eq!(tracker_of("youtrack", "https://acme.atlassian.net", &theirs), None, "another kind");
        assert_eq!(tracker_of("jira", "https://nowhere.example.com", &theirs), None);
    }

    #[test]
    fn what_becomes_of_lists_taken_in() {
        let known = [jira("own", "https://acme.atlassian.net", true), jira("team", "https://acme.atlassian.net", true)];
        let have = [list("Review", "team", "status = Review\nORDER BY Rank", ""), list("Mine", "own", "assignee = currentUser()", "")];
        let shared = |name: &str, url: &str, query: &str, filter: &str| Shared { name: name.into(), tracker: "jira".into(), url: url.into(), query: query.into(), filter: filter.into() };
        let fates = fates(
            &[
                shared("Their review", "https://acme.atlassian.net", "status = Review ORDER BY Rank", ""),
                shared("Mine", "https://acme.atlassian.net", "", "10042"),
                shared("Mine", "https://acme.atlassian.net", "", "10043"),
                shared("Board", "https://acme.atlassian.net", "", "10042"),
                shared("Ops", "https://ops.example.com", "project = OPS", ""),
            ],
            &have,
            &known,
        );
        assert_eq!(fates[0], Fate::Have("Review".into()), "the same query of the same tracker, though another integration of it and its lines");
        assert_eq!(fates[1], Fate::Renamed(list("Mine (2)", "own", "", "10042")));
        assert_eq!(fates[2], Fate::Renamed(list("Mine (3)", "own", "", "10043")), "past the ones taken in before it");
        assert_eq!(fates[3], Fate::Have("Mine (2)".into()), "twice in the text: once");
        assert_eq!(fates[4], Fate::NoTracker);
    }
}
