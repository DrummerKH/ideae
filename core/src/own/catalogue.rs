//! What models hold, cost and can do, as models.dev lists it (MIT): a part
//! of its list comes with the build, a newer one is fetched when models are
//! listed and kept beside the state.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::api::Wire;
use super::http::{Client, Stop};

const SOURCE: &str = "https://models.dev/api.json";
const FRESH_SECS: u64 = 24 * 3600;
const BUILT_IN: &str = include_str!("catalogue.json");

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Model {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Tokens it holds, and the most it writes at once; 0: not known.
    pub context: u64,
    pub output: u64,
    /// Dollars a million tokens: read, written, read from its cache, put there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<[f64; 4]>,
    /// How hard it can be told to think, least first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    /// Its thinking can be turned off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub toggle: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub thinks: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub images: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub old: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Provider {
    pub name: String,
    pub base: String,
    pub wire: Wire,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, Model>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Catalogue {
    pub providers: BTreeMap<String, Provider>,
}

fn file() -> PathBuf {
    crate::paths::state_dir().join("models.json")
}

/// The newest there is without asking the network. Read once, and after a refresh.
pub fn get() -> Arc<Catalogue> {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    kept.get_or_insert_with(|| {
        let of_file = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice::<Catalogue>(&b).ok()).filter(|c| !c.providers.is_empty());
        Arc::new(of_file.unwrap_or_else(built_in))
    })
    .clone()
}

static KEPT: Mutex<Option<Arc<Catalogue>>> = Mutex::new(None);

fn built_in() -> Catalogue {
    serde_json::from_str(BUILT_IN).unwrap_or_default()
}

/// Fetches it when what there is is a day old; as it was when that fails.
pub fn refresh(stop: &Stop) {
    let age = std::fs::metadata(file()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if age.is_some_and(|age| age.as_secs() < FRESH_SECS) || cfg!(test) {
        return;
    }
    let Ok(all) = Client::new(SOURCE).json(SOURCE, &[], None, stop) else { return };
    let new = of_models_dev(&all, |_| true);
    if new.providers.len() < 20 {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(&new) {
        let _ = std::fs::create_dir_all(crate::paths::state_dir());
        let _ = crate::fsx::write_atomic(&file(), &bytes);
    }
    *KEPT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(new));
}

/// Its providers asked in a way known here, with their models that call
/// tools; `models`: whose models are kept.
fn of_models_dev(all: &Value, models: impl Fn(&str) -> bool) -> Catalogue {
    let mut out = Catalogue::default();
    for (id, p) in all.as_object().into_iter().flatten() {
        let text = |key: &str| p.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let wire = match text("npm").as_str() {
            "@ai-sdk/anthropic" => Wire::Messages,
            _ => Wire::Chat,
        };
        // Left out: addresses to be filled in and ones a key would go to in
        // the clear; plans whose terms name the programs they are for.
        let base = Some(text("api")).filter(|b| b.starts_with("https://") && !b.contains(['$', '{', '@'])).unwrap_or_default();
        if id.ends_with("-plan") || id.contains("coding-plan") || id.contains("code-plan") || id.contains("token-plan") {
            continue;
        }
        let list = p.get("models").and_then(Value::as_object).into_iter().flatten().filter(|(_, m)| models(id) && m.get("tool_call").and_then(Value::as_bool).unwrap_or(false)).map(|(id, m)| (id.clone(), model(m)));
        out.providers.insert(id.clone(), Provider { name: text("name"), base: base.trim_end_matches('/').to_string(), wire, models: list.collect() });
    }
    out
}

fn model(m: &Value) -> Model {
    let n = |at: &str| m.pointer(at).and_then(Value::as_u64).unwrap_or(0);
    let cost = |key: &str| m.get("cost").and_then(|c| c.get(key)).and_then(Value::as_f64);
    let options = || m.get("reasoning_options").and_then(Value::as_array).into_iter().flatten();
    let of_type = |t: &'static str| options().find(move |o| o.get("type").and_then(Value::as_str) == Some(t));
    let input = cost("input");
    Model {
        name: m.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
        context: n("/limit/context"),
        output: n("/limit/output"),
        // What is read from the cache costs as the rest where no price is told for it.
        price: input.zip(cost("output")).map(|(i, o)| [i, o, cost("cache_read").unwrap_or(i), cost("cache_write").unwrap_or(i)]),
        efforts: of_type("effort").and_then(|o| o.get("values")?.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        toggle: of_type("toggle").is_some(),
        thinks: m.get("reasoning").and_then(Value::as_bool).unwrap_or(false),
        images: m.pointer("/modalities/input").and_then(Value::as_array).is_some_and(|i| i.iter().any(|v| v == "image")),
        old: m.get("status").and_then(Value::as_str) == Some("deprecated"),
    }
}

impl Catalogue {
    /// What is known of a provider's model; of one the provider is not
    /// listed with (an address of your own), by its name elsewhere, with no price.
    pub fn find(&self, provider: &str, model: &str) -> Option<Model> {
        if let Some(found) = self.providers.get(provider).and_then(|p| p.models.get(model)) {
            return Some(found.clone());
        }
        let name = bare(model);
        // Its maker's own listing first: a host may offer less of it.
        let makers = super::providers::PRESETS.iter().map(|p| p.id);
        makers.filter_map(|id| self.providers.get(id)).chain(self.providers.values()).find_map(|p| p.models.iter().find(|(id, _)| bare(id) == name)).map(|(_, m)| Model { price: None, ..m.clone() })
    }
}

/// `z-ai/glm-5.3:free`, `glm5.3`: the name alone, as comparable.
fn bare(model: &str) -> String {
    let name = model.rsplit('/').next().unwrap_or(model);
    let name = name.split(':').next().unwrap_or(name);
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_found_by_its_name() {
        let all = built_in();
        let pro = all.find("deepseek", "deepseek-v4-pro").unwrap();
        assert!(pro.context >= 1_000_000 && pro.price.is_some() && pro.toggle, "{pro:?}");
        let elsewhere = all.find("custom", "someone/DeepSeek-V4-Pro:free").unwrap();
        assert_eq!((elsewhere.context, elsewhere.price), (pro.context, None), "another host's price is its own");
        assert!(all.find("custom", "no-such-model").is_none());
        assert!(all.providers["anthropic"].models.contains_key("claude-opus-5-6"));
        assert!(!all.providers.keys().any(|id| id.contains("coding-plan")));
    }

    /// The part that comes with the build, made anew of a downloaded api.json:
    /// `IDEAE_MODELS_DEV=api.json cargo test -p ideae-core -- --ignored the_catalogue_is_made`.
    #[test]
    #[ignore]
    fn the_catalogue_is_made() {
        let from = std::env::var("IDEAE_MODELS_DEV").expect("IDEAE_MODELS_DEV: models.dev's api.json");
        let all: Value = serde_json::from_slice(&std::fs::read(from).unwrap()).unwrap();
        let mut made = of_models_dev(&all, |id| super::super::providers::PRESETS.iter().any(|p| p.id == id && id != "openrouter"));
        made.providers.retain(|_, p| !p.base.is_empty() || !p.models.is_empty());
        for provider in made.providers.values_mut() {
            provider.models.retain(|_, m| !m.old);
        }
        // A provider a line: what changed is seen in a diff.
        let lines: Vec<String> = made.providers.iter().map(|(id, p)| format!("{}:{}", serde_json::to_string(id).unwrap(), serde_json::to_string(p).unwrap())).collect();
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/own/catalogue.json"), format!("{{\"providers\":{{\n{}\n}}}}\n", lines.join(",\n"))).unwrap();
    }
}
