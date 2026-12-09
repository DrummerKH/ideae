//! The themes of the UI and the terminals, each light/dark/auto; the font of code.

use gpui_cn::terminal::{TerminalAppearance, TerminalColors};
use gpui_kit::component::{Colorize as _, Theme, ThemeColor, ThemeMode, ThemeRegistry};
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    /// Follow the OS.
    Auto,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::Auto, Appearance::Light, Appearance::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::Auto => "Auto",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.label().eq_ignore_ascii_case(s))
    }
}

/// The code font of the editor, diffs and lists of code until Settings
/// names another; terminals keep gpui-cn's JetBrains Mono, which they draw
/// without ligatures anyway. Embedded (SIL OFL 1.1,
/// `assets/fonts/OFL-FiraCode.txt`), so the machine need not have it.
pub const CODE_FONT: &str = "Fira Code";

/// The code fonts that come with the app: Fira Code, and gpui-cn's
/// JetBrains Mono, which the terminals draw with (SIL OFL 1.1,
/// `assets/fonts/OFL-JetBrainsMono.txt`).
pub const BUILT_IN_FONTS: [&str; 2] = [CODE_FONT, "JetBrains Mono"];

fn register_code_font(cx: &mut App) {
    use std::borrow::Cow;
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/FiraCode-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/FiraCode-Bold.ttf").as_slice()),
    ];
    match cx.text_system().add_fonts(fonts) {
        Ok(()) => Theme::global_mut(cx).mono_font_family = CODE_FONT.into(),
        Err(error) => eprintln!("{CODE_FONT}: {error:#}"),
    }
}

/// The code font Settings names, for a look at the machine's families to
/// tell whether it is still the one wanted when it ends.
struct WantedFont(SharedString);
impl Global for WantedFont {}

/// Draws code in `family`: one built in, or one installed. GPUI draws a
/// family it cannot find in a stand-in, a proportional one most likely, so
/// another is drawn once the machine is found to have it, looked for and
/// loaded off the UI thread (listing the families takes about a tenth of a
/// second); until then, and if it has not, Fira Code.
pub fn set_code_font(family: &str, cx: &mut App) {
    let family = SharedString::from(family.to_string());
    cx.set_global(WantedFont(family.clone()));
    // Already drawn in: it was found before.
    if BUILT_IN_FONTS.contains(&family.as_ref()) || Theme::global(cx).mono_font_family == family {
        draw_code_in(family, cx);
        return;
    }
    draw_code_in(CODE_FONT.into(), cx);
    let text = cx.text_system().clone();
    let name = family.clone();
    // Loaded here too: the family's files are read off the UI thread, and
    // one listed that does not load as itself is not taken.
    let found = cx.background_spawn(async move {
        text.all_font_names().iter().any(|installed| *installed == name.as_ref())
            && text.get_font_for_id(text.resolve_font(&font(name.clone()))).is_some_and(|loaded| loaded.family == name)
    });
    cx.spawn(async move |cx| {
        if found.await {
            let _ = cx.update(|cx| {
                if cx.try_global::<WantedFont>().is_some_and(|wanted| wanted.0 == family) {
                    draw_code_in(family, cx);
                }
            });
        }
    })
    .detach();
}

/// Through the theme's edit: Markdown and chats read the code font from
/// what it brings up to date, the editor and the diffs from the theme.
fn draw_code_in(family: SharedString, cx: &mut App) {
    if Theme::global(cx).mono_font_family != family {
        Theme::update(cx, |theme| theme.mono_font_family = family);
    }
}

/// Ligatures on or off in every window, its dialogs and notifications too.
pub fn set_ligatures(on: bool, cx: &mut App) {
    let features = if on { FontFeatures::default() } else { FontFeatures::disable_ligatures() };
    cx.set_global(gpui_kit::component::WindowFontFeatures(features));
    cx.refresh_windows();
}

/// The families installed, listed off the UI thread; None while they are.
struct Installed(Option<Vec<SharedString>>);
impl Global for Installed {}

/// The installed families are listed again at the next `code_fonts`:
/// Settings, opened, lists those installed since.
pub fn forget_code_fonts(cx: &mut App) {
    if cx.has_global::<Installed>() {
        cx.remove_global::<Installed>();
    }
}

/// The code fonts to choose from: those built in, then the families
/// installed once they are listed, the windows drawn again then. Only their
/// names: telling which are monospaced would load every one of them into
/// the app's text system, for good.
pub fn code_fonts(cx: &mut App) -> Vec<SharedString> {
    let mut fonts: Vec<SharedString> = BUILT_IN_FONTS.into_iter().map(SharedString::from).collect();
    match cx.try_global::<Installed>() {
        Some(Installed(Some(found))) => fonts.extend(found.iter().filter(|name| !BUILT_IN_FONTS.contains(&name.as_ref())).cloned()),
        Some(Installed(None)) => {}
        None => {
            cx.set_global(Installed(None));
            let text = cx.text_system().clone();
            let found = cx.background_spawn(async move { installed_families(&text) });
            cx.spawn(async move |cx| {
                let found = found.await;
                let _ = cx.update(|cx| {
                    cx.set_global(Installed(Some(found)));
                    cx.refresh_windows();
                });
            })
            .detach();
        }
    }
    fonts
}

/// The families installed, by name, the system's own hidden ones left out.
fn installed_families(text: &TextSystem) -> Vec<SharedString> {
    let mut names: Vec<String> = text.all_font_names().into_iter().filter(|name| !name.starts_with('.')).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names.into_iter().map(SharedString::from).collect()
}

/// The cell of every terminal as Settings sizes it.
pub fn terminal_appearance(settings: &crate::state::Settings) -> TerminalAppearance {
    let (least, most) = crate::state::SPACING;
    let fraction = |percent: u32| percent.clamp(least, most) as f32 / 100. - 1.;
    TerminalAppearance::default()
        .with_padding(px(settings.terminal_padding as f32))
        .with_cell_width_adjust(fraction(settings.terminal_letter_spacing))
        .with_cell_height_adjust(fraction(settings.terminal_line_height))
}

