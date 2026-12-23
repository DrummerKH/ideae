//! Who is asked, and how each differs from the others: its address, where
//! its key is made, how it is told to think, the list of its models.

use serde_json::{Value, json};

use super::Connection;
use super::api::Wire;
use super::catalogue::{self, Catalogue, Model};
use super::http::{Client, Failure, Kind, Stop};

/// How a provider's models are told how hard to think, and keep what they thought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thinks {
    /// `reasoning_effort` alone.
    Effort,
    DeepSeek,
    Glm,
    Kimi,
    Qwen,
    OpenRouter,
}

/// A server on this machine or yours, which knows how much it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
    Ollama,
    LmStudio,
    LlamaCpp,
    Vllm,
}

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub base: &'static str,
    pub wire: Wire,
    /// Where a key is made; empty: none is needed.
    pub keys: &'static str,
    pub thinks: Thinks,
    pub server: Option<Server>,
}

const fn hosted(id: &'static str, name: &'static str, base: &'static str, keys: &'static str, thinks: Thinks) -> Preset {
    Preset { id, name, base, wire: Wire::Chat, keys, thinks, server: None }
}

const fn server(id: &'static str, name: &'static str, base: &'static str, server: Server) -> Preset {
    Preset { id, name, base, wire: Wire::Chat, keys: "", thinks: Thinks::Effort, server: Some(server) }
}

/// Those with a line of their own where a provider is chosen; the rest of
/// the catalogue is found by its name.
pub const PRESETS: &[Preset] = &[
    hosted("deepseek", "DeepSeek", "https://api.deepseek.com", "https://platform.deepseek.com/api_keys", Thinks::DeepSeek),
    hosted("zai", "Z.ai (GLM)", "https://api.z.ai/api/paas/v4", "https://z.ai/manage-apikey/apikey-list", Thinks::Glm),
    hosted("moonshotai", "Moonshot AI (Kimi)", "https://api.moonshot.ai/v1", "https://platform.kimi.ai/console/api-keys", Thinks::Kimi),
    hosted("alibaba", "Alibaba Cloud (Qwen)", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "https://modelstudio.console.alibabacloud.com/", Thinks::Qwen),
    Preset { wire: Wire::Messages, ..hosted("minimax", "MiniMax", "https://api.minimax.io/anthropic/v1", "https://platform.minimax.io/user-center/basic-information/interface-key", Thinks::Effort) },
    hosted("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", "https://openrouter.ai/settings/keys", Thinks::OpenRouter),
    Preset { wire: Wire::Messages, ..hosted("anthropic", "Anthropic (Claude)", "https://api.anthropic.com/v1", "https://platform.claude.com/settings/keys", Thinks::Effort) },
    Preset { wire: Wire::Responses, ..hosted("openai", "OpenAI (GPT)", "https://api.openai.com/v1", "https://platform.openai.com/api-keys", Thinks::Effort) },
    hosted("google", "Google (Gemini)", "https://generativelanguage.googleapis.com/v1beta/openai", "https://aistudio.google.com/apikey", Thinks::Effort),
    hosted("xai", "xAI (Grok)", "https://api.x.ai/v1", "https://console.x.ai/", Thinks::Effort),
    hosted("mistral", "Mistral", "https://api.mistral.ai/v1", "https://console.mistral.ai/api-keys", Thinks::Effort),
    hosted("groq", "Groq", "https://api.groq.com/openai/v1", "https://console.groq.com/keys", Thinks::Effort),
    server("ollama", "Ollama", "http://localhost:11434/v1", Server::Ollama),
    server("lmstudio", "LM Studio", "http://localhost:1234/v1", Server::LmStudio),
    server("llamacpp", "llama.cpp", "http://localhost:8080/v1", Server::LlamaCpp),
    server("vllm", "vLLM", "http://localhost:8000/v1", Server::Vllm),
    hosted("zhipuai", "Zhipu AI (GLM, China)", "https://open.bigmodel.cn/api/paas/v4", "https://open.bigmodel.cn/usercenter/apikeys", Thinks::Glm),
    hosted("moonshotai-cn", "Moonshot AI (Kimi, China)", "https://api.moonshot.cn/v1", "https://platform.moonshot.cn/console/api-keys", Thinks::Kimi),
    hosted("alibaba-cn", "Alibaba Cloud (Qwen, China)", "https://dashscope.aliyuncs.com/compatible-mode/v1", "https://bailian.console.aliyun.com/", Thinks::Qwen),
    Preset { wire: Wire::Messages, ..hosted("minimax-cn", "MiniMax (China)", "https://api.minimax.cn/anthropic/v1", "https://platform.minimaxi.com/user-center/basic-information/interface-key", Thinks::Effort) },
];

