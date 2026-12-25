//! Whom ideae's own agent asks: the provider or a server of yours, its key,
//! checked against its list of models, and the model.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    command::{Command, CommandItem, CommandState},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use ideae_core::own::{Connection, api::Wire, ask, catalogue, http::Stop, providers};

use crate::acp::thread::{ConfigOption, OptionValue};
use crate::agents::{Kind, Profile, new_profile_id, own};
use crate::workspace::spaces;

#[derive(Clone, Copy, PartialEq)]
enum Choosing {
    Nothing,
    Provider,
    Model,
}

type Done = Box<dyn Fn(Profile, &mut Window, &mut App)>;

struct Connect {
    providers: Vec<(String, String, bool)>,
    choosing: Choosing,
    list: Entity<CommandState>,
    provider: String,
    wire: Wire,
    base: Entity<InputState>,
    key: Entity<InputState>,
    model: Entity<InputState>,
    name: Entity<InputState>,
    limit: Entity<InputState>,
    /// Its mark on the tasks: letters of its own, a color by number (0: none).
    mark: Entity<InputState>,
    color: u8,
    models: Vec<(String, catalogue::Model)>,
    /// What it was before; its key goes on for the same provider alone.
    editing: Option<Profile>,
    kept_key: Option<String>,
    /// The command that printed its key, shown in the field.
    command: Option<String>,
    /// The provider's own address, as known when it was chosen.
    usual: String,
    /// Where that key was given for: a scheme, a host and its port.
    kept_for: String,
    checking: Option<Stop>,
    said: Option<Result<String, String>>,
    taken: Vec<Profile>,
    done: Done,
}

impl Drop for Connect {
    fn drop(&mut self) {
        if let Some(stop) = &self.checking {
            stop.stop();
        }
    }
}

/// Opens it for a new connection or the profile `editing`; `done` is given
/// the profile made. `taken`: the others, for a name of its own.
pub fn open(editing: Option<Profile>, taken: Vec<Profile>, yes: &'static str, window: &mut Window, cx: &mut App, done: impl Fn(Profile, &mut Window, &mut App) + 'static) {
    let new = editing.is_none();
    let view = cx.new(|cx| Connect::new(editing, taken, Box::new(done), window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let (shown, enter, save) = (view.clone(), view.clone(), view.clone());
        dialog
            .title(if new { "Use ideae's own agent" } else { "ideae's agent" })
            .w(px(620.))
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| this.enter(window, cx));
                false
            })
            .content(move |content, _, _| content.child(shown.clone()))
            .footer(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("own-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("own-save").primary().label(yes).on_click(move |_, window, cx| save.update(cx, |this, cx| this.save(window, cx)))),
            )
    });
}

const STRAYS: &str = "The key's command was given for another address: type it again, or another key, for this one.";

/// The machine a key is sent to: `https://api.x.com` of an address, the
/// provider's `usual` one when none is given.
fn goes_to(usual: &str, base: &str) -> String {
    let base = if base.trim().is_empty() { usual } else { base.trim() };
    let (scheme, rest) = base.split_once("://").unwrap_or(("", base));
    format!("{scheme}://{}", rest.split(['/', '?', '#']).next().unwrap_or_default()).to_lowercase()
}

/// "128K tokens · $0.28 in, $0.42 out a million", as far as it is known.
fn about(model: &catalogue::Model) -> String {
    let mut parts = Vec::new();
    if model.context > 0 {
        parts.push(format!("{}K tokens", model.context / 1000));
    }
    if let Some([input, output, ..]) = model.price {
        parts.push(if input + output == 0.0 { "free".into() } else { format!("${input:.2} in, ${output:.2} out a million") });
    }
    parts.join(" · ")
}