/// A theme to choose: a light and a dark one that go together, by the
/// names they have in their file.
pub struct Family {
    pub name: &'static str,
    pub light: &'static str,
    pub dark: &'static str,
    file: &'static str,
}

/// The themes built in; the first is the one to start with. All but Ayu, Darcula, Islands and High Contrast
/// are the files of gpui-component (Apache-2.0), as they are there.
pub const FAMILIES: [Family; 13] = [
    Family { name: "Ayu", light: "Ayu Light", dark: "Ayu Dark", file: include_str!("../themes/ayu.json") },
    Family { name: "Catppuccin", light: "Catppuccin Latte", dark: "Catppuccin Mocha", file: include_str!("../themes/catppuccin.json") },
    Family { name: "Gruvbox", light: "Gruvbox Light", dark: "Gruvbox Dark", file: include_str!("../themes/gruvbox.json") },
    Family { name: "Solarized", light: "Solarized Light", dark: "Solarized Dark", file: include_str!("../themes/solarized.json") },
    Family { name: "Everforest", light: "Everforest Light", dark: "Everforest Dark", file: include_str!("../themes/everforest.json") },
    Family { name: "Flexoki", light: "Flexoki Light", dark: "Flexoki Dark", file: include_str!("../themes/flexoki.json") },
    Family { name: "GitHub", light: "GitHub Light", dark: "GitHub Dark", file: include_str!("../themes/github.json") },
    Family { name: "One", light: "One Light", dark: "One Dark", file: include_str!("../themes/one.json") },
    Family { name: "Rosé Pine", light: "Rosé Pine Dawn", dark: "Rosé Pine", file: include_str!("../themes/rose-pine.json") },
    Family { name: "Tokyo Night", light: "Tokyo Night Day", dark: "Tokyo Night", file: include_str!("../themes/tokyonight.json") },
    Family { name: "Islands", light: "Islands Light", dark: "Islands Dark", file: include_str!("../themes/islands.json") },
    // The window in neutral grays, the code in Darcula's colors (orange keywords, yellow functions, purple fields,
    // green strings); no light side of its own: One Light's.
    Family { name: "Darcula", light: "One Light", dark: "Darcula", file: include_str!("../themes/darcula.json") },
    // For weak sight: text and every color that tells something at 7:1 or more (WCAG AAA), black and white grounds,
    // edges at 3:1 or more, a yellow (dark) or deep blue (light) focus ring.
    Family { name: "High Contrast", light: "High Contrast Light", dark: "High Contrast Dark", file: include_str!("../themes/high-contrast.json") },
];

/// The family is High Contrast: its signals are held to its own 7:1.
fn high_contrast(cx: &App) -> bool {
    family(cx) == "High Contrast"
}

thread_local! {
    /// Of the UI thread, the one that draws: tests drawing alongside each have their own.
    static COLOR_BLIND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Settings' Red and green apart, taken at the next theme's applying (`apply`, `apply_everywhere`).
pub fn set_color_blind(on: bool) {
    COLOR_BLIND.with(|flag| flag.set(on));
}

pub fn color_blind() -> bool {
    COLOR_BLIND.with(|flag| flag.get())
}

/// A color apart for eyes that confuse red and green (protan, deutan): green turned blue, red turned orange, the
/// pair of Okabe and Ito's palette; same lightness and saturation, so the theme's look stays. Grays and the faintly
/// tinted are left. None where it is neither.
fn apart_color(color: Hsla) -> Option<Hsla> {
    if color.s < 0.25 {
        return None;
    }
    let degrees = color.h * 360.;
    let to = if (75. ..=165.).contains(&degrees) {
        212.
    } else if !(15. ..340.).contains(&degrees) {
        24.
    } else {
        return None;
    };
    Some(Hsla { h: to / 360., ..color })
}

/// Every color of `value` (a theme's colors, its editor's statuses) apart as `apart_color` makes it; None when none
/// changed, so what is unchanged is not taken through hex and back.
fn apart<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) -> Option<T> {
    fn walk(value: &mut serde_json::Value) -> bool {
        match value {
            serde_json::Value::String(text) if text.starts_with('#') => {
                let Ok(color) = serde_json::from_value::<Hsla>(serde_json::Value::String(text.clone())) else { return false };
                let Some(moved) = apart_color(color) else { return false };
                let Ok(moved) = serde_json::to_value(moved) else { return false };
                *value = moved;
                true
            }
            serde_json::Value::Object(map) => map.values_mut().fold(false, |changed, v| walk(v) | changed),
            serde_json::Value::Array(list) => list.iter_mut().fold(false, |changed, v| walk(v) | changed),
            _ => false,
        }
    }
    let mut json = serde_json::to_value(value).ok()?;
    if !walk(&mut json) {
        return None;
    }
    serde_json::from_value(json).ok()
}

/// The families of the light and the dark side.
struct Chosen(&'static str, &'static str);
impl Global for Chosen {}

/// The family drawn now: of the light or the dark side, as the window is.
pub fn family(cx: &App) -> &'static str {
    let dark = Theme::global(cx).mode.is_dark();
    cx.try_global::<Chosen>().map_or(FAMILIES[0].name, |chosen| if dark { chosen.1 } else { chosen.0 })
}

/// Registers the themes and the code font; Ayu until another is chosen.
pub fn init(cx: &mut App) {
    register_code_font(cx);
    for family in &FAMILIES {
        if let Err(error) = ThemeRegistry::global_mut(cx).load_themes_from_str(family.file) {
            eprintln!("{} theme: {error:#}", family.name);
        }
    }
    choose(FAMILIES[0].name, FAMILIES[0].name, cx);
    // Whatever loads a theme (the system's appearance followed, a theme file read again), it is made legible.
    cx.observe_global::<Theme>(make_legible).detach();
}

fn named(name: &str) -> &'static Family {
    FAMILIES.iter().find(|family| family.name == name).unwrap_or(&FAMILIES[0])
}

