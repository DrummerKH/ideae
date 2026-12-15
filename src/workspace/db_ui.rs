//! An agent's tools for the user's databases (`databases`, `run_sql` of
//! ideae's MCP server): the connections open to agents, and a query checked
//! and handed to its task, which puts it to the user (`task/db_ask.rs`); the
//! user told when the task is not before them.

use super::*;
use crate::db::for_agents;
use crate::mcp::{Answer, Request};
use crate::task::{DbAsk, TaskView};

impl Workspace {
    pub(super) fn on_db(&mut self, request: Request, answer: async_channel::Sender<Answer>, view: Entity<TaskView>, window: &mut Window, cx: &mut Context<Self>) {
        if request.tool == "databases" {
            let _ = answer.try_send(match for_agents::listed() {
                Ok(text) => Answer::ok(text),
                Err(e) => Answer::error(e),
            });
            return;
        }
        let (targets, sql) = match for_agents::checked(&request.args) {
            Ok(checked) => checked,
            Err(e) => {
                let _ = answer.try_send(Answer::error(e));
                return;
            }
        };
        let shown_name = match targets.as_slice() {
            [one] => one.label(),
            many => format!("{} tenants", many.len()),
        };
        let in_view = self.active.as_deref() == Some(request.root.as_path());
        if let Err(ask) = view.update(cx, |t, cx| t.ask_db(DbAsk::new(targets, sql, answer, request.agent.as_deref()), in_view, window, cx)) {
            ask.refuse("Another query of this task waits for the user: ask again once it is answered.");
            return;
        }
        let by = self.find(&request.root).map(|(pi, ti)| self.task_title(pi, ti, cx)).unwrap_or_default();
        // Its agent's tab in sight, the question is there to see.
        let in_sight = view.read(cx).db_ask_in_sight();
        self.tell_waiting(&request.root, "A query to run", format!("The agent of {by} asks to run a query on {shown_name}. It waits in Needs you."), in_sight, window, cx);
    }
}