/// An address of your own.
pub const CUSTOM: &str = "custom";

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Every provider there is to choose: the presets, then the catalogue's
/// others that have an address, by name. Id, name, whether it has a line of its own.
pub fn all() -> Vec<(String, String, bool)> {
    let catalogue = catalogue::get();
    let mut rest: Vec<_> = catalogue.providers.iter().filter(|(id, p)| preset(id).is_none() && p.base.starts_with("https://")).map(|(id, p)| (id.clone(), p.name.clone(), false)).collect();
    rest.sort_by_key(|(_, name, _)| name.to_lowercase());
    PRESETS.iter().map(|p| (p.id.to_string(), p.name.to_string(), true)).chain(rest).collect()
}

pub fn name(id: &str) -> String {
    match preset(id) {
        Some(p) => p.name.into(),
        None if id == CUSTOM => "Your own address".into(),
        None => catalogue::get().providers.get(id).map_or_else(|| id.to_string(), |p| p.name.clone()),
    }
}

/// The address it is asked at where none of your own is given.
pub fn base(id: &str) -> String {
    preset(id).map(|p| p.base.to_string()).or_else(|| catalogue::get().providers.get(id).map(|p| p.base.clone()).filter(|b| b.starts_with("https://"))).unwrap_or_default()
}

/// A connection made ready: who, where, how, and what its model is.
pub struct Link {
    pub provider: String,
    pub base: String,
    pub wire: Wire,
    pub thinks: Thinks,
    pub server: Option<Server>,
    pub key: String,
    pub client: Client,
}

impl Link {
    /// `conn` with its key itself ([`Connection::with_key`]).
    pub fn new(conn: &Connection) -> Result<Link, String> {
        let preset = preset(&conn.provider);
        let base = if conn.base.trim().is_empty() { base(&conn.provider) } else { conn.base.trim().to_string() };
        let mut base = base.trim_end_matches('/').to_string();
        // The whole address of a request, as some documentation gives it.
        for end in ["/chat/completions", "/messages", "/responses", "/models"] {
            base = base.strip_suffix(end).map_or(base.clone(), str::to_string);
        }
        if !base.starts_with("http://") && !base.starts_with("https://") {
            return Err(if base.is_empty() { "no provider is chosen for ideae's agent: choose one in its profile (Settings → Agents)".into() } else { format!("{base} is not an address: it begins with http:// or https://") });
        }
        let wire = conn.wire.filter(|_| conn.provider == CUSTOM).or(preset.map(|p| p.wire)).or_else(|| catalogue::get().providers.get(&conn.provider).map(|p| p.wire)).unwrap_or_default();
        let link = Link { provider: conn.provider.clone(), wire, thinks: preset.map_or_else(|| thinks_at(&base), |p| p.thinks), server: preset.and_then(|p| p.server), key: conn.key.clone(), client: Client::new(&base), base };
        Ok(link)
    }