/// Makes the light side of the family `light` the light theme and the dark
/// side of `dark` the dark one; one not known is the first.
/// What is on the screen follows at the next [`apply`].
pub fn choose(light: &str, dark: &str, cx: &mut App) {
    let (light, dark) = (named(light), named(dark));
    cx.set_global(Chosen(light.name, dark.name));
    let themes = ThemeRegistry::global(cx).themes();
    let (light, dark) = (themes.get(light.light).cloned(), themes.get(dark.dark).cloned());
    let theme = Theme::global_mut(cx);
    if let Some(light) = light {
        theme.light_theme = light;
    }
    if let Some(dark) = dark {
        theme.dark_theme = dark;
    }
}

/// The corner the window's notices show in, as Settings says.
pub fn place_notices(cx: &mut App) {
    use gpui_kit::Anchor;
    let at = match crate::state::settings().notices_at.as_str() {
        "top-left" => Anchor::TopLeft,
        "top-right" => Anchor::TopRight,
        "bottom-left" => Anchor::BottomLeft,
        _ => Anchor::BottomRight,
    };
    let notices = &mut Theme::global_mut(cx).notification;
    if notices.placement != at {
        notices.placement = at;
        cx.refresh_windows();
    }
}

/// The same where there is no window at hand: the theme chosen in Settings.
pub fn apply_everywhere(appearance: Appearance, cx: &mut App) {
    match appearance {
        Appearance::Auto => Theme::sync_system_appearance(None, cx),
        Appearance::Light => Theme::change(ThemeMode::Light, None, cx),
        Appearance::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
    make_legible(cx);
}

pub fn apply(appearance: Appearance, window: &mut Window, cx: &mut App) {
    match appearance {
        Appearance::Auto => Theme::sync_system_appearance(Some(window), cx),
        Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
    make_legible(cx);
}

/// The least contrast of text with what it is on (WCAG AA), and of a control's edge (a field's border, the focus
/// ring) with the ground around it (WCAG's for what is drawn). The lines parting regions are left as the theme has
/// them: nothing is told by them alone.
const TEXT_CONTRAST: f32 = 4.5;
const EDGE_CONTRAST: f32 = 3.;

/// The theme drawn now, with what of it would not read made to: quieter text, a button's words, a field's edge.
/// A theme that reads already is left as it is, so this changes nothing the second time.
pub fn make_legible(cx: &mut App) {
    let theme = Theme::global(cx);
    let mut colors = theme.colors;
    let mut highlight = None;
    if color_blind() {
        colors = apart(&colors).unwrap_or(colors);
        if let Some(status) = apart(&theme.highlight_theme.style.status) {
            let mut moved = (*theme.highlight_theme).clone();
            moved.style.status = status;
            highlight = Some(std::sync::Arc::new(moved));
        }
    }
    legible_colors(&mut colors);
    // A fill made legible can come out saturated enough to be set apart, a gray-green one: once more, and the
    // last pass leaves both as they are.
    if color_blind() {
        if let Some(moved) = apart(&colors) {
            colors = moved;
            legible_colors(&mut colors);
        }
    }
    if colors != theme.colors || highlight.is_some() {
        Theme::update(cx, |theme| {
            theme.colors = colors;
            if let Some(highlight) = highlight {
                theme.highlight_theme = highlight;
            }
        });
    }
}

fn legible_colors(c: &mut ThemeColor) {
    let bg = c.background;
    let grounds = [bg, bg.blend(c.sidebar), bg.blend(c.popover), bg.blend(c.title_bar), bg.blend(c.tab_bar), bg.blend(c.list)];
    c.muted_foreground = grounds.iter().fold(c.muted_foreground, |color, ground| legible(color, *ground, TEXT_CONTRAST));
    c.tab_foreground = legible(c.tab_foreground, bg.blend(c.tab_bar), TEXT_CONTRAST);
    c.input = legible(c.input, bg, EDGE_CONTRAST);
    c.ring = legible(c.ring, bg, EDGE_CONTRAST);
    let (dark_text, light_text) = if bg.l > 0.5 { (c.foreground, bg) } else { (bg, c.foreground) };
    let text = [dark_text, light_text].map(|t| Hsla { a: 1., ..bg.blend(t) });
    macro_rules! button {
        ($fg:ident, $fill:ident, $hover:ident, $active:ident) => {{
            let fills = [bg.blend(c.$fill), bg.blend(c.$hover), bg.blend(c.$active)];
            if let Some((fg, fills)) = words_on(c.$fg, fills, text) {
                (c.$fg, c.$fill, c.$hover, c.$active) = (fg, fills[0], fills[1], fills[2]);
            }
        }};
    }
    button!(primary_foreground, primary, primary_hover, primary_active);
    button!(button_primary_foreground, button_primary, button_primary_hover, button_primary_active);
    button!(danger_foreground, danger, danger_hover, danger_active);
    button!(button_danger_foreground, button_danger, button_danger_hover, button_danger_active);
    button!(success_foreground, success, success_hover, success_active);
    button!(button_success_foreground, button_success, button_success_hover, button_success_active);
    button!(warning_foreground, warning, warning_hover, warning_active);
    button!(button_warning_foreground, button_warning, button_warning_hover, button_warning_active);
    button!(info_foreground, info, info_hover, info_active);
    button!(button_info_foreground, button_info, button_info_hover, button_info_active);
}

/// How far a button's fill is moved, at most, to read under its own words: past that it would be another color.
const FILL_SHIFT: f32 = 0.1;

/// A filled button's words and fills (as it is, under the pointer, pressed) that read, or None when they do: its
/// fills a little deeper or paler under its own words where that is enough, else the theme's own dark or light text
/// that reads on them, else the one toward black or white (whichever the fills leave more room for) made so.
fn words_on(own: Hsla, fills: [Hsla; 3], text: [Hsla; 2]) -> Option<(Hsla, [Hsla; 3])> {
    let least = |color: Hsla, fills: &[Hsla; 3]| fills.iter().map(|fill| contrast(fill.blend(color), *fill)).fold(f32::MAX, f32::min);
    if least(own, &fills) >= TEXT_CONTRAST {
        return None;
    }
    let words = Hsla { a: 1., ..fills[0].blend(own) };
    let moved = fills.map(|fill| legible(fill, words, TEXT_CONTRAST));
    if moved.iter().zip(&fills).all(|(m, f)| (m.l - f.l).abs() <= FILL_SHIFT) && least(own, &moved) >= TEXT_CONTRAST - 0.01 {
        return Some((own, moved));
    }
    let [dark, light] = text;
    for words in [dark, light] {
        if least(words, &fills) >= TEXT_CONTRAST {
            return Some((words, fills));
        }
    }
    // Neither: toward black or white, whichever the fills leave more room for.
    let (black, white) = (hsla(0., 0., 0., 1.), hsla(0., 0., 1., 1.));
    let (best, toward) = if least(black, &fills) >= least(white, &fills) { (dark, 0.) } else { (light, 1.) };
    let (mut near, mut far) = (best.l, toward);
    for _ in 0..16 {
        let mid = (near + far) / 2.;
        if least(Hsla { l: mid, ..best }, &fills) >= TEXT_CONTRAST { far = mid } else { near = mid }
    }
    let words = Hsla { l: far, ..best };
    // Fills too far apart for any words (pressed much deeper than at rest): those that do not read moved too.
    Some((words, fills.map(|fill| legible(fill, words, TEXT_CONTRAST))))
}

/// Terminal colors for the current UI theme: its background and foreground,
/// so the terminal sits flush with the panes, and Ayu's 16-color palette
/// (Ghostty's "Ayu" / "Ayu Light") or Darcula's.
pub fn terminal_colors(cx: &App) -> TerminalColors {
    TerminalColors::from_ghostty_theme(&terminal_theme(cx)).unwrap_or_default()
}

/// `terminal_colors` as Ghostty's theme text.
fn terminal_theme(cx: &App) -> String {
    let theme = Theme::global(cx);
    let palette = match (family(cx), theme.mode.is_dark()) {
        ("High Contrast", true) => HIGH_CONTRAST_DARK.to_string(),
        ("High Contrast", false) => HIGH_CONTRAST_LIGHT.to_string(),
        ("Ayu", true) => AYU_DARK.to_string(),
        ("Ayu", false) => AYU_LIGHT.to_string(),
        ("Darcula", true) => DARCULA.to_string(),
        // The theme's own six colors, and their bright ones where it has them.
        _ => {
            let dim = theme.muted_foreground;
            let colors = [
                theme.background, theme.red, theme.green, theme.yellow, theme.blue, theme.magenta, theme.cyan, dim,
                dim, theme.red_light, theme.green_light, theme.yellow_light, theme.blue_light, theme.magenta_light, theme.cyan_light, theme.foreground,
            ];
            let mut palette: String = colors.iter().enumerate().map(|(n, color)| format!("palette = {n}={}\n", hex(*color))).collect();
            palette.push_str(&format!("cursor-color = {}\nselection-background = {}\n", hex(theme.primary), hex(theme.selection)));
            palette
        }
    };
    let palette = if color_blind() {
        let least = if high_contrast(cx) { HIGH_CONTRAST } else { SIGNAL_CONTRAST };
        apart_palette(&palette, theme.background, least)
    } else {
        palette
    };
    format!("background = {}\nforeground = {}\n{palette}", hex(theme.background), hex(theme.foreground))
}

/// A terminal's palette with Red and green apart: its reds (1, 9) vermilion and its greens (2, 10) sky blue, each
/// legible, the greens a step of `apart_signals` away from the palette's own blue (4, 12) by how light they are, as
/// `ls` draws a program and a folder: the least contrast beside a strong blue, the strong step beside a faint one.
/// The rest as the palette has them.
fn apart_palette(palette: &str, bg: Hsla, least: f32) -> String {
    let entry = |line: &str| -> Option<(String, Hsla)> {
        let (n, color) = line.strip_prefix("palette = ")?.split_once('=')?;
        Some((n.trim().to_string(), serde_json::from_value(serde_json::Value::String(color.trim().to_string())).ok()?))
    };
    let colors: std::collections::HashMap<String, Hsla> = palette.lines().filter_map(entry).collect();
    // A little over: the palette is written in hex, and its rounding takes some contrast off.
    let least = least + 0.05;
    let middle = least * APART_STEP.sqrt();
    palette
        .lines()
        .map(|line| {
            let moved = entry(line).and_then(|(n, color)| {
                let color = match n.as_str() {
                    "1" | "9" => legible(Hsla { h: 18. / 360., s: color.s.max(0.7), ..color }, bg, least),
                    "2" | "10" => {
                        let blue = colors.get(if n == "2" { "4" } else { "12" }).copied();
                        let strong_blue = blue.is_some_and(|blue| contrast(blue, bg) >= middle);
                        let step = if strong_blue { least } else { least * APART_STEP };
                        at_contrast(Hsla { h: 200. / 360., s: color.s.max(0.7), ..color }, bg, step)
                    }
                    _ => return None,
                };
                Some(format!("palette = {n}={}", hex(color)))
            });
            moved.unwrap_or_else(|| line.to_string()) + "\n"
        })
        .collect()
}

fn hex(color: Hsla) -> String {
    let c = color.to_rgb();
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

const AYU_DARK: &str = "\
palette = 0=#11151c
palette = 1=#ea6c73
palette = 2=#7fd962
palette = 3=#f9af4f
palette = 4=#53bdfa
palette = 5=#cda1fa
palette = 6=#90e1c6
palette = 7=#c7c7c7
palette = 8=#686868
palette = 9=#f07178
palette = 10=#aad94c
palette = 11=#ffb454
palette = 12=#59c2ff
palette = 13=#d2a6ff
palette = 14=#95e6cb
palette = 15=#ffffff
cursor-color = #e6b450
selection-background = #1b3a5b
";

/// Darcula's terminal: bright colors on its gray, as the screen shows them (sRGB).
const DARCULA: &str = "\
palette = 0=#000000
palette = 1=#fd6c67
palette = 2=#097e00
palette = 3=#cdcb00
palette = 4=#5597ef
palette = 5=#fe76ff
palette = 6=#39cbcc
palette = 7=#bbbbbb
palette = 8=#686868
palette = 9=#fe8885
palette = 10=#74fa61
palette = 11=#fffb00
palette = 12=#7faff4
palette = 13=#fe9cff
palette = 14=#6fdada
palette = 15=#d4d4d4
cursor-color = #c2c1c1
selection-background = #00b7e3
selection-foreground = #bbbbbb
";

/// High Contrast's terminal: its colors, and the bright ones brighter (darker on white), all at 7:1 or more but
/// black on black and white on white; dim (8) at 7:1 too, as shells draw suggestions in it.
const HIGH_CONTRAST_DARK: &str = "\
palette = 0=#000000
palette = 1=#ff8080
palette = 2=#7ee787
palette = 3=#ffd60a
palette = 4=#80c8ff
palette = 5=#e0a6ff
palette = 6=#5ff2ec
palette = 7=#d0d0d0
palette = 8=#a6a6a6
palette = 9=#ffa8a8
palette = 10=#a6f0ad
palette = 11=#ffe566
palette = 12=#a8daff
palette = 13=#ebc4ff
palette = 14=#9cf7f2
palette = 15=#ffffff
cursor-color = #ffd60a
selection-background = #1f4f8f
";

const HIGH_CONTRAST_LIGHT: &str = "\
palette = 0=#000000
palette = 1=#9a0000
palette = 2=#005200
palette = 3=#5a4100
palette = 4=#003aa8
palette = 5=#7a007a
palette = 6=#004a52
palette = 7=#3d3d3d
palette = 8=#4a4a4a
palette = 9=#7a0000
palette = 10=#004000
palette = 11=#4a3500
palette = 12=#002f88
palette = 13=#600060
palette = 14=#003a40
palette = 15=#000000
cursor-color = #003aa8
selection-background = #a8c8ff
";

const AYU_LIGHT: &str = "\
palette = 0=#000000
palette = 1=#ea6c6d
palette = 2=#6cbf43
palette = 3=#eca944
palette = 4=#3199e1
palette = 5=#9e75c7
palette = 6=#46ba94
palette = 7=#bababa
palette = 8=#686868
palette = 9=#f07171
palette = 10=#86b300
palette = 11=#f2ae49
palette = 12=#399ee6
palette = 13=#a37acc
palette = 14=#4cbf99
palette = 15=#d1d1d1
cursor-color = #ffaa33
selection-background = #d1e4f4
";

#[cfg(test)]
mod tests {
    use super::{Appearance, BUILT_IN_FONTS, CODE_FONT, FAMILIES, apply_everywhere, choose, family, hex, init, set_code_font, terminal_appearance, terminal_colors};
    use gpui_cn::terminal::TerminalColors;
    use gpui_kit::{Hsla, TestAppContext};
    use gpui_kit::component::{Theme, ThemeRegistry};

    /// Every family is in its file under the names it is asked for, has a
    /// light and a dark side of its own, and colors for the terminals; Air's
    /// ground is darker than its background on either.
    #[gpui_kit::test]
    fn every_theme_has_both_sides_and_a_terminal_palette(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let mut grounds = Vec::new();
            for family in &FAMILIES {
                let themes = ThemeRegistry::global(cx).themes();
                assert!(themes.contains_key(family.light) && themes.contains_key(family.dark), "{}", family.name);
                choose(family.name, family.name, cx);
                assert_eq!(super::family(cx), family.name);
                for appearance in [Appearance::Light, Appearance::Dark] {
                    apply_everywhere(appearance, cx);
                    let theme = Theme::global(cx);
                    assert_eq!(theme.mode.is_dark(), appearance == Appearance::Dark, "{}", family.name);
                    let side = if appearance == Appearance::Dark { family.dark } else { family.light };
                    assert_eq!(theme.theme_name().as_ref(), side);
                    grounds.push(hex(theme.background));
                    assert!(super::air_ground(cx).l < theme.background.l, "Air's plates are on a darker ground: {side}");
                    let palette = format!("background = {}\nforeground = {}\n", hex(theme.background), hex(theme.foreground));
                    assert!(TerminalColors::from_ghostty_theme(&palette).is_ok());
                    let _ = terminal_colors(cx);
                }
            }
            assert!(grounds.chunks(2).all(|sides| sides[0] != sides[1]), "the light side and the dark draw on grounds of their own: {grounds:?}");
            choose("No such theme", "Gruvbox", cx);
            apply_everywhere(Appearance::Light, cx);
            assert_eq!(family(cx), "Ayu", "one not known is the first");
            apply_everywhere(Appearance::Dark, cx);
            assert_eq!((family(cx), Theme::global(cx).theme_name().as_ref()), ("Gruvbox", "Gruvbox Dark"), "each side its own family");
        });
    }

    /// A code font built in is taken as it is; one the machine lacks would
    /// be drawn in a stand-in, so Fira Code stays. The look for one ends
    /// after another was chosen: that one stays.
    #[gpui_kit::test]
    fn a_code_font_the_machine_lacks_is_fira_code(cx: &mut TestAppContext) {
        let code_font = |cx: &mut TestAppContext| cx.update(|cx| Theme::global(cx).mono_font_family.to_string());
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            set_code_font(BUILT_IN_FONTS[1], cx);
        });
        assert_eq!(code_font(cx), BUILT_IN_FONTS[1]);
        cx.update(|cx| set_code_font("No Such Mono", cx));
        assert_eq!(code_font(cx), CODE_FONT, "Fira Code while it is looked for");
        cx.run_until_parked();
        assert_eq!(code_font(cx), CODE_FONT, "and when it is not found");
        cx.update(|cx| {
            set_code_font("No Such Mono", cx);
            set_code_font(BUILT_IN_FONTS[1], cx);
        });
        cx.run_until_parked();
        assert_eq!(code_font(cx), BUILT_IN_FONTS[1], "the one chosen last");
    }

    /// What each theme's text is against what it is drawn on (WCAG's contrast), printed: `cargo test contrast_report -- --nocapture`.
    #[gpui_kit::test]
    fn contrast_report(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for family in &FAMILIES {
                choose(family.name, family.name, cx);
                for appearance in [Appearance::Light, Appearance::Dark] {
                    apply_everywhere(appearance, cx);
                    let t = Theme::global(cx);
                    let bg = t.background;
                    let pairs = [
                        ("fg", t.foreground, bg),
                        ("muted", t.muted_foreground, bg),
                        ("fg/input", t.foreground, bg.blend(t.input_background())),
                        ("fg/selected", t.foreground, bg.blend(t.list_active)),
                        ("fg/selection", t.foreground, bg.blend(t.selection)),
                        ("sidebar", t.sidebar_foreground, t.sidebar),
                        ("muted/sidebar", t.muted_foreground, t.sidebar),
                        ("primary btn", t.primary_foreground, t.primary),
                        ("danger", t.danger, bg),
                        ("warning", t.warning, bg),
                        ("success", t.success, bg),
                        ("info", t.info, bg),
                        ("red", t.red, bg),
                        ("green", t.green, bg),
                        ("yellow", t.yellow, bg),
                        ("blue", t.blue, bg),
                        ("magenta", t.magenta, bg),
                        ("border", bg.blend(t.border), bg),
                        ("input border", bg.blend(t.input), bg),
                        ("ring", bg.blend(t.ring), bg),
                        ("danger btn", t.danger_foreground, t.danger),
                        ("btn primary", t.button_primary_foreground, t.button_primary),
                        ("tab", t.tab_foreground, bg.blend(t.tab_bar)),
                    ];
                    let row: Vec<String> = pairs.iter().map(|(name, fg, on)| format!("{name} {:.1}", super::contrast(on.blend(*fg), *on))).collect();
                    println!("{:<22} {}", t.theme_name(), row.join("  "));
                    let s = super::signals(cx);
                    let signals = [("asks", s.asks), ("working", s.working), ("good", s.good), ("bad", s.bad), ("pending", s.pending), ("merged", s.merged), ("accent", s.accent)];
                    let row: Vec<String> = signals.iter().map(|(name, c)| format!("{name} {:.1}", super::contrast(*c, bg))).collect();
                    println!("{:<22} signals: {}", "", row.join("  "));
                }
            }
        });
    }

    /// Every theme's text reads as WCAG asks (its signals, quieter text, a tab, a button's words) and a control's
    /// edge shows, whatever the theme had them; a color already legible is left as it is.
    #[gpui_kit::test]
    fn every_theme_reads(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            for (family, blind) in FAMILIES.iter().flat_map(|family| [(family, false), (family, true)]) {
                choose(family.name, family.name, cx);
                super::set_color_blind(blind);
                for appearance in [Appearance::Light, Appearance::Dark] {
                    apply_everywhere(appearance, cx);
                    let (s, t) = (super::signals(cx), Theme::global(cx));
                    let (name, bg) = (format!("{}{}", t.theme_name(), if blind { " (red and green apart)" } else { "" }), t.background);
                    let signal = if family.name == "High Contrast" { 7. } else { 4.5 };
                    let on = |fg: Hsla, ground: Hsla| {
                        let ground = bg.blend(ground);
                        super::contrast(ground.blend(fg), ground)
                    };
                    let mut read = vec![
                        ("asks", on(s.asks, bg), signal),
                        ("working", on(s.working, bg), signal),
                        ("good", on(s.good, bg), signal),
                        ("bad", on(s.bad, bg), signal),
                        ("pending", on(s.pending, bg), signal),
                        ("merged", on(s.merged, bg), signal),
                        ("accent", on(s.accent, bg), signal),
                        ("muted", on(t.muted_foreground, bg), 4.5),
                        ("muted on the sidebar", on(t.muted_foreground, t.sidebar), 4.5),
                        ("a tab", on(t.tab_foreground, t.tab_bar), 4.5),
                        ("a field's edge", on(t.input, bg), 3.),
                        ("the focus ring", on(t.ring, bg), 3.),
                    ];
                    for (what, fg, fills) in [
                        ("primary", t.primary_foreground, [t.primary, t.primary_hover, t.primary_active]),
                        ("button primary", t.button_primary_foreground, [t.button_primary, t.button_primary_hover, t.button_primary_active]),
                        ("danger", t.danger_foreground, [t.danger, t.danger_hover, t.danger_active]),
                        ("button danger", t.button_danger_foreground, [t.button_danger, t.button_danger_hover, t.button_danger_active]),
                        ("success", t.success_foreground, [t.success, t.success_hover, t.success_active]),
                        ("warning", t.warning_foreground, [t.warning, t.warning_hover, t.warning_active]),
                        ("info", t.info_foreground, [t.info, t.info_hover, t.info_active]),
                    ] {
                        read.push((what, fills.iter().map(|fill| on(fg, *fill)).fold(f32::MAX, f32::min), 4.5));
                    }
                    for (what, contrast, least) in read {
                        assert!(contrast >= least - 0.01, "{name} {what}: {contrast:.2}");
                    }
                    let mut again = t.colors;
                    super::legible_colors(&mut again);
                    assert!(again == t.colors, "{name}: a second pass changes nothing, or the theme's observer would never rest");
                    if blind {
                        assert!(super::apart(&t.colors).is_none(), "{name}: red and green set apart once are apart");
                        assert!(super::apart(&t.highlight_theme.style.status).is_none(), "{name}: the editor's statuses too");
                        let (bad, good) = (s.bad.h * 360., s.good.h * 360.);
                        assert!(!(75. ..=165.).contains(&good) && (15. ..340.).contains(&bad), "{name}: no green, no red ({good:.0}, {bad:.0})");
                    }
                }
            }
            super::set_color_blind(false);
        });
        let (white, red) = (gpui_kit::white(), gpui_kit::hsla(0., 0.8, 0.3, 1.));
        assert_eq!(super::legible(red, white, 4.5), red, "one dark enough on white is kept");
        let pale = gpui_kit::hsla(0.12, 0.9, 0.7, 1.);
        let made = super::legible(pale, white, 4.5);
        assert!((made.h, made.s) == (pale.h, pale.s) && made.l < pale.l && super::contrast(made, white) >= 4.49, "a pale one darkened, its hue kept");
    }

    /// Percent in Settings, a fraction of the font's cell for the terminal.
    #[test]
    fn a_terminal_s_cell_is_sized_by_percent() {
        let settings = crate::state::Settings { terminal_letter_spacing: 95, terminal_line_height: 103, ..Default::default() };
        let appearance = terminal_appearance(&settings);
        assert!((appearance.cell_width_adjust() + 0.05).abs() < 1e-6);
        assert!((appearance.cell_height_adjust() - 0.03).abs() < 1e-6);
        let plain = terminal_appearance(&crate::state::Settings::default());
        assert_eq!((plain.cell_width_adjust(), plain.cell_height_adjust()), (0., 0.));
        assert_eq!(plain.padding(), Some(gpui_kit::px(2.)), "as the theme had it");
    }
}

