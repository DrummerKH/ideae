//! The window's style (Settings → General → Look → Style) as what it draws. Views ask what the style does
//! (`look().cards`), not which style it is: another style is its values here.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The window's parts are plates on a darker ground, a grip in the room between two (the sidebar, the task's
    /// branch line and its panes, the side panel, each file of a diff and a note on it), rather than regions parted
    /// by lines.
    pub plates: bool,
    /// The sidebar's projects are framed blocks of cards, each row with a mark of its kind, its text and icons grown
    /// with the sidebar's zoom; the rail's rows are as large as the cards; History's commits are cards too.
    pub cards: bool,
    /// A pane's tabs are segments (the left pane's with the task's views first) over the head of the tab in front
    /// (the agent's, a question's, a file's, an image's, Changes' toolbar), rather than tabs over the same heads as
    /// lines, the one in front underlined.
    pub tab_heads: bool,
    /// Buttons that have an icon show it rather than their word.
    pub icons: bool,
    /// The Files panel's rows with room above and below.
    pub roomy_rows: bool,
    /// A diff's added and removed lines marked with a bar by the line numbers, as the editor marks them, and tinted
    /// deeper, rather than by their signs.
    pub change_bars: bool,
    /// A project's rows under heads of their kind at first (`Settings::sidebar_groups` unset).
    pub groups: bool,
    /// The title bar's height, where the style sets one.
    pub title_bar: Option<f32>,
    /// macOS: how far down the window's own buttons are in the title bar.
    pub window_buttons_y: f32,
    /// The sidebar's width at first, and the widest it is dragged to.
    pub sidebar_first: f32,
    pub sidebar_most: f32,
    /// The side panel's width at first, and its least and most.
    pub side_panel: (f32, f32, f32),
}

/// Dense, regions parted by lines.
pub const CLASSIC: Look = Look {
    plates: false,
    cards: false,
    tab_heads: false,
    icons: true,
    roomy_rows: false,
    change_bars: true,
    groups: false,
    title_bar: None,
    window_buttons_y: 5.,
    sidebar_first: 260.,
    sidebar_most: 520.,
    side_panel: (300., 200., 640.),
};

/// More room: plates, cards and heads.
pub const AIR: Look = Look {
    plates: true,
    cards: true,
    tab_heads: true,
    icons: true,
    roomy_rows: true,
    change_bars: true,
    groups: true,
    title_bar: Some(34.),
    window_buttons_y: 9.,
    sidebar_first: 460.,
    sidebar_most: 560.,
    side_panel: (460., 360., 560.),
};

impl Look {
    /// The style of that name (`Settings::style`): "air", or Classic for any other.
    pub fn of(style: &str) -> Look {
        if style == "air" { AIR } else { CLASSIC }
    }
}

/// The style chosen.
pub fn look() -> Look {
    crate::state::with_settings(|s| Look::of(&s.style))
}
