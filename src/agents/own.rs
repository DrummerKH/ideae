//! ideae's own agent ([`ideae_core::own`]): no program is started for it, a
//! profile of it is one connection to a model's API, kept in its variables,
//! the key sealed as any other's.

use ideae_core::own::{Connection, api::Wire, providers};

use super::*;

/// Before the provider in a profile's name; its letter is the provider's.
pub const NAMED: &str = "ideae · ";

pub const PROVIDER: &str = "IDEAE_PROVIDER";
pub const BASE: &str = "IDEAE_BASE_URL";
pub const WIRE: &str = "IDEAE_API_FORM";
pub const KEY: &str = "IDEAE_API_KEY";
/// What makes the connection, and is not the agent's commands' to see.
pub const VARS: [&str; 4] = [PROVIDER, BASE, WIRE, KEY];

pub struct Own;

pub fn wire_name(wire: Wire) -> &'static str {
    match wire {
        Wire::Chat => "chat",
        Wire::Messages => "messages",
        Wire::Responses => "responses",
    }
}

/// Whom the profile asks, with its key (or the command that prints it).
pub fn connection(profile: &Profile) -> Connection {
    let vars = profile.env_vars();
    let var = |name: &str| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.trim().to_string()).unwrap_or_default();
    let choice = |id: &str| profile.choices.get(id).cloned().unwrap_or_default();
    Connection {
        provider: var(PROVIDER),
        base: var(BASE),
        wire: [Wire::Chat, Wire::Messages, Wire::Responses].into_iter().find(|w| wire_name(*w) == var(WIRE)),
        key: var(KEY),
        model: choice("model"),
        effort: Some(choice("effort")).filter(|e| e != "default").unwrap_or_default(),
    }
}

/// A provider's name, for what is drawn: nothing is read for it.
pub fn provider_name(id: &str) -> String {
    match providers::preset(id) {
        Some(preset) => preset.name.into(),
        None if id == providers::CUSTOM => "Your own address".into(),
        None => id.into(),
    }
}

/// "DeepSeek · deepseek-v4-pro", for a list of agents.
pub fn about(profile: &Profile) -> String {
    let provider = profile.env.get(PROVIDER).map(|id| provider_name(id)).unwrap_or_else(|| "no provider chosen".into());
    match profile.choices.get("model") {
        Some(model) => format!("{provider} · {model}"),
        None => provider,
    }
}

impl Adapter for Own {
    /// It has no terminal: always a chat.
    fn command(&self, _: &Profile, _: &Start, _: bool, _: Option<&Hooks>) -> String {
        String::new()
    }

    /// The conversation is beside the chat's journal: any connection goes on with it.
    fn resumes(&self) -> bool {
        true
    }

    fn one_shot(&self, profile: &Profile, wanted: &Ask) -> Option<OneShot> {
        let conn = connection(profile);
        if conn.provider.is_empty() {
            return None;
        }
        let mut args = vec!["--own-ask".to_string()];
        if let Ask::Read(folders) = wanted {
            args.extend(folders.iter().map(|f| f.display().to_string()));
        }
        Some(OneShot { program: ideae_core::paths::exe().ok()?.display().to_string(), args, env: Vec::new(), first: format!("{}\n", serde_json::to_string(&conn).ok()?), answer: Answer::Printed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_is_a_connection() {
        let mut profile = Profile { kind: Kind::Own, acp: true, ..Default::default() };
        assert!(Own.one_shot(&profile, &Ask::Quick).is_none(), "nobody to ask yet");
        profile.env = [(PROVIDER, "custom"), (BASE, "http://gpu:8000/v1"), (WIRE, "messages"), (KEY, "$(pass show gpu)")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        profile.choices = [("model", "qwen"), ("effort", "default")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let conn = connection(&profile);
        assert_eq!((conn.provider.as_str(), conn.wire, conn.key.as_str(), conn.model.as_str(), conn.effort.as_str()), ("custom", Some(Wire::Messages), "$(pass show gpu)", "qwen", ""));
        let shot = Own.one_shot(&profile, &Ask::Read(vec!["/tmp/j".into()])).unwrap();
        assert_eq!(shot.args, ["--own-ask", "/tmp/j"]);
        assert!(!shot.line().contains("pass show") && shot.env.is_empty(), "the key is not on the command line, nor among the variables");
        assert!(shot.input("why?").ends_with("}\nwhy?"));
        assert!(about(&profile).ends_with("· qwen"));
    }
}