/// Air: the steps of its surfaces over the theme's background, each its text mixed in a little more: the head of a
/// block (a project's, a pane's card), a group of buttons on it, what is under the pointer
/// there. Lighter on a dark theme, darker on a light one.
pub fn air_head(cx: &App) -> Hsla {
    air_step(cx, 0.06)
}

pub fn air_group(cx: &App) -> Hsla {
    air_step(cx, 0.10)
}

pub fn air_hover(cx: &App) -> Hsla {
    air_step(cx, 0.13)
}

/// Air: the ground under its plates (the sidebar's, the task's around its cards): the theme's background darkened, not
/// its muted, which some themes have lighter (the dark sides of Catppuccin, Ayu, Gruvbox). A dark ground takes more
/// black for a step that shows as much.
pub fn air_ground(cx: &App) -> Hsla {
    let theme = Theme::global(cx);
    theme.background.blend(black().opacity(if theme.mode.is_dark() { 0.2 } else { 0.04 }))
}

/// Air: the frame of a plate (a project's block, a card, what a pane shows), a line lighter than its ground.
pub fn air_frame(cx: &App) -> Hsla {
    Theme::global(cx).foreground.opacity(0.14)
}

/// Air: what can be clicked and is not the one chosen (an icon button, a command in a toolbar): clearly there,
/// quieter than the words of what is chosen, brighter than the theme's muted (which says "not now").
pub fn air_ink(cx: &App) -> Hsla {
    Theme::global(cx).foreground.opacity(0.8)
}