    /// The same over a connection of its own.
    pub fn again(&self) -> Link {
        Link { provider: self.provider.clone(), base: self.base.clone(), wire: self.wire, thinks: self.thinks, server: self.server, key: self.key.clone(), client: Client::new(&self.base) }
    }

    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let mut headers = Vec::new();
        if self.wire == Wire::Messages {
            headers.push(("anthropic-version", if self.provider == "anthropic" { "2026-10-21" } else { "2023-06-01" }.to_string()));
            if !self.key.is_empty() {
                headers.push(("x-api-key", self.key.clone()));
            }
        } else if !self.key.is_empty() {
            headers.push(("Authorization", format!("Bearer {}", self.key)));
        }
        if self.thinks == Thinks::OpenRouter {
            headers.push(("X-Title", "ideae".into()));
        }
        headers
    }

    fn get(&self, url: &str, stop: &Stop) -> Result<Value, Failure> {
        self.client.json(url, &self.headers(), None, stop)
    }

    /// The server's address without its `/v1`: its own API is beside it.
    fn root(&self) -> &str {
        self.base.strip_suffix("/v1").unwrap_or(&self.base)
    }

    /// The models to choose from, as the provider lists them with this key;
    /// what each is, from its answer and from the catalogue.
    pub fn models(&self, stop: &Stop) -> Result<Vec<(String, Model)>, Failure> {
        // Listed to anyone: a wrong key would show only at the first prompt.
        if self.thinks == Thinks::OpenRouter {
            self.get(&format!("{}/key", self.base), stop)?;
        }
        let answer = self.get(&format!("{}/models{}", self.base, if self.wire == Wire::Messages { "?limit=1000" } else { "" }), stop);
        let catalogue = catalogue::get();
        let listed = match answer {
            Ok(answer) => read_models(&answer, &self.provider, &catalogue),
            // MiniMax lists none, and says so with a 404: those known here.
            Err(f) if f.said.contains("404") || f.said.contains("405") => Vec::new(),
            Err(f) => return Err(f),
        };
        if !listed.is_empty() {
            return Ok(listed);
        }
        let known: Vec<_> = catalogue.providers.get(&self.provider).into_iter().flat_map(|p| &p.models).filter(|(_, m)| !m.old).map(|(id, m)| (id.clone(), m.clone())).collect();
        if known.is_empty() { Err(Failure::new(Kind::Bad, "it lists no models")) } else { Ok(known) }
    }

    /// How much a server of yours holds of a conversation with `model`, as it runs now.
    pub fn holds(&self, model: &str, stop: &Stop) -> Option<u64> {
        let root = self.root();
        let n = |v: &Value, at: &str| v.pointer(at).and_then(Value::as_u64).filter(|n| *n > 0);
        match self.server? {
            Server::Ollama => {
                let running = |answer: Value| answer.get("models")?.as_array()?.iter().find(|m| ["name", "model"].iter().any(|k| m.get(k).and_then(Value::as_str).is_some_and(|n| n == model || n.strip_suffix(":latest") == Some(model)))).and_then(|m| n(m, "/context_length"));
                let ps = format!("{root}/api/ps");
                self.get(&ps, stop).ok().and_then(running).or_else(|| {
                    // Not loaded yet: how much it is given is known once it is.
                    self.client.json(&format!("{root}/api/generate"), &self.headers(), Some(&json!({ "model": model })), stop).ok()?;
                    self.get(&ps, stop).ok().and_then(running)
                })
            }
            Server::LmStudio => {
                let answer = self.get(&format!("{root}/api/v1/models"), stop).ok()?;
                let of = answer.get("models").or_else(|| answer.get("data"))?.as_array()?.iter().find(|m| ["key", "id"].iter().any(|k| m.get(k).and_then(Value::as_str) == Some(model)))?;
                of.get("loaded_instances").and_then(Value::as_array).and_then(|l| l.first()).and_then(|i| n(i, "/config/context_length")).or_else(|| n(of, "/loaded_context_length"))
            }
            Server::LlamaCpp => self.get(&format!("{root}/props"), stop).ok().and_then(|v| n(&v, "/default_generation_settings/n_ctx").or_else(|| n(&v, "/n_ctx"))),
            Server::Vllm => {
                let answer = self.get(&format!("{}/models", self.base), stop).ok()?;
                answer.get("data")?.as_array()?.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(model)).and_then(|m| n(m, "/max_model_len"))
            }
        }
    }
}

