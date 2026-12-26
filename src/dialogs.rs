//! A question asked before an action: its title, what follows from it, the
//! action's button, and whether what it does cannot be undone.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::*;

/// Whether the action takes something away for good (deleted, dropped,
/// overwritten): its button is drawn as a danger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Danger {
    No,
    GoneForGood,
}

#[derive(Clone)]
pub struct Ask {
    title: SharedString,
    told: Option<SharedString>,
    ok: SharedString,
    cancel: Option<SharedString>,
    danger: Danger,
}

impl Ask {
    pub fn new(title: impl Into<SharedString>, ok: impl Into<SharedString>, danger: Danger) -> Ask {
        Ask { title: title.into(), told: None, ok: ok.into(), cancel: None, danger }
    }

    /// What follows from it, under the title.
    pub fn told(mut self, text: impl Into<SharedString>) -> Ask {
        self.told = Some(text.into());
        self
    }

    /// The other button's words, when not Cancel.
    pub fn cancel(mut self, text: impl Into<SharedString>) -> Ask {
        self.cancel = Some(text.into());
        self
    }

    fn shown(&self, dialog: AlertDialog) -> AlertDialog {
        let mut dialog = dialog.confirm().title(self.title.clone()).ok_text(self.ok.clone());
        if let Some(told) = &self.told {
            dialog = dialog.description(told.clone());
        }
        if let Some(cancel) = &self.cancel {
            dialog = dialog.cancel_text(cancel.clone());
        }
        if self.danger == Danger::GoneForGood {
            dialog = dialog.ok_variant(ButtonVariant::Danger);
        }
        dialog
    }
}

/// Asks `ask`; its button runs `then`, whoever asked.
pub fn ask(window: &mut Window, cx: &mut App, ask: Ask, then: impl Fn(&mut Window, &mut App) + 'static) {
    let then = Rc::new(then);
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let then = then.clone();
        ask.shown(dialog).on_ok(move |_, window, cx| {
            then(window, cx);
            true
        })
    });
}

/// Asks `ask`; its button runs `then` on `owner`, if it is still there.
pub fn confirm<T: 'static>(window: &mut Window, cx: &mut App, owner: WeakEntity<T>, ask: Ask, then: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static) {
    confirm_or(window, cx, owner, ask, then, |_, _, _| {});
}

/// The same, `otherwise` run on the other button (not on a close).
pub fn confirm_or<T: 'static>(
    window: &mut Window,
    cx: &mut App,
    owner: WeakEntity<T>,
    ask: Ask,
    then: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    otherwise: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) {
    let (then, otherwise) = (Rc::new(then), Rc::new(otherwise));
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let dialog = ask.shown(dialog);
        let (owner, then) = (owner.clone(), then.clone());
        let (other, otherwise) = (owner.clone(), otherwise.clone());
        dialog
            .on_ok(move |_, window, cx| {
                let _ = owner.update(cx, |t, cx| then(t, window, cx));
                true
            })
            .on_cancel(move |_, window, cx| {
                let _ = other.update(cx, |t, cx| otherwise(t, window, cx));
                true
            })
    });
}