/// The colors that tell something (an agent waits, a check failed, a request is merged), from the theme's own and as
/// legible on its background as text must be: a theme's light side often has them too pale to read. Views take these,
/// not colors of their own, so every theme, and a theme made to be read more easily, draws them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signals {
    /// Waits for the user: an agent's question, a task that needs them.
    pub asks: Hsla,
    /// At work: an agent working, a file being edited, a bookmark.
    pub working: Hsla,
    /// Went well: passed, connected, running, staged, added.
    pub good: Hsla,
    /// Went wrong: failed, an error, removed, behind.
    pub bad: Hsla,
    /// Not done or not safe yet: checks running, unsaved, a conflict ahead, a redirect.
    pub pending: Hsla,
    /// Merged.
    pub merged: Hsla,
    /// Nothing to tell: idle, exited.
    pub idle: Hsla,
    /// The theme's accent where it is text (a branch's name, a step at work, a key): its primary, a button's fill,
    /// is often too dark or too pale to read as words.
    pub accent: Hsla,
}

/// The least contrast of a signal's color with the background: WCAG AA's for text.
const SIGNAL_CONTRAST: f32 = 4.5;
/// High Contrast's, for text and signals alike: WCAG AAA's.
const HIGH_CONTRAST: f32 = 7.;

thread_local! {
    static SIGNALS: std::cell::Cell<Option<(([Hsla; 8], bool, f32), Signals)>> = const { std::cell::Cell::new(None) };
}