impl Connect {
    fn new(editing: Option<Profile>, taken: Vec<Profile>, done: Done, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let conn = editing.as_ref().map(own::connection).unwrap_or_default();
        let mut field = |hint: &'static str, value: String| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value));
        let base = field("https://…/v1", conn.base.clone());
        // A command that prints the key is no secret, and is changed by hand.
        let command = ideae_core::env::command_value(&conn.key).is_some();
        let key = field("Paste a key, or $(pass show …)", if command { conn.key.clone() } else { String::new() });
        let model = field("Choose one, or type its name", conn.model.clone());
        let name = field("Its name in the lists", editing.as_ref().map(|p| p.name.clone()).unwrap_or_default());
        let mark = field("Its letter", editing.as_ref().map(|p| p.mark.clone()).unwrap_or_default());
        let limit = field("No limit", editing.as_ref().and_then(|p| p.daily_limit).map(|l| format!("{l}")).unwrap_or_default());
        let list = cx.new(|cx| CommandState::new(window, cx));
        key.update(cx, |i, cx| i.set_masked(!command, window, cx));
        let choosing = if conn.provider.is_empty() { Choosing::Provider } else { Choosing::Nothing };
        // One of the catalogue's is known once that is read, below.
        let usual = providers::preset(&conn.provider).map(|p| p.base.to_string()).unwrap_or_default();
        let kept_for = goes_to(&usual, &conn.base);
        let this = Self {
            providers: Vec::new(),
            choosing,
            list,
            wire: conn.wire.unwrap_or(Wire::Chat),
            provider: conn.provider,
            base,
            key,
            model,
            name,
            limit,
            mark,
            color: editing.as_ref().map_or(0, |p| p.color),
            models: Vec::new(),
            kept_for,
            command: command.then(|| conn.key.clone()),
            kept_key: Some(conn.key).filter(|k| !command && !k.is_empty()),
            usual,
            editing,
            checking: None,
            said: None,
            taken,
            done,
        };
        // Typed anew, be it the same: given for the address there is now.
        cx.subscribe(&this.key, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.command = None;
                cx.notify();
            }
        })
        .detach();
        // The catalogue is a file: read apart from the window.
        cx.spawn_in(window, async move |this, cx| {
            let providers = cx.background_spawn(async { providers::all() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.providers = providers;
                let usual = providers::base(&this.provider);
                if this.kept_for == goes_to(&this.usual, "") {
                    this.kept_for = goes_to(&usual, "");
                }
                this.usual = usual;
                if this.choosing == Choosing::Provider {
                    this.look(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        this
    }

    fn look(&self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.list.clone();
        window.defer(cx, move |window, cx| list.read(cx).focus_handle(cx).focus(window, cx));
    }

    fn choose(&mut self, what: Choosing, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = if self.choosing == what { Choosing::Nothing } else { what };
        if self.choosing != Choosing::Nothing {
            // A search of its own, not the other list's words.
            self.list = cx.new(|cx| CommandState::new(window, cx));
            self.look(window, cx);
        }
        cx.notify();
    }

    fn typed(input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_string()
    }

    /// Beside Claude Code and the others it is an agent, not a provider: `ideae · Ollama`.
    fn usual_name(&self) -> String {
        format!("{}{}", own::NAMED, if self.provider == providers::CUSTOM { "my model".to_string() } else { self.provider_name() })
    }

    fn provider_name(&self) -> String {
        self.providers.iter().find(|(id, ..)| *id == self.provider).map_or_else(|| own::provider_name(&self.provider), |(_, name, _)| name.clone())
    }

    fn set_provider(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.usual_name();
        self.choosing = Choosing::Nothing;
        if id != self.provider {
            self.provider = id;
            self.usual = providers::base(&self.provider);
            // One provider's key is not another's to see.
            self.kept_key = None;
            self.models.clear();
            self.said = None;
            self.stop();
            for input in [&self.key, &self.base, &self.model] {
                input.update(cx, |i, cx| i.set_value("", window, cx));
            }
            let example = if self.usual.is_empty() { "https://…/v1".to_string() } else { self.usual.clone() };
            self.base.update(cx, |i, cx| i.set_placeholder(example, window, cx));
            // One of yours wants no key: what it has is asked at once.
            if providers::preset(&self.provider).is_some_and(|p| p.server.is_some()) {
                self.check(window, cx);
            }
            let name = Self::typed(&self.name, cx);
            if name.is_empty() || name == before {
                let name = self.usual_name();
                self.name.update(cx, |i, cx| i.set_value(name, window, cx));
            }
        }
        let next = if self.needs_address() { &self.base } else { &self.key };
        let next = next.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| next.focus(window, cx));
        cx.notify();
    }

    fn needs_address(&self) -> bool {
        self.provider == providers::CUSTOM
    }

    /// The command the key came from, left in the field with an address it was not given for.
    fn strays(&self, cx: &App) -> bool {
        self.command.as_ref().is_some_and(|c| *c == Self::typed(&self.key, cx)) && goes_to(&self.usual, &Self::typed(&self.base, cx)) != self.kept_for
    }

    /// The key it had, while it goes where it went.
    fn kept(&self, cx: &App) -> Option<&String> {
        self.kept_key.as_ref().filter(|_| goes_to(&self.usual, &Self::typed(&self.base, cx)) == self.kept_for)
    }

    fn connection(&self, cx: &App) -> Connection {
        let key = Self::typed(&self.key, cx);
        let base = Self::typed(&self.base, cx);
        Connection {
            provider: self.provider.clone(),
            // The catalogue is fetched, and may name another address by the
            // time it is asked: the one shown here is checked and kept.
            base: if base.is_empty() && providers::preset(&self.provider).is_none() { self.usual.clone() } else { base },
            wire: self.needs_address().then_some(self.wire),
            key: if key.is_empty() { self.kept(cx).cloned().unwrap_or_default() } else { key },
            model: Self::typed(&self.model, cx),
            effort: String::new(),
        }
    }

    fn stop(&mut self) {
        if let Some(stop) = self.checking.take() {
            stop.stop();
        }
    }

    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop();
        let conn = self.connection(cx);
        if self.needs_address() && conn.base.is_empty() {
            self.said = Some(Err("Give the address first.".into()));
            return cx.notify();
        }
        if self.strays(cx) {
            self.said = Some(Err(STRAYS.into()));
            return cx.notify();
        }
        let stop = Stop::default();
        self.checking = Some(stop.clone());
        self.said = None;
        let asked = conn.clone();
        cx.spawn_in(window, async move |this, cx| {
            let got = cx.background_spawn({ let stop = stop.clone(); async move { ask::models(asked, &stop) } }).await;
            if stop.stopped() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = None;
                match got {
                    Ok(models) => {
                        this.said = Some(Ok(format!("It answers: {} model{} to choose from.", models.len(), if models.len() == 1 { "" } else { "s" })));
                        this.models = models;
                        if let [(only, _)] = this.models.as_slice() {
                            let only = only.clone();
                            this.model.update(cx, |i, cx| i.set_value(only, window, cx));
                        } else if Self::typed(&this.model, cx).is_empty() && this.choosing != Choosing::Model {
                            this.choose(Choosing::Model, window, cx);
                        }
                    }
                    Err(e) => this.said = Some(Err(e.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Enter: what comes next.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing != Choosing::Nothing || self.checking.is_some() {
            return;
        }
        if Self::typed(&self.model, cx).is_empty() { self.check(window, cx) } else { self.save(window, cx) }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let conn = self.connection(cx);
        let lacks = match () {
            _ if conn.provider.is_empty() => Some("Choose a provider first."),
            _ if self.needs_address() && conn.base.is_empty() => Some("Give the address first."),
            _ if self.strays(cx) => Some(STRAYS),
            _ if conn.model.is_empty() => Some("Choose a model: Check lists them, or type its id."),
            _ => None,
        };
        if let Some(lacks) = lacks {
            self.said = Some(Err(lacks.into()));
            return cx.notify();
        }
        let mut profile = self.editing.clone().unwrap_or_else(|| Profile { kind: Kind::Own, acp: true, ..Default::default() });
        profile.name = Some(Self::typed(&self.name, cx)).filter(|n| !n.is_empty()).unwrap_or_else(|| self.usual_name());
        if profile.id.is_empty() {
            profile.id = new_profile_id(&profile.name, &self.taken);
        }
        profile.mark = Self::typed(&self.mark, cx).chars().take(3).collect();
        profile.color = self.color;
        profile.daily_limit = Self::typed(&self.limit, cx).trim_start_matches('$').parse::<f64>().ok().filter(|l| *l > 0.0);
        let before = profile.env.get(own::PROVIDER).cloned();
        if before.as_ref() != Some(&conn.provider) {
            profile.choices.remove("model");
            profile.choices.remove("effort");
            profile.offered.clear();
        }
        profile.choices.insert("model".into(), conn.model.clone());
        if !self.models.is_empty() {
            let values = self.models.iter().map(|(id, m)| OptionValue { value: id.clone(), name: if m.name.is_empty() { id.clone() } else { m.name.clone() }, description: Some(about(m)).filter(|a| !a.is_empty()) }).collect();
            profile.offered.retain(|o| o.category != "model");
            profile.offered.push(ConfigOption { id: "model".into(), name: "Model".into(), category: "model".into(), current: conn.model.clone(), values, legacy: None });
        }
        let key = Self::typed(&self.key, cx);
        let kept = key.is_empty() && self.kept(cx).is_some();
        let mut lines: Vec<String> = profile.env_text().lines().filter(|l| !l.split_once('=').is_some_and(|(k, _)| own::VARS.contains(&k.trim()))).map(str::to_string).collect();
        let mut line = |name: &str, value: &str| {
            if !value.is_empty() {
                lines.push(format!("{name}={value}"));
            }
        };
        line(own::PROVIDER, &conn.provider);
        line(own::BASE, &conn.base);
        line(own::WIRE, conn.wire.map(own::wire_name).unwrap_or_default());
        line(own::KEY, if kept { crate::agents::MASK } else { &key });
        profile.set_env_text(&lines.join("\n"));
        window.close_dialog(cx);
        (self.done)(profile, window, cx);
    }

    fn chooser(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = Command::new(&self.list).max_h(px(240.));
        let me = cx.weak_entity();
        let row = |name: String, about: String, checked: bool, words: Vec<String>| {
            CommandItem::new().label(name.clone()).checked(checked).keywords(words).child(move |_, cx| {
                h_flex().w_full().gap_2().child(div().text_sm().child(name.clone())).child(div().flex_1()).child(div().text_xs().text_color(cx.theme().muted_foreground).truncate().child(about.clone()))
            })
        };
        Some(match self.choosing {
            Choosing::Nothing => return None,
            Choosing::Provider => {
                let own = (providers::CUSTOM.to_string(), "Your own address…".to_string());
                let (first, rest): (Vec<_>, Vec<_>) = self.providers.iter().partition(|(.., first)| *first);
                let of = |list: Vec<&(String, String, bool)>| list.into_iter().map(|(id, name, _)| (id.clone(), name.clone())).collect::<Vec<_>>();
                let all: Vec<(String, String)> = of(first).into_iter().chain([own]).chain(of(rest)).collect();
                let items: Vec<_> = all
                    .iter()
                    .map(|(id, name)| {
                        let about = match providers::preset(id) {
                            Some(p) if p.server.is_some() => "on this machine or yours",
                            Some(_) => "",
                            None if id == providers::CUSTOM => "anything that speaks OpenAI's or Anthropic's API",
                            None => "models.dev",
                        };
                        row(name.clone(), about.into(), *id == self.provider, vec![id.clone()])
                    })
                    .collect();
                list.placeholder("Search providers…")
                    .items(items)
                    .on_confirm(move |at, window, cx| {
                        if let Some((id, _)) = all.get(at.row).cloned() {
                            let _ = me.update(cx, |this, cx| this.set_provider(id, window, cx));
                        }
                    })
                    .into_any_element()
            }
            Choosing::Model => {
                let now = Self::typed(&self.model, cx);
                let mut items: Vec<_> = self.models.iter().map(|(id, m)| row(if m.name.is_empty() { id.clone() } else { m.name.clone() }, about(m), *id == now, vec![id.clone()])).collect();
                // Not every server lists all it has (Ollama's cloud): what is typed can be taken too.
                let typed = self.list.read(cx).query(cx).trim().to_string();
                if !typed.is_empty() && !self.models.iter().any(|(id, _)| *id == typed) {
                    items.push(row(format!("Use “{typed}”"), "not in the list, as you typed it".into(), false, vec![typed.clone()]));
                }
                let again = me.clone();
                list.placeholder("Search, or type any model's name…")
                    .items(items)
                    .on_query(move |_, _, cx| {
                        let _ = again.update(cx, |_, cx| cx.notify());
                    })
                    .on_confirm(move |at, window, cx| {
                        let _ = me.update(cx, |this, cx| {
                            let taken = this.models.get(at.row).map(|(id, _)| id.clone()).or_else(|| Some(typed.clone()).filter(|t| !t.is_empty()));
                            if let Some(id) = taken {
                                this.model.update(cx, |i, cx| i.set_value(id, window, cx));
                            }
                            this.choosing = Choosing::Nothing;
                            let next = this.name.read(cx).focus_handle(cx);
                            window.defer(cx, move |window, cx| next.focus(window, cx));
                            cx.notify();
                        });
                    })
                    .into_any_element()
            }
        })
    }
}

impl Render for Connect {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, bad, good) = (cx.theme().muted_foreground, cx.theme().danger, cx.theme().success);
        let label = |text: &'static str| div().text_sm().w(px(110.)).flex_none().child(text);
        let line = |name: &'static str| h_flex().gap_2().items_center().child(label(name));
        let hint = |text: String| div().pl(px(118.)).text_xs().text_color(muted).child(text);
        let preset = providers::preset(&self.provider);
        let server = preset.is_some_and(|p| p.server.is_some());
        let chosen = !self.provider.is_empty();
        let lists = self.chooser(cx);
        let (of_provider, of_model) = if self.choosing == Choosing::Model { (None, lists) } else { (lists, None) };
        let provider = if chosen { self.provider_name() } else { "Choose…".to_string() };
        let keys = preset.map(|p| p.keys).filter(|k| !k.is_empty());
        let kept = self.kept(cx).is_some();
        let key_hint = match (&self.kept_key, server) {
            (Some(_), _) if !kept => "The key kept was given for another address: type the one for this.".to_string(),
            (Some(_), _) => "A key is kept, sealed for this machine. Type a new one to replace it.".to_string(),
            _ if self.strays(cx) => STRAYS.to_string(),
            (_, true) => "Not needed, unless the server was started with one.".to_string(),
            _ => "Paid by the token. Kept sealed for this machine, not in the settings; the commands the agent runs do not see it. A plan's key (GLM Coding Plan, Kimi Code) is for the programs its terms name, not for this.".to_string(),
        };
        v_flex()
            .gap_2()
            .child(div().text_xs().text_color(muted).child("A light agent built into ideae, nothing to install: it asks the model you connect here directly. It joins your agents, beside Claude Code and the others, and works in the task's worktree as they do."))
            .child(line("Provider").child(Button::new("own-provider").small().outline().label(format!("{provider} ▾")).on_click(cx.listener(|this, _, window, cx| this.choose(Choosing::Provider, window, cx)))))
            .children(of_provider)
            .when(chosen, |this| {
                this.child(line("Address").child(div().flex_1().child(Input::new(&self.base))))
                    .when(!self.needs_address(), |this| {
                        let usual = if self.usual.is_empty() { "the provider's" } else { &self.usual };
                        this.child(hint(match server {
                            true => format!("Empty: {usual}. On the machine where the task runs; Check asks from this one."),
                            false => format!("Empty: {usual}. Another one for another region, or a proxy of yours."),
                        }))
                    })
                    .when(self.needs_address(), |this| {
                        this.child(line("Speaks as").children([(Wire::Chat, "OpenAI (chat)"), (Wire::Responses, "OpenAI (responses)"), (Wire::Messages, "Anthropic")].map(|(wire, text)| {
                            Button::new(("own-wire", wire as usize)).xsmall().ghost().label(text).selected(self.wire == wire).on_click(cx.listener(move |this, _, _, cx| {
                                this.wire = wire;
                                cx.notify();
                            }))
                        })))
                    })
                    .child(
                        line("API key")
                            .child(div().flex_1().child(Input::new(&self.key).mask_toggle()))
                            .when_some(keys, |this, url| this.child(Button::new("own-keys").small().ghost().label("Get a key").tooltip(url).on_click(move |_, _, cx| cx.open_url(url))))
                            .when(kept, |this| {
                                this.child(Button::new("own-key-drop").small().ghost().label("Remove").on_click(cx.listener(|this, _, _, cx| {
                                    this.kept_key = None;
                                    cx.notify();
                                })))
                            })
                            .child(Button::new("own-check").small().outline().label(if self.checking.is_some() { "Checking…" } else { "Check" }).disabled(self.checking.is_some()).tooltip("Asks for the list of its models; nothing is spent").on_click(cx.listener(|this, _, window, cx| this.check(window, cx)))),
                    )
                    .child(hint(key_hint))
                    .child(
                        line("Model").child(div().flex_1().child(Input::new(&self.model))).child(
                            Button::new("own-model")
                                .small()
                                .outline()
                                .label("Choose ▾")
                                .disabled(self.models.is_empty())
                                .on_click(cx.listener(|this, _, window, cx| this.choose(Choosing::Model, window, cx))),
                        ),
                    )
                    .children(of_model)
                    .when(self.choosing == Choosing::Model || self.provider == "ollama", |this| {
                        this.child(hint(match (self.choosing == Choosing::Model, self.provider == "ollama") {
                            (true, true) => "Not in the list? Type its full name in the search and choose the last row, Use. Ollama's cloud models may be missing there: theirs end with :cloud.",
                            (true, false) => "Not in the list? Type its full name in the search and choose the last row, Use.",
                            _ => "A model of Ollama's cloud can be typed here too: its name ends with :cloud.",
                        }.into()))
                    })
                    .child(line("Name").child(div().flex_1().child(Input::new(&self.name))))
                    .child({
                        let shown = Profile { kind: Kind::Own, name: Self::typed(&self.name, cx), mark: Self::typed(&self.mark, cx), ..Default::default() }.letter();
                        line("Mark")
                            .child(
                                div()
                                    .id("own-mark-color")
                                    .w(px(36.))
                                    .flex()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child(spaces::agent_chip(&shown, self.color, muted).border_1().border_color(cx.theme().border))
                                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Click for another color").build(window, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.color = (this.color + 1) % (spaces::COLORS.len() as u8 + 1);
                                        cx.notify();
                                    })),
                            )
                            .child(div().w(px(90.)).flex_none().child(Input::new(&self.mark)))
                            .child(div().flex_1().min_w_0().text_xs().text_color(muted).child("A letter or a few and a color (click the mark), shown on its tasks."))
                    })
                    .child(line("Daily limit, $").child(div().w(px(120.)).child(Input::new(&self.limit))))
                    .child(hint("Counted from the model's price where it is known. The model and how hard it thinks can be changed in its chat, between turns.".into()))
            })
            .children(self.said.clone().map(|said| {
                let (text, color) = match said {
                    Ok(text) => (text, good),
                    Err(text) => (text, bad),
                };
                div().id("own-said").text_sm().text_color(color).child(text)
            }))
    }
}

#[cfg(test)]
#[path = "own_ui/tests.rs"]
mod tests;