/// An address given as one's own may be a provider's that is known.
fn thinks_at(base: &str) -> Thinks {
    let known: [(&str, Thinks); 9] = [
        ("deepseek.com", Thinks::DeepSeek),
        ("z.ai", Thinks::Glm),
        ("bigmodel.cn", Thinks::Glm),
        ("moonshot.ai", Thinks::Kimi),
        ("moonshot.cn", Thinks::Kimi),
        ("dashscope.aliyuncs.com", Thinks::Qwen),
        ("dashscope-intl.aliyuncs.com", Thinks::Qwen),
        ("dashscope-us.aliyuncs.com", Thinks::Qwen),
        ("openrouter.ai", Thinks::OpenRouter),
    ];
    let host = base.split_once("://").map_or(base, |(_, rest)| rest).split(['/', ':']).next().unwrap_or_default();
    known.iter().find(|(name, _)| host == *name || host.strip_suffix(name).is_some_and(|rest| rest.ends_with('.'))).map_or(Thinks::Effort, |(_, t)| *t)
}

/// A list of models in any of its forms, those that cannot be an agent's left out.
fn read_models(answer: &Value, provider: &str, catalogue: &Catalogue) -> Vec<(String, Model)> {
    let list = answer.get("data").or_else(|| answer.get("models")).and_then(Value::as_array);
    let known_all = catalogue.providers.get(provider).filter(|p| !p.models.is_empty());
    let mut out: Vec<(String, Model)> = list
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m.get("id").or_else(|| m.get("name")).and_then(Value::as_str)?;
            let id = id.strip_prefix("models/").unwrap_or(id);
            let n = |at: &str| m.pointer(at).and_then(Value::as_u64).filter(|n| *n > 0);
            let takes = |what: &str| m.get("supported_parameters").and_then(Value::as_array).map(|p| p.iter().any(|v| v == what));
            if takes("tools") == Some(false) {
                return None;
            }
            let known = catalogue.find(provider, id);
            // Of a provider whose models are known, one that is not is likely no
            // agent's (speech, pictures, embeddings), if its name says so.
            let low = id.to_lowercase();
            let other = ["embed", "tts", "whisper", "image", "audio", "moderation", "realtime", "transcribe", "rerank", "dall-e", "sora", "speech", "-ocr", "guard", "veo", "imagen", "lyria"];
            if known.is_none() && (known_all.is_some() || takes("tools").is_none()) && other.iter().any(|w| low.contains(w)) {
                return None;
            }
            let mut model = known.unwrap_or_default();
            if let Some(name) = m.get("display_name").or_else(|| m.get("name")).and_then(Value::as_str).filter(|n| !n.is_empty() && !n.starts_with("models/")) {
                model.name = name.to_string();
            }
            model.context = n("/max_input_tokens").or_else(|| n("/max_model_len")).or_else(|| n("/context_length")).or_else(|| n("/meta/n_ctx")).or_else(|| n("/context_window")).unwrap_or(model.context);
            model.output = n("/max_tokens").or_else(|| n("/top_provider/max_completion_tokens")).unwrap_or(model.output);
            // OpenRouter's, a token.
            let price = |key: &str| m.pointer(&format!("/pricing/{key}")).and_then(Value::as_str).and_then(|p| p.parse::<f64>().ok()).filter(|p| *p >= 0.0).map(|p| p * 1e6);
            if let (Some(input), Some(output)) = (price("prompt"), price("completion")) {
                model.price = Some([input, output, price("input_cache_read").unwrap_or(input), price("input_cache_write").unwrap_or(input)]);
            }
            if let Some(input) = m.pointer("/architecture/input_modalities").and_then(Value::as_array) {
                model.images = input.iter().any(|v| v == "image");
            }
            if let Some(yes) = m.pointer("/capabilities/image_input/supported").and_then(Value::as_bool) {
                model.images = yes;
            }
            if let Some(effort) = m.pointer("/capabilities/effort").filter(|e| e.get("supported").and_then(Value::as_bool) == Some(true)) {
                model.thinks = true;
                model.efforts = ["low", "medium", "high", "xhigh", "max"].iter().filter(|l| effort.pointer(&format!("/{l}/supported")).and_then(Value::as_bool) == Some(true)).map(|l| l.to_string()).collect();
            }
            if takes("reasoning") == Some(true) && model.efforts.is_empty() {
                model.thinks = true;
                model.efforts = ["low", "medium", "high"].map(String::from).to_vec();
            }
            Some((id.to_string(), model))
        })
        .collect();
    out.sort_by(|a, b| a.1.old.cmp(&b.1.old).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// "Off" among a model's efforts: its thinking is turned off.
pub const OFF: &str = "none";

/// How hard `model` can be told to think, least first; empty: it is not told.
pub fn efforts(link: &Link, model: &Model) -> Vec<String> {
    let mut efforts = model.efforts.clone();
    // Claude's thinking is steered by its effort alone; turned off it writes calls into its words.
    let can_be_off = model.toggle && link.wire == Wire::Chat && matches!(link.thinks, Thinks::DeepSeek | Thinks::Glm | Thinks::Kimi | Thinks::Qwen | Thinks::OpenRouter);
    if can_be_off && !efforts.iter().any(|e| e == OFF) {
        efforts.insert(0, OFF.into());
        if efforts.len() == 1 {
            efforts.push("on".into());
        }
    }
    efforts
}

/// `effort` where the model can be told it: one kept from another model is
/// not this one's to refuse.
pub fn effort(link: &Link, model: &Model, effort: &str) -> String {
    if efforts(link, model).iter().any(|e| e == effort) { effort.to_string() } else { String::new() }
}

/// What this provider's chat needs beyond the messages: how hard to think,
/// that what was thought is kept.
pub fn dress(body: &mut Value, link: &Link, model: &Model, name: &str, effort: &str) {
    let off = effort == OFF;
    let level = Some(effort).filter(|e| !e.is_empty() && *e != "on" && *e != OFF);
    match link.thinks {
        Thinks::Effort => {
            if !effort.is_empty() && effort != "on" {
                body["reasoning_effort"] = json!(effort);
            }
        }
        Thinks::DeepSeek => {
            if !effort.is_empty() {
                body["thinking"] = json!({ "type": if off { "disabled" } else { "enabled" } });
            }
            if let Some(level) = level {
                body["reasoning_effort"] = json!(level);
            }
        }
        Thinks::Glm => {
            if model.thinks || name.contains("glm-") {
                body["thinking"] = json!({ "type": if off { "disabled" } else { "enabled" }, "clear_thinking": false });
            }
            // Without it an edit comes in one piece, after a long silence.
            body["tool_stream"] = json!(true);
            if let Some(level) = level {
                body["reasoning_effort"] = json!(level);
            }
        }
        // K3 always thinks and refuses `thinking`; K2 has nothing but it.
        Thinks::Kimi => match level {
            Some(level) => body["reasoning_effort"] = json!(level),
            None if model.toggle && !effort.is_empty() => body["thinking"] = json!({ "type": if off { "disabled" } else { "enabled" } }),
            None => {}
        },
        Thinks::Qwen => {
            if !effort.is_empty() && model.toggle {
                body["enable_thinking"] = json!(!off);
            } else if off {
                body["reasoning_effort"] = json!(OFF);
            }
            if let Some(level) = level {
                body["reasoning_effort"] = json!(level);
            }
            if name.starts_with("qwen3.6") || name.starts_with("qwen3.7") {
                body["preserve_thinking"] = json!(true);
            }
        }
        Thinks::OpenRouter => {
            if off {
                body["reasoning"] = json!({ "enabled": false });
            } else if let Some(level) = level {
                body["reasoning"] = json!({ "effort": level });
            }
            body["usage"] = json!({ "include": true });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(provider: &str, base: &str) -> Link {
        Link::new(&Connection { provider: provider.into(), base: base.into(), key: "k".into(), ..Default::default() }).unwrap()
    }

    #[test]
    fn an_address_of_ones_own_is_taken_as_it_is_given() {
        assert_eq!(link(CUSTOM, "http://gpu:8000/v1/chat/completions/").base, "http://gpu:8000/v1");
        assert_eq!(link(CUSTOM, "https://api.deepseek.com/v1").thinks, Thinks::DeepSeek);
        assert_eq!(link(CUSTOM, "https://notdeepseek.com/v1").thinks, Thinks::Effort);
        assert!(Link::new(&Connection { provider: CUSTOM.into(), ..Default::default() }).is_err());
        assert!(Link::new(&Connection { provider: CUSTOM.into(), base: "gpu:8000".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn each_is_told_to_think_in_its_own_way() {
        let of = |provider: &str, name: &str, effort: &str| {
            let link = link(provider, "");
            let model = catalogue::get().find(provider, name).unwrap_or_default();
            let mut body = json!({});
            dress(&mut body, &link, &model, name, effort);
            body
        };
        assert_eq!(of("deepseek", "deepseek-v4-pro", ""), json!({}));
        assert_eq!(of("deepseek", "deepseek-v4-pro", "none"), json!({ "thinking": { "type": "disabled" } }));
        assert_eq!(of("deepseek", "deepseek-v4-pro", "max"), json!({ "thinking": { "type": "enabled" }, "reasoning_effort": "max" }));
        assert_eq!(of("zai", "glm-5.4", "high"), json!({ "thinking": { "type": "enabled", "clear_thinking": false }, "tool_stream": true, "reasoning_effort": "high" }));
        assert_eq!(of("moonshotai", "kimi-k3", "low"), json!({ "reasoning_effort": "low" }), "K3 refuses `thinking`");
        assert_eq!(of("alibaba", "qwen3.7-max", "none"), json!({ "enable_thinking": false, "preserve_thinking": true }));
        assert_eq!(of("openrouter", "z-ai/glm-5.3", "low"), json!({ "reasoning": { "effort": "low" }, "usage": { "include": true } }));
    }

    #[test]
    fn a_list_of_models_is_read_in_each_of_its_forms() {
        let catalogue = catalogue::get();
        let read = |provider: &str, v: Value| read_models(&v, provider, &catalogue);
        let router = read("openrouter", json!({ "data": [
            { "id": "a/b", "name": "B", "context_length": 1000, "supported_parameters": ["tools", "reasoning"], "pricing": { "prompt": "0.000001", "completion": "0.000002" }, "architecture": { "input_modalities": ["text", "image"] } },
            { "id": "a/no-tools", "supported_parameters": ["temperature"] },
        ] }));
        assert_eq!(router.len(), 1);
        assert_eq!((router[0].1.context, router[0].1.price.map(|p| (p[0].round(), p[1].round())), router[0].1.images), (1000, Some((1.0, 2.0)), true));
        let claude = read("anthropic", json!({ "data": [{ "id": "claude-new", "display_name": "Claude New", "max_input_tokens": 500000, "max_tokens": 64000,
            "capabilities": { "effort": { "supported": true, "low": { "supported": true }, "max": { "supported": true } }, "image_input": { "supported": true } } }] }));
        assert_eq!((claude[0].1.name.as_str(), claude[0].1.context, claude[0].1.output, claude[0].1.efforts.join(",")), ("Claude New", 500000, 64000, "low,max".to_string()));
        let google = read("google", json!({ "data": [{ "id": "models/gemini-3.8-flash" }, { "id": "models/gemini-embedding-001" }] }));
        assert_eq!(google.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["gemini-3.8-flash"]);
    }
}