/// The theme's signals, made again only when one of the colors they come from changes.
pub fn signals(cx: &App) -> Signals {
    let theme = Theme::global(cx);
    let least = if high_contrast(cx) { HIGH_CONTRAST } else { SIGNAL_CONTRAST };
    let blind = color_blind();
    let colors = [theme.background, theme.warning, theme.danger, theme.success, theme.blue, theme.magenta, theme.muted_foreground, theme.primary];
    let from = (colors, blind, least);
    SIGNALS.with(|cache| {
        if let Some((_, signals)) = cache.get().filter(|(was, _)| *was == from) {
            return signals;
        }
        let [bg, warning, danger, success, blue, magenta, muted, primary] = colors;
        let legible = |color: Hsla| legible(color, bg, least);
        let signals = if blind { apart_signals(bg, blue, muted, magenta, primary, least) } else { Signals {
            asks: legible(warning.mix_oklab(danger, 0.6)),
            working: legible(blue),
            good: legible(success),
            bad: legible(danger),
            pending: legible(warning),
            merged: legible(magenta),
            idle: muted,
            accent: legible(primary),
        } };
        cache.set(Some((from, signals)));
        signals
    })
}

/// `color` as legible on the theme's background as a signal: a color of a kind (a symbol's, a connection's), not of
/// the theme.
pub fn readable(color: Hsla, cx: &App) -> Hsla {
    legible(color, Theme::global(cx).background, SIGNAL_CONTRAST)
}

