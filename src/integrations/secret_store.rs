//! Integrations' tokens, yours, kept by host and account (two Jiras of two
//! companies never share one; two spaces of one Jira do). In the system's
//! keyring, asked only when a token is first used or given: the keyring may
//! show a dialog of its own, which nobody expects at the start. Where there
//! is no keyring (Linux without a desktop session), sealed for this machine
//! in the app's own store, and you are told that this is weaker.
//!
//! Names differ for ideae and ideae-dev (`APP_ID`): a debug build never
//! reads the release's tokens.

use std::collections::HashMap;
use std::sync::RwLock;

use gpui_kit::{App, AppContext as _, Task};

/// Tokens read once this run, by their id: the background jobs that use
/// them ask no keyring and no window.
static READ: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// When a token was last given or taken away: a token refused before is
/// asked about again after.
static CHANGED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Whether a token was given or taken away since `at`.
pub fn changed_since(at: std::time::Instant) -> bool {
    CHANGED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|changed| changed > at)
}

fn scope(id: &str) -> String {
    format!("token:{id}")
}

/// One read already, or none yet: no keyring asked.
pub fn known(id: &str) -> Option<String> {
    READ.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|all| all.get(id).cloned()).or_else(|| crate::secrets::get(&scope(id)))
}

fn changed() {
    *CHANGED.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
}

fn remember(id: &str, token: Option<&str>) {
    let mut all = READ.write().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(HashMap::new);
    match token {
        Some(token) => all.insert(id.to_string(), token.to_string()),
        None => all.remove(id),
    };
}

/// Debug builds only: a token for every integration (tests, the headless driver).
fn stand_in() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("IDEAE_TOKEN").ok() } else { None }
}

pub(crate) static ITEM: crate::keyring::Kind = crate::keyring::Kind { kind: "integration-token", key: "account", path: "token", user: "token" };

/// The token of `id`: kept already, else from the keyring.
/// A job of `integration`'s with its token: the token from the keyring (asked now, at its first use), the job on
/// a thread of its own. None in the keyring: not signed in.
pub fn with_token<T: Send + 'static>(integration: &super::Integration, cx: &App, job: impl FnOnce(&super::Integration, &str) -> Result<T, super::IntError> + Send + 'static) -> Task<Result<T, super::IntError>> {
    let token = read(&integration.secret_id(), cx);
    let integration = integration.clone();
    cx.background_spawn(async move {
        let Some(token) = token.await else { return Err(super::IntError::NotSignedIn { hint: "its token is not in the keyring: give it again in Settings → Integrations".into() }) };
        crate::procs::on_thread(move || job(&integration, &token)).await
    })
}

pub fn read(id: &str, cx: &App) -> Task<Option<String>> {
    if let Some(token) = stand_in().or_else(|| known(id)) {
        return Task::ready(Some(token));
    }
    let found = ITEM.read(id, cx);
    let id = id.to_string();
    cx.background_executor().spawn(async move {
        let token = found.await.ok().flatten();
        remember(&id, token.as_deref());
        token
    })
}

/// Keeps a token: in the keyring, else sealed here. What it says when it
/// had to be the latter.
pub fn write(id: &str, token: &str, cx: &App) -> Task<Option<String>> {
    remember(id, Some(token));
    changed();
    if stand_in().is_some() {
        return Task::ready(None);
    }
    let kept = ITEM.write(id, &format!("{}: {id}", crate::state::APP_ID), token, cx);
    let (id, token) = (id.to_string(), token.to_string());
    cx.background_executor().spawn(async move {
        match kept.await {
            Ok(()) => {
                crate::secrets::remove(&scope(&id));
                None
            }
            Err(e) => {
                crate::secrets::set(&scope(&id), &token);
                Some(format!("No keyring answered ({e}): the token is sealed in the app's own store instead, readable by anything that runs as you."))
            }
        }
    })
}

pub fn delete(id: &str, cx: &App) -> Task<()> {
    remember(id, None);
    changed();
    crate::secrets::remove(&scope(id));
    if stand_in().is_some() {
        return Task::ready(());
    }
    let gone = ITEM.delete(id, cx);
    cx.background_executor().spawn(async move {
        let _ = gone.await;
    })
}

/// Whether a scope of the sealed store is a token's: kept when Settings
/// clean up the scopes of agents gone.
pub fn is_token_scope(scope: &str) -> bool {
    scope.starts_with("token:")
}
