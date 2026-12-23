//! ideae's own agent: no program of its own, a thread of the host
//! ([`crate::acp::host`]) that asks a model's API directly. It speaks ACP
//! with the host over a channel, as any agent does over its pipes, so the
//! chat, its journal, who answers its questions, the checkpoints and the
//! daemon are the same for it.
//!
//! `http` one request streamed, stopped, its failure in words; `api` the
//! three forms of request (chat completions, Anthropic's messages, OpenAI's
//! responses) from one kind of message; `providers` who is asked and how
//! each differs; `catalogue` what a model holds and costs; `history` the
//! conversation, only ever added to; `tools` reading, editing, a shell;
//! `prompt` what it is told first; `agent` the loop; `ask` one question
//! with no conversation (a commit message).

pub mod agent;
pub mod api;
pub mod ask;
pub mod catalogue;
pub mod history;
pub mod http;
mod prompt;
pub mod providers;
mod tools;

#[cfg(test)]
pub(crate) mod fake;

use serde::{Deserialize, Serialize};

/// Whom it asks: one connection, a profile's.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Connection {
    /// A provider's id ([`providers::all`]); `custom`: an address of your own.
    pub provider: String,
    /// The address asked instead of the provider's; empty: the provider's.
    pub base: String,
    /// How an address of your own is asked.
    pub wire: Option<api::Wire>,
    /// The key, or a command that prints it (`$(op read …)`); empty: none.
    pub key: String,
    pub model: String,
    /// How hard it thinks, in the model's own words; empty: as it does by itself.
    pub effort: String,
}

impl Connection {
    /// Whose models it has: another's are not known there by the same names.
    pub fn whom(&self) -> String {
        format!("{} {}", self.provider, self.base.trim_end_matches('/')).trim().to_string()
    }

    /// The key itself: a command given for it is run. Not for the UI thread.
    pub fn with_key(mut self) -> Result<Connection, String> {
        if crate::env::command_value(&self.key).is_some() {
            let made = crate::env::run_made(vec![(String::new(), std::mem::take(&mut self.key))]);
            self.key = made.into_iter().next().map(|(_, key)| key).ok_or("the command that prints its key failed, or printed nothing")?;
        }
        self.key = self.key.trim().to_string();
        Ok(self)
    }
}