/// `color` as it is if it reads on `bg` with at least `least` contrast, else its hue made darker (on a light
/// background) or lighter (on a dark one) until it does, or as far as that goes.
/// How much stronger the strong step of `apart_signals` is than the least.
const APART_STEP: f32 = 2.4;

/// Signals for eyes that confuse red and green (Settings: Red and green apart). To them two hues are left, blue and
/// yellow, and how light a color is; so these are on those two and two steps of contrast. Went well: blue, at the
/// least contrast; went wrong: vermilion, at the least too; waits (a pending check, a caution) and asks: amber, far
/// stronger, so lighter than vermilion on a dark ground and darker on a light one; at work: sky blue, as strong,
/// apart from went well by the same step. The steps' spacing is the tests' (`red_and_green_apart`): set nearer, a
/// pair in some theme comes out too alike as those eyes see it.
fn apart_signals(bg: Hsla, blue: Hsla, muted: Hsla, magenta: Hsla, primary: Hsla, least: f32) -> Signals {
    let (low, high) = (least, least * APART_STEP);
    let saturated = |s: f32| s.max(0.6);
    let good = at_contrast(Hsla { h: 212. / 360., s: saturated(blue.s), ..blue }, bg, low);
    let bad = at_contrast(Hsla { h: 18. / 360., s: 0.9, ..blue }, bg, low);
    let amber = at_contrast(Hsla { h: 42. / 360., s: 0.9, ..blue }, bg, high);
    let working = at_contrast(Hsla { h: 200. / 360., s: 0.8, ..blue }, bg, high);
    Signals { asks: amber, working, good, bad, pending: amber, merged: legible(magenta, bg, least), idle: muted, accent: legible(primary, bg, least) }
}

