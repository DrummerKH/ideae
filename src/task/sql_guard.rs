//! Production connections in the UI: the question asked before anything
//! writes to one, and locking again on time (`db::guard`).

use super::*;
use crate::db::{config, guard};
use gpui_kit::component::menu::PopupMenuItem;

pub type Then = Rc<dyn Fn(&mut Window, &mut App)>;

/// What is to be written, and where.
#[derive(Clone, Default)]
pub struct Write {
    /// What is unlocked for it: a connection, or `guard::HTTP`.
    pub to: String,
    /// The statements that write, as they will run.
    pub statements: Vec<String>,
    /// What it does, where that is no statement: "Import a CSV file into orders".
    pub about: Option<SharedString>,
    /// Told in red: that it changes every row.
    pub warning: Option<SharedString>,
    /// Run when the answer is no.
    pub otherwise: Option<Then>,
}

impl Write {
    pub fn to(id: &str) -> Self {
        Write { to: id.to_string(), ..Default::default() }
    }

    pub fn about(id: &str, about: impl Into<SharedString>) -> Self {
        Write { about: Some(about.into()), ..Write::to(id) }
    }
}

const SHOWN: usize = 20;

/// Runs `then` once this production connection is unlocked: at once, or after
/// being asked. Enter does not answer: it takes the pointer on the button.
pub fn production_gate(write: Write, then: Then, window: &mut Window, cx: &mut App) {
    // Never at once, from inside whatever asked: it may be in the middle of an update.
    if guard::is_open(&write.to) {
        let handle = window.window_handle();
        return cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| then(window, cx));
        });
    }
    let name: SharedString = if write.to == guard::HTTP { "production".into() } else { config::find(&write.to).map_or_else(|| "production".into(), |c| c.name.into()) };
    // Unlocked by itself, with nothing to run.
    let alone = write.statements.is_empty() && write.about.is_none();
    window.open_dialog(cx, move |dialog, _, cx| {
        let (muted, bad, mono) = (cx.theme().muted_foreground, crate::theme::signals(cx).bad, cx.theme().mono_font_family.clone());
        let (then, write, id, name) = (then.clone(), write.clone(), write.to.clone(), name.clone());
        let declined = write.otherwise.clone();
        let more = write.statements.len().saturating_sub(SHOWN);
        dialog
            .title(if alone { format!("Unlock {name}?") } else { format!("Run on {name}?") })
            .w(px(600.))
            .on_cancel({
                let otherwise = write.otherwise.clone();
                move |_, window, cx| {
                    if let Some(otherwise) = &otherwise {
                        otherwise(window, cx);
                    }
                    true
                }
            })
            .content(move |content, _, _| {
                content.child(
                    v_flex()
                        .gap_2()
                        .children(write.about.clone().map(|about| div().text_sm().child(about)))
                        .when(!write.statements.is_empty(), |this| {
                            this.child(
                                v_flex()
                                    .id("prod-statements")
                                    .test_support()
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .gap_1()
                                    .text_sm()
                                    .font_family(mono.clone())
                                    .children(write.statements.iter().take(SHOWN).map(|s| div().child(ideae_core::text::ellipsized(s, 2000).to_string())))
                                    .when(more > 0, |list| list.child(div().text_color(muted).child(format!("and {more} more")))),
                            )
                        })
                        .children(write.warning.clone().map(|warning| div().text_sm().text_color(bad).child(warning)))
                        .child(div().text_xs().text_color(muted).child(format!("{name} is production. It then takes changes without asking {}; other production connections stay locked.", guard::lasts()))),
                )
            })
            .footer(h_flex().justify_end().gap_2().child(Button::new("prod-unlock-cancel").primary().label("Cancel").on_click(move |_, window, cx| {
                window.close_dialog(cx);
                if let Some(declined) = &declined {
                    declined(window, cx);
                }
            })).child(
                Button::new("prod-unlock").danger().label(if alone { "Unlock" } else { "Run" }).on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    guard::unlock(&id);
                    relock_later(cx);
                    cx.refresh_windows();
                    // After the question is gone: what runs may ask its own.
                    let (then, handle) = (then.clone(), window.window_handle());
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| then(window, cx));
                    });
                }),
            ))
    });
}

/// When the unlocked time is up, every window shows production locked. The
/// timer stands still while the machine sleeps: it looks again often, and
/// `guard` asks the wall clock.
fn relock_later(cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(left) = guard::left() {
            cx.background_executor().timer(left.min(std::time::Duration::from_secs(20)) + std::time::Duration::from_millis(200)).await;
        }
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// One connection's lock, clicked: locked at once, or unlocked after the question.
pub fn toggle_lock(id: &str, window: &mut Window, cx: &mut App) {
    if guard::is_open(id) {
        guard::lock(id);
        cx.refresh_windows();
    } else {
        production_gate(Write::to(id), Rc::new(|_, _| {}), window, cx);
    }
}

/// The title bar's word of what is unlocked: one is locked by a click, of several each by itself or all at once.
pub fn unlocked_button(cx: &App) -> Option<AnyElement> {
    let label = guard::unlocked()?;
    let button = Button::new("production-unlocked").xsmall().ghost().text_color(crate::theme::signals(cx).bad);
    let mut opened = guard::opened();
    if opened.len() < 2 {
        let id = opened.pop()?.id;
        return Some(
            button
                .label(label)
                .tooltip("It takes changes without asking until then. Click to lock it now")
                .on_click(move |_, _, cx| {
                    guard::lock(&id);
                    cx.refresh_windows();
                })
                .into_any_element(),
        );
    }
    let menu = button.label(format!("{label} ▾")).tooltip("They take changes without asking").dropdown_menu(|mut menu, _, _| {
        for one in guard::opened() {
            menu = menu.item(PopupMenuItem::new(format!("Lock {} · {}", one.name, one.until)).on_click(move |_, _, cx| {
                guard::lock(&one.id);
                cx.refresh_windows();
            }));
        }
        menu.separator().item(PopupMenuItem::new("Lock all").on_click(|_, _, cx| lock_now(cx)))
    });
    Some(menu.into_any_element())
}

/// All of production locked by hand, and the KeePass files left open with it.
pub fn lock_now(cx: &mut App) {
    guard::lock_all();
    crate::db::secret_ref::unlocked::lock_all();
    cx.refresh_windows();
}
