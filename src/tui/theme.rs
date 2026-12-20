//! Colour themes for the TUI. `t` cycles through `THEMES`.
//!
//! `starship` (the default) uses the terminal's 16 ANSI colours the way Starship's default
//! prompt does, so it follows the terminal's theme. `cyan`, `amber` and `violet` are fixed
//! xterm 256-colour indices. `plain` uses only the terminal's own text colour, bold and dim.

use ratatui::style::Color;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub name: &'static str,
    /// What is selected: the marker, its value, the open value box.
    pub accent: Color,
    /// Text drawn on an `accent` or `badge` background (the open value box, the ALL badge).
    pub on_accent: Color,
    /// Background of the ALL badge.
    pub badge: Color,
    /// Filled part of the bars (dimmed on unselected cards).
    pub fill: Color,
    /// Empty part of every bar.
    pub track: Color,
    /// Secondary text: subtitle, brackets, key descriptions, unselected kind labels. Always
    /// drawn dimmed.
    pub muted: Color,
    pub builtin: Color,
    pub ddc: Color,
    pub error: Color,
}

pub const THEMES: &[Theme] = &[
    // Starship's default prompt colours: folder bold cyan, git branch purple, command time
    // yellow, git status and failed `❯` red.
    Theme {
        name: "starship",
        accent: Color::Cyan,
        on_accent: Color::Black,
        badge: Color::Yellow,
        fill: Color::Cyan,
        track: Color::DarkGray,
        // The terminal's own text colour, dimmed when drawn: DarkGray vanishes on some
        // palettes (Solarized Dark).
        muted: Color::Reset,
        builtin: Color::Magenta,
        ddc: Color::Yellow,
        error: Color::Red,
    },
    Theme {
        name: "cyan",
        accent: Color::Indexed(51),
        on_accent: Color::Indexed(16),
        badge: Color::Indexed(51),
        fill: Color::Indexed(45),
        track: Color::Indexed(23),
        muted: Color::Indexed(109),
        builtin: Color::Indexed(117),
        ddc: Color::Indexed(215),
        error: Color::Indexed(203),
    },
    Theme {
        name: "amber",
        accent: Color::Indexed(214),
        on_accent: Color::Indexed(16),
        badge: Color::Indexed(214),
        fill: Color::Indexed(220),
        track: Color::Indexed(58),
        muted: Color::Indexed(180),
        builtin: Color::Indexed(229),
        ddc: Color::Indexed(209),
        error: Color::Indexed(203),
    },
    Theme {
        name: "violet",
        accent: Color::Indexed(177),
        on_accent: Color::Indexed(16),
        badge: Color::Indexed(177),
        fill: Color::Indexed(141),
        track: Color::Indexed(54),
        muted: Color::Indexed(146),
        builtin: Color::Indexed(183),
        ddc: Color::Indexed(218),
        error: Color::Indexed(203),
    },
    Theme {
        name: "plain",
        accent: Color::Reset,
        on_accent: Color::Reset,
        badge: Color::Reset,
        fill: Color::Reset,
        track: Color::Reset,
        muted: Color::Reset,
        builtin: Color::Reset,
        ddc: Color::Reset,
        // No colour at all, so NO_COLOR is honoured; errors are still bold.
        error: Color::Reset,
    },
];

/// The position of the theme called `name`, ignoring case.
pub fn find(name: &str) -> Option<usize> {
    THEMES
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(name.trim()))
}

/// The theme at position `i`, wrapping around.
pub fn get(i: usize) -> &'static Theme {
    &THEMES[i % THEMES.len()]
}