/// `color`'s hue at `target` contrast with `bg`, on the side away from it (darker on a light one), as near as it
/// goes.
fn at_contrast(color: Hsla, bg: Hsla, target: f32) -> Hsla {
    let toward = if bg.l > 0.5 { 0. } else { 1. };
    let (mut near, mut far) = (bg.l, toward);
    for _ in 0..20 {
        let mid = (near + far) / 2.;
        if contrast(Hsla { l: mid, a: 1., ..color }, bg) >= target { far = mid } else { near = mid }
    }
    Hsla { l: far, a: 1., ..color }
}

pub fn legible(color: Hsla, bg: Hsla, least: f32) -> Hsla {
    let color = Hsla { a: 1., ..bg.blend(color) };
    if contrast(color, bg) >= least {
        return color;
    }
    let toward = if bg.l > 0.5 { 0. } else { 1. };
    let (mut near, mut far) = (color.l, toward);
    for _ in 0..16 {
        let mid = (near + far) / 2.;
        if contrast(Hsla { l: mid, ..color }, bg) >= least { far = mid } else { near = mid }
    }
    Hsla { l: far, ..color }
}

/// WCAG's contrast of two opaque colors: 1 (the same) to 21 (black on white).
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let luminance = |c: Hsla| {
        let c = c.to_rgb();
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn air_step(cx: &App, of_text: f32) -> Hsla {
    let theme = Theme::global(cx);
    theme.background.blend(theme.foreground.opacity(of_text))
}

#[cfg(test)]
mod apart_tests {
    use super::{Appearance, FAMILIES, apply_everywhere, choose, init, set_color_blind, signals};
    use gpui_kit::{Hsla, TestAppContext, component::Theme};

    /// A color as eyes without red (protan) or green (deutan) cones see it: Machado, Oliveira and Fernandes (2009)
    /// at full severity, in OKLab.
    fn seen(color: Hsla, cones: [[f32; 3]; 3]) -> [f32; 3] {
        let c = color.to_rgb();
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let rgb = [linear(c.r), linear(c.g), linear(c.b)];
        let [r, g, b] = cones.map(|row| (row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2]).clamp(0., 1.));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_99 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s]
    }

    const DEUTAN: [[f32; 3]; 3] = [[0.367_322, 0.860_646, -0.227_968], [0.280_085, 0.672_501, 0.047_413], [-0.011_820, 0.042_940, 0.968_881]];
    const PROTAN: [[f32; 3]; 3] = [[0.152_286, 1.052_583, -0.204_868], [0.114_503, 0.786_281, 0.099_216], [-0.003_882, -0.048_116, 1.051_998]];

    /// How far apart two colors look to the eyes that tell them apart worse of the two.
    fn apart(a: Hsla, b: Hsla) -> f32 {
        [DEUTAN, PROTAN]
            .map(|cones| {
                let (a, b) = (seen(a, cones), seen(b, cones));
                ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
            })
            .into_iter()
            .fold(f32::MAX, f32::min)
    }

    /// With Red and green apart, the signals that are drawn side by side (an agent's states; a check's or a
    /// request's outcomes; what needs the user and what failed) differ as protan and deutan eyes see them, in every
    /// theme; without it, the theme's own colors confuse them (0.002–0.01 apart where they are nearest).
    #[gpui_kit::test]
    fn red_and_green_apart(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            set_color_blind(true);
            for family in &FAMILIES {
                choose(family.name, family.name, cx);
                for appearance in [Appearance::Light, Appearance::Dark] {
                    apply_everywhere(appearance, cx);
                    let (s, name) = (signals(cx), Theme::global(cx).theme_name().to_string());
                    for (what, a, b, least) in [
                        ("idle and working", s.idle, s.working, 0.06),
                        ("idle and asks", s.idle, s.asks, 0.06),
                        ("idle and done", s.idle, s.good, 0.06),
                        ("working and asks", s.working, s.asks, 0.06),
                        ("working and done", s.working, s.good, 0.06),
                        ("asks and done", s.asks, s.good, 0.06),
                        ("passed and failed", s.good, s.bad, 0.1),
                        ("passed and pending", s.good, s.pending, 0.1),
                        ("failed and pending", s.bad, s.pending, 0.1),
                        ("asks and failed", s.asks, s.bad, 0.1),
                    ] {
                        let seen = apart(a, b);
                        assert!(seen >= least, "{name}: {what} look alike to protan or deutan eyes ({seen:.3})");
                    }
                    let text = super::terminal_theme(cx);
                    let color = |n: &str| -> Hsla {
                        let line = text.lines().find(|line| line.starts_with(&format!("palette = {n}="))).unwrap();
                        serde_json::from_value(serde_json::Value::String(line.rsplit('=').next().unwrap().to_string())).unwrap()
                    };
                    let (bg, least) = (Theme::global(cx).background, if family.name == "High Contrast" { 7. } else { 4.5 });
                    for n in ["1", "2", "9", "10"] {
                        let read = super::contrast(color(n), bg);
                        assert!(read >= least - 0.01, "{name}: the terminal's color {n} reads at {read:.2}");
                    }
                    for (green, blue) in [("2", "4"), ("10", "12")] {
                        let seen = apart(color(green), color(blue));
                        assert!(seen >= 0.06, "{name}: the terminal's {green} and {blue} look alike to protan or deutan eyes ({seen:.3})");
                    }
                }
            }
            set_color_blind(false);
        });
    }
}
