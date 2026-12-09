//! A chat's line over its tabs, in place of a branch's: what it is, and
//! the way into a project (workspace/chats.rs).

use super::*;

impl TaskView {
    pub(super) fn render_chat_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = crate::style::look();
        let row = h_flex()
            .id("chat-bar")
            .gap_2()
            .px_3()
            .py_1()
            .text_xs()
            .overflow_hidden()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(look.plates, |bar| bar.h(px(36.)).py_0().px(px(8.)).bg(crate::theme::air_head(cx)).border_1().border_color(crate::theme::air_frame(cx)).rounded(px(5.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child("A chat of no project: its files are in a folder of its own. Taken into a project, its agent goes on with the whole conversation there."),
            )
            .child(
                Button::new("chat-to-project")
                    .xsmall()
                    .primary()
                    .label("To a project…")
                    .tooltip("Go on in a project: in a new task of its own, or as a question beside the project's agent in its main checkout")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(TaskEvent::ToProject);
                    })),
            );
        match look.plates {
            true => {
                let (left, right) = self.region_insets();
                div().bg(crate::theme::air_ground(cx)).pl(left).pr(right).pt(super::panes::edge()).child(row).into_any_element()
            }
            false => row.into_any_element(),
        }
    }
}
