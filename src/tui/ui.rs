//! Rendering: a header, one card per display (name and kind; bar and percent; an error line
//! when a write or the first read failed; while macOS adjusts it, a line for the
//! auto-brightness tip, blank when a change would not reach it) with a blank line between cards, a status line and
//! the key help.
//! `hit` maps mouse positions onto the same layout.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_segmentation::UnicodeSegmentation;

use super::app::{AUTO_TIP, App, Level, Row};
use super::theme::{self, Theme};
use crate::model::{Kind, Percent};

/// Content never grows wider than this, so bars stay readable on wide terminals.
const MAX_WIDTH: u16 = 78;
/// The value column: "[ " + 4-cell field + "] %" while typing, else the value right-aligned.
const BOX_W: usize = 9;
/// How long the header names the theme after `t`, in ticks (50 ms each): 2 s.
const THEME_SHOWN: u64 = 40;
const GAP: usize = 3;
/// After the box: " ⠋" while sending, " !" when the last write failed.
const ERR_W: usize = 2;
const MARK: &str = "▌ ";
const NO_MARK: &str = "  ";
/// Left-aligned partial blocks, by eighths filled (Unicode Block Elements, in every font).
const EIGHTHS: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];

/// Characters that depend on the font. `STANDARD` is in every monospace font; `NERD` needs a
/// Nerd Font (`DYUTI_NERD_FONT=1`). Nerd Font icons are followed by a space, since many
/// terminals draw them wider than one cell.
struct Glyphs {
    fill: &'static str,
    track: &'static str,
    /// Round ends for the bar, drawn in the colour of the bar cell next to them.
    caps: Option<(&'static str, &'static str)>,
    builtin: &'static str,
    ddc: &'static str,
    title: &'static str,
}

const STANDARD: Glyphs = Glyphs {
    fill: "█",
    track: "░",
    caps: None,
    builtin: "",
    ddc: "",
    title: "",
};

const NERD: Glyphs = Glyphs {
    fill: "█",
    track: "█",
    // Powerline extra: left and right half circles.
    caps: Some(("\u{e0b6}", "\u{e0b4}")),
    // Font Awesome laptop, desktop and sun, present in every Nerd Font version.
    builtin: "\u{f109} ",
    ddc: "\u{f108} ",
    title: "\u{f185} ",
};

/// `NERD` for a theme whose fill and track are the same colour (`plain`): a solid track would
/// hide the level, so the track is shaded and the ends are square.
const NERD_ONE_COLOUR: Glyphs = Glyphs {
    track: STANDARD.track,
    caps: None,
    ..NERD
};

fn glyphs(app: &App) -> &'static Glyphs {
    let t = theme::get(app.theme);
    match (app.nerd_font, t.fill == t.track) {
        (false, _) => &STANDARD,
        (true, false) => &NERD,
        (true, true) => &NERD_ONE_COLOUR,
    }
}

const KEYS: &[(&str, &str)] = &[
    ("↑↓", "select"),
    ("←→", "adjust"),
    ("⏎", "type"),
    ("a", "all"),
    ("m", "match"),
    ("u", "undo"),
    ("?", "keys"),
    ("q", "quit"),
];

/// The rest of the keys, shown under `KEYS` while the key list is open (`?`).
const MORE_KEYS: &[&[(&str, &str)]] = &[
    &[
        ("←→ hl", "±1"),
        ("⇧←→ HL", "±10"),
        ("jk", "select"),
        ("t", "theme"),
        ("r", "reload"),
        ("esc", "close"),
    ],
    // Separate entries, so the line wraps between them on a narrow terminal.
    &[
        ("mouse", "click card"),
        ("click/drag", "bar"),
        ("scroll", "±1"),
    ],
];

/// Width of `s` in terminal cells (CJK and other wide characters take two).
fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// The longest start of `s` that fits in `w` terminal cells. It ends between grapheme clusters
/// and is measured as a whole string, as `width` measures it, so an emoji with its variation
/// selector (two cells together, one and zero apart) is never split or undercounted.
fn fit(s: &str, w: usize) -> &str {
    let mut end = 0;
    for (i, g) in s.grapheme_indices(true) {
        let next = i + g.len();
        if width(&s[..next]) > w {
            break;
        }
        end = next;
    }
    &s[..end]
}

fn fg(c: ratatui::style::Color) -> Style {
    Style::default().fg(c)
}

/// Secondary text: the theme's muted colour, dimmed, so it stays readable on any terminal
/// palette (`starship` uses the terminal's own text colour).
fn muted(t: &Theme) -> Style {
    fg(t.muted).add_modifier(Modifier::DIM)
}

/// `left` and `right` on one line, `right` pushed to column `w`.
fn spread<'a>(mut left: Vec<Span<'a>>, right: Vec<Span<'a>>, w: usize) -> Line<'a> {
    let used: usize = left.iter().chain(&right).map(|s| width(&s.content)).sum();
    left.push(Span::raw(" ".repeat(w.saturating_sub(used).max(1))));
    left.extend(right);
    Line::from(left)
}

/// A card's name line: `mark`, `icon` and `name` on the left, and on the right the first of
/// `rights` that fits in `w` columns. When none fits, the last one is used and the name is cut
/// with '…', keeping a space before the right text. When not even a '…' fits beside the last
/// one, the right text is dropped, so it is never cut mid-word.
fn head_line<'a>(
    mark: Span<'a>,
    icon: Span<'a>,
    name: Span<'a>,
    mut rights: Vec<Vec<Span<'a>>>,
    w: usize,
) -> Line<'a> {
    let room = |right: &[Span]| {
        let right_w: usize = right.iter().map(Span::width).sum();
        let gap = usize::from(!right.is_empty());
        w.saturating_sub(mark.width() + icon.width() + gap + right_w)
    };
    let mut last = rights.pop().unwrap_or_default();
    if let Some(right) = rights.into_iter().find(|r| name.width() <= room(r)) {
        return spread(vec![mark, icon, name], right, w);
    }
    if name.width() > room(&last) && room(&last) == 0 {
        last = Vec::new();
    }
    let name = if name.width() <= room(&last) {
        name
    } else {
        let short = format!("{}…", fit(&name.content, room(&last).saturating_sub(1)));
        Span::styled(short, name.style)
    };
    spread(vec![mark, icon, name], last, w)
}

/// Braille spinner frames, for reads and writes still on their way.
const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn spinner(app: &App) -> &'static str {
    // One tick is 50 ms; one frame per two ticks.
    SPIN[(app.tick / 2 % SPIN.len() as u64) as usize]
}

const EDIT_KEYS: &[(&str, &str)] = &[
    ("0-9", "type"),
    ("⏎", "set"),
    ("⌫", "delete"),
    ("esc", "cancel"),
];

/// Cells the value needs when not typing: "100%".
const VALUE_W: usize = 4;

/// How a bar row's `w` columns are shared: marker, bar (with its caps), gap, value column and
/// the spinner or `!` after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BarLayout {
    /// Whether the round caps are drawn (dropped with the bar).
    caps: bool,
    /// Width of the bar's cells, not counting its round caps. 0 on a very narrow terminal.
    bar: usize,
    gap: usize,
    /// Width of the value column; the value is right-aligned in it.
    field: usize,
}

/// The bar row's layout at width `w`, with the value box open when `editing`. On a narrow
/// terminal the room goes, in this order: the bar down to one cell, the value column's padding,
/// the gap, then the bar itself. The value, the marker and the spinner or `!` are never cut
/// (unless `w` is smaller than they are together).
fn bar_layout(w: usize, g: &Glyphs, editing: bool) -> BarLayout {
    let caps_w = if g.caps.is_some() { 2 } else { 0 };
    let value_w = if editing { BOX_W } else { VALUE_W };
    // For the caps, bar, gap and value column.
    let room = w.saturating_sub(width(MARK) + ERR_W);
    let caps = g.caps.is_some();
    if room > caps_w + GAP + BOX_W {
        let bar = room - caps_w - GAP - BOX_W;
        return BarLayout {
            caps,
            bar,
            gap: GAP,
            field: BOX_W,
        };
    }
    if room >= caps_w + 1 + GAP + value_w {
        let field = room - caps_w - 1 - GAP;
        return BarLayout {
            caps,
            bar: 1,
            gap: GAP,
            field,
        };
    }
    if room > caps_w + 1 + value_w {
        let gap = room - caps_w - 1 - value_w;
        return BarLayout {
            caps,
            bar: 1,
            gap,
            field: value_w,
        };
    }
    BarLayout {
        caps: false,
        bar: 0,
        gap: 0,
        field: room.max(value_w),
    }
}

/// Width of a bar's cells when the value box is closed, not counting its round caps.
#[cfg(test)]
fn bar_width(w: usize, g: &Glyphs) -> usize {
    bar_layout(w, g, false).bar
}

fn card<'a>(app: &App, i: usize, r: &'a Row, t: &Theme, w: usize) -> Vec<Line<'a>> {
    let g = glyphs(app);
    let sel = i == app.selected;
    // In all mode every known display moves with the selected one, so each gets a (dim) marker.
    let moves_too = app.all_mode && matches!(r.level, Level::Known(_));
    let mark = if sel {
        Span::styled(MARK, fg(t.accent))
    } else if moves_too {
        Span::styled(MARK, fg(t.accent).add_modifier(Modifier::DIM))
    } else {
        Span::raw(NO_MARK)
    };

    let name = if sel {
        Span::styled(
            r.info.name.as_str(),
            Style::default().add_modifier(Modifier::BOLD),
        )
    } else {
        Span::raw(r.info.name.as_str())
    };
    // The kind takes its colour only on the selected card; elsewhere it is secondary text.
    let (icon, label, colour) = match r.info.kind {
        // How dyuti controls it: Apple's DisplayServices for the built-in panel, DDC/CI for
        // external monitors.
        Kind::Builtin => (g.builtin, "DisplayServices", t.builtin),
        Kind::Ddc => (g.ddc, "DDC/CI", t.ddc),
    };
    let kind_style = if sel { fg(colour) } else { muted(t) };
    let kind = Span::styled(label, kind_style);
    // On a narrow terminal the kind goes first, then "auto-brightness on" becomes "auto".
    let rights = if r.auto_brightness == Some(true) {
        // Why the built-in may move by itself: macOS automatic brightness.
        let auto = |s| Span::styled(s, fg(t.badge));
        vec![
            vec![
                auto("auto-brightness on"),
                Span::styled(" · ", muted(t)),
                kind,
            ],
            vec![auto("auto-brightness on")],
            vec![auto("auto")],
        ]
    } else {
        vec![vec![kind], vec![]]
    };
    let head = head_line(
        mark.clone(),
        Span::styled(icon, kind_style),
        name,
        rights,
        w,
    );

    let editing = sel && app.editing;
    let layout = bar_layout(w, g, editing);
    let bar_w = layout.bar;
    let caps = if layout.caps { g.caps } else { None };
    // In eighths of a cell, so every 1% step moves the bar even when a cell is worth >1%.
    let eighths = match r.level {
        Level::Known(p) => (usize::from(p.get()) * bar_w * 8 + 50) / 100,
        _ => 0,
    };
    let (fill, part) = (eighths / 8, eighths % 8);
    // Unselected bars are the same colour, dimmed, so every card reads as one family.
    let fill_style = if sel {
        fg(t.fill)
    } else {
        fg(t.fill).add_modifier(Modifier::DIM)
    };
    // While typing, an open box; otherwise just the value, right-aligned to where the box ends.
    let field = if editing {
        format!("{:<4}", format!("{}▏", app.typed))
    } else {
        let v = match r.level {
            Level::Known(p) => format!("{}%", p.get()),
            Level::Unknown => "?".to_owned(),
            Level::Loading => spinner(app).to_owned(),
        };
        format!("{v:>0$}", layout.field)
    };
    let bracket = muted(t);
    let field_style = if editing {
        Style::default()
            .bg(t.accent)
            .fg(t.on_accent)
            .add_modifier(Modifier::BOLD)
    } else if sel {
        fg(t.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    // After the box: a spinner while a value is on its way to the display, `!` if it failed.
    let after = if r.sending.is_some() {
        Span::styled(format!(" {}", spinner(app)), muted(t))
    } else if r.error.is_some() {
        Span::styled(" !", fg(t.error).add_modifier(Modifier::BOLD))
    } else {
        Span::raw("  ")
    };
    let mut spans = vec![mark];
    if let Some((left, _)) = caps {
        let s = if eighths > 0 { fill_style } else { fg(t.track) };
        spans.push(Span::styled(left, s));
    }
    spans.push(Span::styled(g.fill.repeat(fill), fill_style));
    if part > 0 {
        // The cell where the fill ends: a left-aligned partial block on the track colour.
        // Only on a solid track: beside a shaded track the rest of the cell is left on the
        // terminal's background, like the shaded cells, so no solid chunk shows there.
        let part_style = if g.track == g.fill {
            fill_style.bg(t.track)
        } else {
            fill_style
        };
        spans.push(Span::styled(EIGHTHS[part], part_style));
    }
    let track = bar_w - fill - usize::from(part > 0);
    spans.push(Span::styled(g.track.repeat(track), fg(t.track)));
    if let Some((_, right)) = caps {
        let s = if fill == bar_w {
            fill_style
        } else {
            fg(t.track)
        };
        spans.push(Span::styled(right, s));
    }
    spans.push(Span::raw(" ".repeat(layout.gap)));
    if editing {
        spans.extend([
            Span::styled("[ ", bracket),
            Span::styled(field, field_style),
            Span::styled("] %", bracket),
        ]);
    } else {
        spans.push(Span::styled(field, field_style));
    }
    spans.push(after);
    let mut lines = vec![head, Line::from(spans)];
    // Why the last write or the first read failed; a write error is newer, so it wins.
    let failed = match (&r.error, &r.read_error) {
        (Some(e), _) => Some(format!("write failed: {e}")),
        (None, Some(e)) => Some(format!("read failed: {e}")),
        (None, None) => None,
    };
    if let Some(text) = failed {
        let text = fit(&text, w.saturating_sub(width(NO_MARK))).to_owned();
        lines.push(Line::from(vec![
            Span::raw(NO_MARK),
            // Bold, so it stands out even without colour.
            Span::styled(text, fg(t.error).add_modifier(Modifier::BOLD)),
        ]));
    }
    // While macOS adjusts this display, one line is kept for the tip, blank when a change
    // would not reach it, so the cards below never move.
    if r.auto_brightness == Some(true) {
        let tip = if app.auto_tip_on(i) {
            Span::styled(AUTO_TIP, fg(t.badge))
        } else {
            Span::raw("")
        };
        // Cut with '…' on a narrow terminal.
        lines.push(cut(vec![Span::raw(NO_MARK), tip], w));
    }
    lines
}

/// Cuts `spans` to `w` columns, ending with '…' when something was cut.
fn cut<'a>(spans: Vec<Span<'a>>, w: usize) -> Line<'a> {
    let line = Line::from(spans);
    if line.width() <= w {
        return line;
    }
    let mut out = Vec::new();
    // Room for the '…'.
    let mut left = w.saturating_sub(1);
    for s in line.spans {
        // Cut between grapheme clusters, counting cells the way `width` does.
        let text = fit(&s.content, left).to_owned();
        left -= width(&text);
        let short = text.len() < s.content.len();
        out.push(Span::styled(text, s.style));
        if short {
            out.push(Span::styled("…", s.style));
            break;
        }
    }
    Line::from(out)
}

/// The ALL badge, then an error if there is one, else what all mode does and any tip.
/// Cut to `w` columns.
fn status<'a>(app: &'a App, t: &Theme, w: usize) -> Line<'a> {
    let mut spans = vec![Span::raw(NO_MARK)];
    if app.all_mode {
        spans.push(Span::styled(
            " ALL ",
            Style::default()
                .bg(t.badge)
                .fg(t.on_accent)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
    }
    // The texts after the badge, joined with " · ".
    let mut parts = Vec::new();
    if let Some(s) = &app.status {
        // An error wins over tips. Bold, so it stands out even without colour.
        parts.push(Span::styled(
            s.as_str(),
            fg(t.error).add_modifier(Modifier::BOLD),
        ));
    } else {
        if app.all_mode {
            parts.push(Span::styled("displays move together", muted(t)));
        }
        if let Some(h) = app.visible_hint() {
            parts.push(Span::styled(h, fg(t.badge)));
        }
    }
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", muted(t)));
        }
        spans.push(p);
    }
    cut(spans, w)
}

/// Keys and what they do, wrapped onto more lines when they do not fit in `w` columns. An entry
/// too wide for a line of its own is cut with '…'.
fn key_lines(keys: &[(&'static str, &'static str)], t: &Theme, w: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut spans = vec![Span::raw(NO_MARK)];
    let mut used = width(NO_MARK);
    for (key, what) in keys {
        let item = width(key) + 1 + width(what);
        // The first entry on a line always goes on it, so a very narrow terminal still shows it.
        if spans.len() > 1 && used + 2 + item > w {
            lines.push(cut(
                std::mem::replace(&mut spans, vec![Span::raw(NO_MARK)]),
                w,
            ));
            used = width(NO_MARK);
        }
        if spans.len() > 1 {
            spans.push(Span::raw("  "));
            used += 2;
        }
        spans.push(Span::styled(
            *key,
            Style::default().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(format!(" {what}"), muted(t)));
        used += item;
    }
    lines.push(cut(spans, w));
    lines
}

/// Key help for what the user is doing: typing a value, or everything else, plus the full
/// list while it is open (`?`).
fn help(app: &App, t: &Theme, w: usize) -> Vec<Line<'static>> {
    if app.editing {
        return key_lines(EDIT_KEYS, t, w);
    }
    // While the full list is open, `?` hides it again.
    let keys: Vec<_> = KEYS
        .iter()
        .map(|&(k, what)| match k {
            "?" if app.show_keys => (k, "less"),
            _ => (k, what),
        })
        .collect();
    let mut lines = key_lines(&keys, t, w);
    if app.show_keys {
        lines.extend(MORE_KEYS.iter().flat_map(|k| key_lines(k, t, w)));
    }
    lines
}

/// Where each card sits, in lines from the top of the content.
struct CardPos {
    top: usize,
    bar: usize,
    bottom: usize,
}

fn content<'a>(app: &'a App, w: usize) -> (Vec<Line<'a>>, Vec<CardPos>) {
    let t = theme::get(app.theme);
    let title = vec![
        Span::raw(NO_MARK),
        Span::styled(glyphs(app).title, fg(t.badge)),
        Span::styled("dyuti", Style::default().add_modifier(Modifier::BOLD)),
    ];
    // The theme's name, for a moment after `t` changes it.
    let mut theme_name = match app.theme_shown_at {
        Some(at) if app.tick.saturating_sub(at) < THEME_SHOWN => {
            vec![Span::styled(format!("theme: {}", t.name), muted(t))]
        }
        _ => vec![],
    };
    // Dropped whole, never cut mid-word, when it does not fit beside the title with a space.
    let used: usize = title.iter().chain(&theme_name).map(Span::width).sum();
    if !theme_name.is_empty() && used + 1 > w {
        theme_name.clear();
    }
    let mut lines = vec![spread(title, theme_name, w), Line::default()];
    if app.rows.is_empty() {
        // Cut with '…' on a narrow terminal.
        lines.push(cut(
            vec![Span::styled(
                "  no displays found · press r to reload",
                muted(t),
            )],
            w,
        ));
        lines.push(Line::default());
    }
    let mut cards = Vec::new();
    for (i, r) in app.rows.iter().enumerate() {
        let top = lines.len();
        let c = card(app, i, r, t, w);
        let bottom = top + c.len() - 1;
        lines.extend(c);
        lines.push(Line::default());
        cards.push(CardPos {
            top,
            bar: top + 1,
            bottom,
        });
    }
    lines.push(status(app, t, w));
    lines.push(Line::default());
    lines.extend(help(app, t, w));
    (lines, cards)
}

/// The content's rectangle: centred across, and down when the terminal is taller than it,
/// with at least one blank row above. When the content does not fit, it starts at the top row.
fn place(area: Rect, lines: usize) -> Rect {
    let w = area.width.min(MAX_WIDTH);
    let h = u16::try_from(lines).unwrap_or(u16::MAX);
    let top = if area.height > h {
        ((area.height - h) / 2).max(1)
    } else {
        0
    };
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + top,
        width: w,
        height: area.height - top,
    }
}

/// The laid-out content for `area`: what `render` draws and `hit` and `bar_value` read.
struct View<'a> {
    w: usize,
    lines: Vec<Line<'a>>,
    cards: Vec<CardPos>,
    rect: Rect,
    /// Content lines scrolled off the top, so the selected card is in view.
    offset: usize,
}

fn view(area: Rect, app: &App) -> View<'_> {
    let w = usize::from(area.width.min(MAX_WIDTH));
    let (lines, cards) = content(app, w);
    let rect = place(area, lines.len());
    let offset = scroll(&cards, app.selected, lines.len(), usize::from(rect.height));
    View {
        w,
        lines,
        cards,
        rect,
        offset,
    }
}

/// How many content lines to scroll off the top so the selected card is whole in `visible`
/// rows: none while everything fits, else as few as keep the card's last line in view, but
/// never past its first line (a card taller than the terminal shows from its name).
fn scroll(cards: &[CardPos], selected: usize, lines: usize, visible: usize) -> usize {
    if lines <= visible {
        return 0;
    }
    cards
        .get(selected)
        .map_or(0, |c| (c.bottom + 1).saturating_sub(visible).min(c.top))
}

pub fn render(frame: &mut Frame, app: &App) {
    let v = view(frame.area(), app);
    let offset = u16::try_from(v.offset).unwrap_or(u16::MAX);
    frame.render_widget(Paragraph::new(v.lines).scroll((offset, 0)), v.rect);
}

/// What a mouse position points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Somewhere on a card, outside its bar.
    Card(usize),
    /// On a card's bar, at this value.
    Bar(usize, Percent),
}

/// The bar row layout of card `i`: its value box is open while it is selected and typing.
fn row_layout(app: &App, i: usize, w: usize) -> BarLayout {
    bar_layout(w, glyphs(app), i == app.selected && app.editing)
}

/// Maps a mouse position (terminal column and row) to a card or a bar value, using the same
/// layout (and scroll) as `render`.
pub fn hit(area: Rect, app: &App, col: u16, row: u16) -> Option<Hit> {
    let v = view(area, app);
    let rect = v.rect;
    if col < rect.x || col >= rect.x + rect.width || row < rect.y || row >= rect.y + rect.height {
        return None;
    }
    let line = usize::from(row - rect.y) + v.offset;
    let (i, pos) = v
        .cards
        .iter()
        .enumerate()
        .find(|(_, c)| (c.top..=c.bottom).contains(&line))?;
    if line != pos.bar {
        return Some(Hit::Card(i));
    }
    let layout = row_layout(app, i, v.w);
    let caps = usize::from(layout.caps);
    let x = usize::from(col - rect.x);
    let end = width(MARK) + caps + layout.bar + caps;
    // No bar on a very narrow terminal: the whole row is the card.
    if layout.bar == 0 || x >= end {
        return Some(Hit::Card(i));
    }
    Some(Hit::Bar(i, value_at(x, layout)))
}

/// The value at column `x` of the content on a bar row laid out as `layout`.
fn value_at(x: usize, layout: BarLayout) -> Percent {
    let bar_w = layout.bar;
    let start = width(MARK) + usize::from(layout.caps);
    // First cell is 0%, last cell is 100%; the marker and left cap count as 0%, anything
    // right of the bar as 100%. A one-cell bar (very narrow terminal) is all last cell.
    if x < start {
        return Percent::clamped(0);
    }
    // No bar at all: anything right of the marker is 100%.
    let cell = (x - start).min(bar_w.saturating_sub(1));
    if cell + 1 >= bar_w {
        return Percent::clamped(100);
    }
    let span = bar_w - 1;
    let v = (cell * 100 + span / 2) / span;
    Percent::clamped(v as i64)
}

/// The value a drag on `row`'s bar points at when the pointer is at terminal column `col`,
/// whatever line it is on: left of the bar is 0%, right of it 100%. Uses the same layout as
/// `hit`. `None` when there is no such row.
pub fn bar_value(area: Rect, app: &App, row: usize, col: u16) -> Option<Percent> {
    if row >= app.rows.len() {
        return None;
    }
    let v = view(area, app);
    let x = usize::from(col.saturating_sub(v.rect.x));
    Some(value_at(x, row_layout(app, row, v.w)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DisplayInfo, Percent};
    use crate::tui::app::{Effect, Key};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::style::Color;

    fn draw(app: &App, w: u16, h: u16) -> Buffer {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| render(f, app)).unwrap();
        t.backend().buffer().clone()
    }

    fn lines(buf: &Buffer) -> Vec<String> {
        let a = buf.area;
        (0..a.height)
            .map(|y| {
                (0..a.width)
                    .map(|x| buf[(x, y)].symbol().to_owned())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    fn screen(app: &App) -> Vec<String> {
        lines(&draw(app, 78, 14))
    }

    fn find(s: &[String], needle: &str) -> usize {
        s.iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not on screen:\n{}", s.join("\n")))
    }

    fn app() -> App {
        let mut a = App::new(vec![
            DisplayInfo {
                id: "B".into(),
                index: 1,
                name: "Built-in Display".into(),
                kind: Kind::Builtin,
            },
            DisplayInfo {
                id: "L".into(),
                index: 2,
                name: "External Monitor".into(),
                kind: Kind::Ddc,
            },
        ]);
        a.on_read(0, Ok(Percent::new(62).unwrap()));
        a
    }

    #[test]
    fn cards_with_gap_bar_and_value_box() {
        let s = screen(&app());
        let b = find(&s, "Built-in Display");
        assert!(s[b].starts_with("▌ Built-in Display") && s[b].ends_with("DisplayServices"));
        assert!(s[b + 1].starts_with("▌ █") && s[b + 1].contains('░'));
        // The value alone, no box, while nothing is being typed.
        assert!(s[b + 1].ends_with(" 62%") && !s[b + 1].contains('['));
        // A blank line between the two cards.
        assert_eq!(s[b + 2], "");
        assert!(s[b + 3].starts_with("  External Monitor") && s[b + 3].ends_with("DDC/CI"));
        assert!(s[b + 4].ends_with(" ⠋") && !s[b + 4].contains('█'));
        assert!(s[find(&s, "select")].contains("q quit"));
        // The header is just the name until `t` is pressed.
        assert_eq!(s[find(&s, "dyuti")].trim(), "dyuti");
    }

    #[test]
    fn selection_moves_the_marker_not_reverse_video() {
        let mut a = app();
        a.on_key(Key::Down);
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        let ext = find(&s, "External Monitor");
        assert!(s[ext].starts_with("▌ External"));
        assert!(s[find(&s, "Built-in")].starts_with("  Built-in"));
        let t = theme::get(0);
        assert_eq!(buf[(0, ext as u16)].fg, t.accent);
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                assert!(!buf[(x, y)].modifier.contains(Modifier::REVERSED));
            }
        }
    }

    #[test]
    fn value_box_opens_for_typing() {
        let mut a = app();
        a.on_key(Key::Enter);
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        let bar = find(&s, "Built-in") + 1;
        assert!(s[bar].ends_with("[ ▏   ] %"), "{}", s[bar]);
        assert!(s[find(&s, "esc cancel")].contains("⏎ set"));
        // The open field is drawn on the accent colour.
        let x = s[bar].chars().count() as u16 - 7;
        assert_eq!(buf[(x, bar as u16)].bg, theme::get(0).accent);
        a.on_key(Key::Digit(7));
        let s = screen(&a);
        assert!(s[bar].ends_with("[ 7▏  ] %"), "{}", s[bar]);
    }

    #[test]
    fn bar_fill_proportional() {
        let mut a = app();
        a.on_read(1, Ok(Percent::new(100).unwrap()));
        let s = screen(&a);
        let ext = find(&s, "External Monitor") + 1;
        assert!(s[ext].contains('█') && !s[ext].contains('░'));
        a.selected = 1;
        for _ in 0..10 {
            a.on_key(Key::BigLeft);
        }
        let s = screen(&a);
        assert!(s[ext].contains("  0%") && !s[ext].contains('█'));
    }

    #[test]
    fn unknown_and_error_on_the_card() {
        let mut a = app();
        a.on_read(1, Err("bad".into()));
        let id = a.write_id(1);
        a.on_write_result(1, id, Err("unreachable: gone".into()));
        let s = lines(&draw(&a, 78, 16));
        let ext = find(&s, "External Monitor");
        assert!(s[ext + 1].ends_with(" ? !"));
        assert_eq!(s[ext + 2].trim(), "write failed: unreachable: gone");
    }

    #[test]
    fn read_failure_on_the_card_until_a_read_succeeds() {
        let mut a = app();
        a.on_read(1, Err("no DDC reply".into()));
        let area = Rect::new(0, 0, 78, 16);
        let buf = draw(&a, 78, 16);
        let s = lines(&buf);
        let ext = find(&s, "External Monitor");
        assert!(s[ext + 1].ends_with(" ?"));
        assert_eq!(s[ext + 2].trim(), "read failed: no DDC reply");
        let x = s[ext + 2].find("read").unwrap() as u16;
        assert_eq!(buf[(x, ext as u16 + 2)].fg, theme::get(0).error);
        // The extra line is part of the card for the mouse.
        assert_eq!(hit(area, &a, 5, ext as u16 + 2), Some(Hit::Card(1)));
        // A write error is shown instead of the read error.
        let id = a.write_id(1);
        a.on_write_result(1, id, Err("gone".into()));
        let s = lines(&draw(&a, 78, 16));
        assert_eq!(s[ext + 2].trim(), "write failed: gone");
        a.rows[1].error = None;
        // DDC: the value shows once two reads agree, and the line goes away.
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        let s = lines(&draw(&a, 78, 16));
        assert!(!s.concat().contains("read failed"));
    }

    #[test]
    fn all_mode_marks_every_card_that_moves() {
        let mut a = app();
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        a.on_key(Key::ToggleAll);
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        let ext = find(&s, "External Monitor");
        assert!(s[ext].starts_with("▌ External"));
        assert!(buf[(0, ext as u16)].modifier.contains(Modifier::DIM));
        assert!(s[find(&s, " ALL ")].contains("displays move together"));
        // An unknown display does not move, so it gets no marker.
        a.rows[1].level = Level::Unknown;
        let s = screen(&a);
        assert!(s[find(&s, "External Monitor")].starts_with("  External"));
    }

    #[test]
    fn spinner_while_a_value_is_on_its_way() {
        let mut a = app();
        a.on_key(Key::Right);
        let s = screen(&a);
        let bar = find(&s, "Built-in") + 1;
        assert!(s[bar].ends_with(" 63% ⠋"), "{}", s[bar]);
        a.tick = 2;
        assert!(screen(&a)[bar].ends_with(" 63% ⠙"));
        let id = a.write_id(0);
        a.on_write_result(0, id, Ok(Percent::new(63).unwrap()));
        assert!(screen(&a)[bar].ends_with(" 63%"));
    }

    #[test]
    fn help_follows_what_the_user_is_doing() {
        let mut a = app();
        let s = screen(&a);
        let h = find(&s, "select");
        assert!(s[h].contains("←→ adjust") && s[h].contains("? keys"));
        assert!(!s.concat().contains("t theme"));
        a.on_key(Key::Enter);
        let s = screen(&a);
        let h = find(&s, "cancel");
        assert!(s[h].contains("⏎ set") && s[h].contains("⌫ delete") && !s[h].contains("select"));
    }

    #[test]
    fn help_wraps_on_a_narrow_terminal() {
        let s = lines(&draw(&app(), 50, 16));
        let h = find(&s, "select");
        // Nothing is cut off: the line breaks between entries, and `q quit` is still shown.
        assert!(s[h + 1].contains("q quit"), "{}", s.join("\n"));
        assert!(!s[h].contains("q quit"), "{}", s[h]);
        // Every entry shows whole, on one of the two lines: none is split across them.
        for (key, what) in KEYS {
            let entry = format!("{key} {what}");
            let on = [&s[h], &s[h + 1]]
                .iter()
                .filter(|l| l.contains(&entry))
                .count();
            assert_eq!(on, 1, "{entry:?} in:\n{}\n{}", s[h], s[h + 1]);
        }
        assert!(s[h + 1].starts_with("  ") && !s[h + 1].starts_with("   "));
    }

    #[test]
    fn key_list_wraps_mouse_actions_at_40_columns() {
        let mut a = app();
        a.on_key(Key::Help);
        let s = lines(&draw(&a, 40, 30));
        let m = find(&s, "mouse click card");
        // Every mouse action shows whole, the line wrapping between them.
        assert!(
            s[m].contains("mouse click card  click/drag bar"),
            "{}",
            s.join("\n")
        );
        assert!(s[m + 1].contains("scroll ±1"), "{}", s.join("\n"));
        let rest = s[m..].concat();
        for action in ["mouse click card", "click/drag bar", "scroll ±1"] {
            assert!(
                rest.contains(action),
                "{action:?} missing:\n{}",
                s.join("\n")
            );
        }
        assert!(!rest.contains('…'), "{}", s.join("\n"));
    }

    #[test]
    fn key_entry_too_wide_for_a_line_is_cut_with_ellipsis() {
        let t = theme::get(0);
        let l = key_lines(&[("mouse", "click card · click/drag bar")], t, 20);
        assert_eq!(l.len(), 1);
        assert!(l[0].width() <= 20);
        let text: String = l[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.ends_with('…'), "{text:?}");
    }

    #[test]
    fn question_mark_shows_every_key() {
        let mut a = app();
        a.on_key(Key::Help);
        let s = lines(&draw(&a, 78, 18));
        let h = find(&s, "? less");
        assert!(s[h].contains("m match"));
        assert!(s[h + 1].contains("←→ hl ±1") && s[h + 1].contains("⇧←→ HL ±10"));
        assert!(s[h + 1].contains("jk select") && s[h + 1].contains("t theme"));
        assert!(!s[h + 1].contains("move"));
        assert!(s[h + 2].contains("mouse click card  click/drag bar  scroll ±1"));
        // Esc closes the list instead of quitting; then it quits.
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        let s = lines(&draw(&a, 78, 18));
        assert!(!s.concat().contains("t theme") && s.concat().contains("? keys"));
        assert_eq!(a.on_key(Key::Esc), Effect::Quit);
    }

    #[test]
    fn centred_on_a_tall_terminal() {
        let s = lines(&draw(&app(), 78, 40));
        let top = find(&s, "dyuti");
        let bottom = find(&s, "q quit");
        let below = 40 - 1 - bottom;
        assert!(top.abs_diff(below) <= 1, "top {top}, below {below}");
    }

    #[test]
    fn hit_maps_bar_cells_to_values() {
        let a = app();
        let area = Rect::new(0, 0, 78, 14);
        let s = screen(&a);
        let bar = find(&s, "Built-in") + 1;
        let (y, n) = (bar as u16, find(&s, "External Monitor") as u16);
        let first = width(MARK) as u16;
        let last = first + bar_width(78, &STANDARD) as u16 - 1;
        let pct = |v| Some(Hit::Bar(0, Percent::new(v).unwrap()));
        assert_eq!(hit(area, &a, first, y), pct(0));
        assert_eq!(hit(area, &a, 0, y), pct(0));
        assert_eq!(hit(area, &a, last, y), pct(100));
        let Some(Hit::Bar(0, mid)) = hit(area, &a, (first + last) / 2, y) else {
            panic!("middle of the bar is not a bar hit");
        };
        assert!((49..=51).contains(&mid.get()), "{mid:?}");
        // Past the bar (the value box) and the name line: the card, not a value.
        assert_eq!(hit(area, &a, 75, y), Some(Hit::Card(0)));
        assert_eq!(hit(area, &a, 5, n), Some(Hit::Card(1)));
        // The header and the help line hit nothing.
        assert_eq!(hit(area, &a, 5, find(&s, "dyuti") as u16), None);
        assert_eq!(hit(area, &a, 5, find(&s, "q quit") as u16), None);
    }

    #[test]
    fn bar_value_follows_the_column_only() {
        for nerd in [false, true] {
            let mut a = app();
            a.nerd_font = nerd;
            // Wider than the content, so the content is centred with a margin.
            let area = Rect::new(0, 0, 100, 14);
            let s = lines(&draw(&a, 100, 14));
            let y = find(&s, "Built-in") as u16 + 1;
            let pct = |v| Some(Percent::new(v).unwrap());
            // Every column of the bar line agrees with `hit`.
            for col in 0..100 {
                if let Some(Hit::Bar(0, v)) = hit(area, &a, col, y) {
                    assert_eq!(bar_value(area, &a, 0, col), Some(v), "col {col}");
                }
            }
            // Past either end, in the margin or the value column: 0% and 100%.
            assert_eq!(bar_value(area, &a, 0, 0), pct(0));
            assert_eq!(bar_value(area, &a, 0, 99), pct(100));
            assert_eq!(bar_value(area, &a, 1, 99), pct(100));
            assert_eq!(bar_value(area, &a, 2, 50), None);
        }
    }

    #[test]
    fn theme_key_cycles_and_wraps() {
        let mut a = app();
        // The order is fixed by the spec, not taken from `THEMES`.
        let names: Vec<_> = theme::THEMES.iter().map(|t| t.name).collect();
        assert_eq!(names, ["starship", "cyan", "amber", "violet", "plain"]);
        for name in ["cyan", "amber", "violet", "plain"] {
            a.on_key(Key::Theme);
            assert!(screen(&a)[1].ends_with(&format!("theme: {name}")));
        }
        a.on_key(Key::Theme);
        assert!(screen(&a)[1].ends_with("theme: starship"));
        // The name goes away after about two seconds.
        a.tick += THEME_SHOWN;
        assert_eq!(screen(&a)[1].trim(), "dyuti");
    }

    #[test]
    fn colour_roles() {
        let mut a = app();
        a.on_read(1, Ok(Percent::new(45).unwrap()));
        let t = theme::get(0);
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        // The cell where `needle` first starts on line `y`.
        let at = |y: usize, needle: &str| {
            &buf[(
                s[y][..s[y].find(needle).unwrap()].chars().count() as u16,
                y as u16,
            )]
        };
        let b = find(&s, "Built-in Display");
        let ext = find(&s, "External Monitor");
        // Selected: accent marker and value, kind in its own colour.
        assert_eq!(at(b, "▌").fg, t.accent);
        assert_eq!(at(b + 1, "62").fg, t.accent);
        assert!(at(b + 1, "62").modifier.contains(Modifier::BOLD));
        assert!(!at(ext + 1, "45").modifier.contains(Modifier::BOLD));
        // Only the selected card's name is bold.
        assert!(at(b, "Built-in").modifier.contains(Modifier::BOLD));
        assert!(!at(ext, "External").modifier.contains(Modifier::BOLD));
        assert_eq!(at(b, "DisplayServices").fg, t.builtin);
        // Unselected: kind is secondary; bar is the same colour, dimmed.
        // Secondary text is the theme's muted colour (the terminal's own here), dimmed.
        assert_eq!(at(ext, "DDC/CI").fg, t.muted);
        assert_eq!(t.muted, Color::Reset);
        assert!(at(ext, "DDC/CI").modifier.contains(Modifier::DIM));
        assert!(
            at(find(&s, "select"), "select")
                .modifier
                .contains(Modifier::DIM)
        );
        let bar = at(ext + 1, "█");
        assert_eq!(bar.fg, t.fill);
        assert!(bar.modifier.contains(Modifier::DIM));
        assert!(!at(b + 1, "█").modifier.contains(Modifier::DIM));
        // Key letters are plain bold text, not the accent.
        let h = find(&s, "select");
        assert_ne!(at(h, "↑↓").fg, t.accent);
    }

    #[test]
    fn auto_brightness_shown_only_while_on() {
        let mut a = app();
        let s = screen(&a);
        assert!(!s.concat().contains("auto-brightness"));
        a.on_auto_brightness(0, Some(true));
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        let b = find(&s, "Built-in Display");
        assert!(
            s[b].ends_with("auto-brightness on · DisplayServices"),
            "{}",
            s[b]
        );
        let x = s[b][..s[b].find("auto-brightness").unwrap()]
            .chars()
            .count() as u16;
        assert_eq!(buf[(x, b as u16)].fg, theme::get(0).badge);
        a.on_auto_brightness(0, Some(false));
        assert!(!screen(&a).concat().contains("auto-brightness"));
    }

    #[test]
    fn auto_tip_under_the_card_keeps_its_line() {
        let mut a = app();
        let before = screen(&a);
        a.on_auto_brightness(0, Some(true));
        let buf = draw(&a, 78, 16);
        let s = lines(&buf);
        let bar = find(&s, "Built-in Display") + 1;
        let y = find(&s, "macOS may move this back");
        // Right under the built-in's bar, in the tip colour, and not in the status line.
        assert_eq!(y, bar + 1);
        assert!(s[y].contains("turn off auto-brightness in System Settings"));
        let x = s[y][..s[y].find("macOS").unwrap()].chars().count() as u16;
        assert_eq!(buf[(x, y as u16)].fg, theme::get(0).badge);
        assert_eq!(s.iter().filter(|l| l.contains("macOS may")).count(), 1);
        let ext = find(&s, "External Monitor");
        // Selecting the external monitor blanks the line but keeps it, so its card stays put.
        a.on_key(Key::Down);
        let s = lines(&draw(&a, 78, 16));
        assert!(!s.concat().contains("macOS may move"));
        assert_eq!(find(&s, "External Monitor"), ext);
        assert_eq!(s[y].trim(), "");
        // In all mode a change on the external monitor reaches the built-in too.
        a.on_key(Key::ToggleAll);
        let s = lines(&draw(&a, 78, 16));
        assert_eq!(find(&s, "macOS may move this back"), y);
        // Turned off: the line goes, and the layout is as before.
        a.on_key(Key::ToggleAll);
        a.on_key(Key::Up);
        a.on_auto_brightness(0, Some(false));
        assert_eq!(screen(&a), before);
    }

    #[test]
    fn auto_tip_comes_after_the_error_line() {
        let mut a = app();
        a.on_auto_brightness(0, Some(true));
        a.rows[0].read_error = Some("no reply".into());
        let s = lines(&draw(&a, 78, 16));
        let bar = find(&s, "Built-in Display") + 1;
        assert!(
            s[bar + 1].contains("read failed: no reply"),
            "{}",
            s[bar + 1]
        );
        assert!(
            s[bar + 2].contains("macOS may move this back"),
            "{}",
            s[bar + 2]
        );
        // Clicks on the extra lines still select the built-in, and the external monitor below still hits.
        let area = Rect::new(0, 0, 78, 16);
        assert_eq!(hit(area, &a, 5, bar as u16 + 2), Some(Hit::Card(0)));
        let ext = find(&s, "External Monitor");
        assert_eq!(hit(area, &a, 5, ext as u16), Some(Hit::Card(1)));
    }

    #[test]
    fn auto_tip_is_cut_on_a_narrow_terminal() {
        let mut a = app();
        a.on_auto_brightness(0, Some(true));
        let s = lines(&draw(&a, 40, 16));
        let y = find(&s, "macOS may move");
        assert!(s[y].trim_end().ends_with('…'), "{}", s[y]);
        // Cut right at the edge: the start of the tip that fits beside the '…'.
        assert_eq!(s[y], format!("  {}…", fit(AUTO_TIP, 40 - 2 - 1)));
        assert_eq!(width(&s[y]), 40);
    }

    #[test]
    fn status_error_wins_over_the_tip_and_is_bold() {
        let mut a = app();
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        a.on_key(Key::ToggleAll);
        a.on_key(Key::Match);
        let s = screen(&a);
        let y = find(&s, " ALL ");
        assert_eq!(
            s[y].trim(),
            "ALL  displays move together · every display set to 62%"
        );
        a.status = Some("bad value".into());
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        // Only the error after the badge, with a gap.
        assert_eq!(s[y].trim(), "ALL  bad value");
        let x = s[y][..s[y].find("bad").unwrap()].chars().count() as u16;
        let cell = &buf[(x, y as u16)];
        assert_eq!(cell.fg, theme::get(0).error);
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn status_cut_to_the_width() {
        let mut a = app();
        a.status = Some("x".repeat(100));
        let s = lines(&draw(&a, 40, 14));
        let y = find(&s, "xxx");
        assert!(s[y].ends_with('…'), "{}", s[y]);
        assert_eq!(s[y].chars().count(), 40);
    }

    #[test]
    fn card_error_is_bold() {
        let mut a = app();
        let id = a.write_id(1);
        a.on_write_result(1, id, Err("gone".into()));
        let buf = draw(&a, 78, 16);
        let s = lines(&buf);
        let y = find(&s, "write failed");
        let x = s[y][..s[y].find("write").unwrap()].chars().count() as u16;
        assert!(buf[(x, y as u16)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn every_percent_step_moves_the_bar() {
        for nerd in [false, true] {
            let mut a = app();
            a.nerd_font = nerd;
            let row = find(&screen(&a), "Built-in") + 1;
            // Only the marker, caps and bar cells, not the value after them.
            let caps = if nerd { 2 } else { 0 };
            let end = width(MARK) + caps + bar_width(78, glyphs(&a));
            let mut last = None;
            for v in 0..=100 {
                a.rows[0].level = Level::Known(Percent::new(v).unwrap());
                let line = screen(&a)[row].clone();
                let bar: String = line.chars().take(end).collect();
                assert!(!bar.contains('%'), "{bar}");
                assert_ne!(
                    Some(bar.clone()),
                    last,
                    "nerd={nerd}: {v}% looks like {}%",
                    v - 1
                );
                last = Some(bar);
            }
        }
    }

    #[test]
    fn nerd_font_glyphs_only_when_asked() {
        let mut a = app();
        let s = screen(&a);
        assert!(!s.concat().contains('\u{f109}') && !s.concat().contains('\u{e0b6}'));
        a.nerd_font = true;
        let s = screen(&a);
        let b = find(&s, "Built-in Display");
        assert!(s[b].starts_with("▌ \u{f109} Built-in Display"));
        assert!(s[b + 3].starts_with("  \u{f108} External Monitor"));
        // Pill bar: round caps, a solid track, same total width as the standard bar.
        assert!(s[b + 1].starts_with("▌ \u{e0b6}█") && s[b + 1].contains("█\u{e0b4}"));
        assert!(!s[b + 1].contains('░'));
        assert_eq!(
            s[b + 1].chars().count(),
            screen(&app())[b + 1].chars().count()
        );
        assert!(s[find(&s, "dyuti")].contains("\u{f185} dyuti"));
    }

    #[test]
    fn no_displays_and_narrow_terminal() {
        let a = App::new(vec![]);
        assert!(screen(&a).iter().any(|l| l.contains("no displays found")));
        // Very narrow: still draws without panicking.
        draw(&app(), 12, 6);
    }

    #[test]
    fn plain_theme_with_nerd_font_still_shows_the_level() {
        let mut a = app();
        a.nerd_font = true;
        a.theme = theme::find("plain").unwrap();
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        let y = find(&s, "Built-in Display") + 1;
        // Fill and track look different although both are the terminal's own colour.
        let first = width(MARK) as u16;
        let last = first + bar_width(78, glyphs(&a)) as u16 - 1;
        assert_eq!(buf[(first, y as u16)].symbol(), "█");
        assert_eq!(buf[(last, y as u16)].symbol(), "░");
        assert!(!s[y].contains('\u{e0b6}') && !s[y].contains('\u{e0b4}'));
        // Every column of the bar still maps to the value under it.
        let area = Rect::new(0, 0, 78, 14);
        assert_eq!(
            hit(area, &a, last, y as u16),
            Some(Hit::Bar(0, Percent::new(100).unwrap()))
        );
    }

    #[test]
    fn head_line_drops_the_kind_on_a_narrow_terminal() {
        let mut a = app();
        a.on_auto_brightness(0, Some(true));
        let s = lines(&draw(&a, 50, 16));
        let b = find(&s, "Built-in Display");
        assert!(s[b].ends_with(" auto-brightness on"), "{}", s[b]);
        assert!(!s[b].contains("DisplayServ") && !s[b].contains(" · "));
        assert_eq!(s[b].chars().count(), 50);
        // The other card still fits whole.
        assert!(s[find(&s, "External Monitor")].ends_with("DDC/CI"));
    }

    #[test]
    fn head_line_shortens_auto_then_cuts_the_name() {
        let mut a = app();
        a.on_auto_brightness(0, Some(true));
        a.rows[0].info.name = "Built-in Retina Display".into();
        let s = lines(&draw(&a, 40, 16));
        let b = find(&s, "Built-in Retina");
        assert!(
            s[b].ends_with(" auto") && !s[b].contains("auto-"),
            "{}",
            s[b]
        );
        assert!(s[b].contains("Built-in Retina Display "));
        assert_eq!(s[b].chars().count(), 40);
        a.rows[0].info.name = "Built-in Liquid Retina XDR Display".into();
        let s = lines(&draw(&a, 40, 16));
        let b = find(&s, "Built-in Liquid");
        assert!(s[b].ends_with("… auto"), "{}", s[b]);
        assert_eq!(s[b].chars().count(), 40);
        // Without auto-brightness the name is cut with nothing after it.
        a.on_auto_brightness(0, Some(false));
        let s = lines(&draw(&a, 30, 16));
        let b = find(&s, "Built-in Liquid");
        // The name takes every cell after the marker, the last one being the '…'.
        let name = "Built-in Liquid Retina XDR Display";
        assert_eq!(s[b], format!("▌ {}…", fit(name, 30 - 2 - 1)));
        assert_eq!(width(&s[b]), 30);
    }

    #[test]
    fn wide_characters_count_as_two_cells() {
        let mut a = app();
        a.rows[0].info.name = "内蔵ディスプレイ".into();
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        let y = find(&s, "内") as u16;
        // The kind still ends at the right edge.
        assert_eq!(buf[(77, y)].symbol(), "s");
        assert_eq!(buf[(78 - 15, y)].symbol(), "D");
        // Cutting text (names, error lines) counts cells too: no half a character.
        assert_eq!(fit("読み取り", 5), "読み");
        assert_eq!(width("読み取り"), 8);
    }

    #[test]
    fn emoji_with_a_variation_selector_counts_as_two_cells() {
        // U+2764 U+FE0F: two cells together, one and zero apart.
        let heart = "\u{2764}\u{fe0f}";
        let hearts = heart.repeat(3);
        assert_eq!(width(&hearts), 6);
        assert_eq!(fit(&hearts, 2), heart);
        assert_eq!(fit(&hearts, 3), heart);
        assert_eq!(fit(&hearts, 4), heart.repeat(2));
        // The status, tip and error lines are cut the same way.
        let line = cut(vec![Span::raw(hearts.as_str())], 4);
        assert_eq!(line.to_string(), format!("{heart}…"));
        assert!(line.width() <= 4);
        // Card names: `auto` is whole at the right edge, or not shown at all.
        for name in [
            heart.repeat(12),
            "内蔵ディスプレイ内蔵ディスプレイ".to_owned(),
        ] {
            for w in 4..=40usize {
                let mut a = app();
                a.on_auto_brightness(0, Some(true));
                a.rows[0].info.name = name.clone();
                let (lines, cards) = content(&a, w);
                let head = &lines[cards[0].top];
                let text = head.to_string().trim_end().to_owned();
                let ctx = format!("width={w}: {text:?}");
                assert!(width(&text) <= w, "{ctx}");
                if text.contains('…') {
                    let after = text.rsplit('…').next().unwrap();
                    // A wide first character that does not fit beside the '…' leaves padding.
                    assert!(
                        after.is_empty()
                            || (after.starts_with(' ') && after.trim_start() == "auto"),
                        "{ctx}"
                    );
                }
            }
        }
        // Drawn: at 29 and 30 columns `auto` ends at the right edge.
        for w in [29u16, 30] {
            let mut a = app();
            a.on_auto_brightness(0, Some(true));
            a.rows[0].info.name = heart.repeat(12);
            let buf = draw(&a, w, 30);
            let y = find(&lines(&buf), "▌") as u16;
            let end: String = (w - 5..w).map(|x| buf[(x, y)].symbol()).collect();
            assert_eq!(end, " auto", "width={w}");
        }
    }

    #[test]
    fn header_theme_name_is_dropped_whole_when_it_does_not_fit() {
        let mut a = app();
        a.on_key(Key::Theme);
        let name = theme::get(a.theme).name;
        // "  dyuti" (7), a space, then "theme: <name>".
        let fits = 7 + 1 + width(&format!("theme: {name}"));
        let header = |w: usize| content(&a, w).0[0].to_string();
        assert!(header(fits).ends_with(&format!("theme: {name}")));
        for w in 1..fits {
            assert_eq!(header(w).trim_end(), "  dyuti", "width={w}");
        }
        let s = lines(&draw(&a, 12, 10));
        assert_eq!(s[find(&s, "dyuti")].trim(), "dyuti");
    }

    #[test]
    fn no_displays_line_is_cut_with_an_ellipsis() {
        let a = App::new(vec![]);
        let s = lines(&draw(&a, 20, 12));
        let l = &s[find(&s, "no displays")];
        assert!(l.ends_with('…'), "{l:?}");
        assert!(width(l) <= 20);
        // Whole when it fits.
        assert!(screen(&a).iter().any(|l| l.ends_with("press r to reload")));
    }

    #[test]
    fn partial_bar_cell_matches_the_track() {
        // 62% on a 78-column layout ends part way into a cell.
        let partial = |a: &App| {
            let buf = draw(a, 78, 14);
            let y = find(&lines(&buf), "Built-in Display") as u16 + 1;
            // After the selection marker, which is also a partial block.
            (2..78)
                .map(|x| buf[(x, y)].clone())
                .find(|c| EIGHTHS[1..].contains(&c.symbol()))
                .expect("a partial cell")
        };
        let mut a = app();
        let t = theme::get(a.theme);
        assert_ne!(t.track, Color::Reset);
        // Shaded track: the rest of the partial cell is the terminal background, like '░'.
        let c = partial(&a);
        assert_eq!((c.fg, c.bg), (t.fill, Color::Reset));
        // Solid Nerd Font track: the rest of the cell is the track colour.
        a.nerd_font = true;
        let c = partial(&a);
        assert_eq!((c.fg, c.bg), (t.fill, t.track));
        // Plain with a Nerd Font keeps a shaded track, so no background either.
        a.theme = theme::find("plain").unwrap();
        assert_eq!(partial(&a).bg, Color::Reset);
    }

    /// The line of card 0's bar, in terminal rows, for `area`.
    fn bar_row(a: &App, area: Rect) -> u16 {
        let w = usize::from(area.width.min(MAX_WIDTH));
        let (lines, cards) = content(a, w);
        place(area, lines.len()).y + cards[0].bar as u16
    }

    #[test]
    fn narrow_bar_maps_its_ends_to_0_and_100() {
        for nerd in [false, true] {
            for w in 14..=22u16 {
                let mut a = app();
                a.nerd_font = nerd;
                let area = Rect::new(0, 0, w, 20);
                let y = bar_row(&a, area);
                let g = glyphs(&a);
                let bar_w = bar_width(usize::from(w), g) as u16;
                let first = (width(MARK) + usize::from(g.caps.is_some())) as u16;
                let last = first + bar_w - 1;
                let at = |v| Some(Hit::Bar(0, Percent::new(v).unwrap()));
                let ctx = format!("nerd={nerd} width={w} bar={bar_w}");
                // The marker is left of the bar: 0%.
                assert_eq!(hit(area, &a, 0, y), at(0), "{ctx}");
                // The last bar cell is 100%, and so is every column right of the bar.
                assert_eq!(hit(area, &a, last, y), at(100), "{ctx}");
                for col in last..w {
                    assert_eq!(
                        bar_value(area, &a, 0, col),
                        Some(Percent::new(100).unwrap()),
                        "{ctx} col {col}"
                    );
                }
                assert_eq!(bar_value(area, &a, 0, 0), Some(Percent::MIN), "{ctx}");
                if bar_w > 1 {
                    assert_eq!(hit(area, &a, first, y), at(0), "{ctx}");
                }
            }
        }
    }

    #[test]
    fn one_cell_bar_is_100_at_and_right_of_its_cell() {
        let a = app();
        let area = Rect::new(0, 0, 17, 20);
        assert_eq!(bar_width(17, &STANDARD), 1);
        let y = bar_row(&a, area);
        let full = Percent::new(100).unwrap();
        assert_eq!(hit(area, &a, 2, y), Some(Hit::Bar(0, full)));
        assert_eq!(hit(area, &a, 1, y), Some(Hit::Bar(0, Percent::MIN)));
        assert_eq!(bar_value(area, &a, 0, 16), Some(full));
    }

    #[test]
    fn narrow_head_line_never_cuts_auto() {
        for nerd in [false, true] {
            for w in 4..=30u16 {
                let mut a = app();
                a.nerd_font = nerd;
                a.on_auto_brightness(0, Some(true));
                let s = lines(&draw(&a, w, 30));
                // The built-in's name line is the first one with the selection marker.
                let head = &s[find(&s, "▌")];
                let ctx = format!("nerd={nerd} width={w}: {head:?}");
                assert!(Span::raw(head.as_str()).width() <= usize::from(w), "{ctx}");
                // Either `auto` is whole at the end, or no part of it is shown.
                if head.contains('…') {
                    let after = head.rsplit('…').next().unwrap();
                    assert!(after.is_empty() || after == " auto", "{ctx}");
                }
            }
        }
        // Seven cells: the marker and ` auto` leave no room for the name, so `auto` goes.
        let mut a = app();
        a.on_auto_brightness(0, Some(true));
        let s = lines(&draw(&a, 7, 30));
        assert_eq!(s[find(&s, "▌")], "▌ Buil…");
    }

    #[test]
    fn wide_terminal_centres_a_78_column_column() {
        let mut a = app();
        a.on_auto_brightness(0, Some(true));
        let buf = draw(&a, 120, 20);
        let s = lines(&buf);
        // 21 blank columns on each side of the 78-column content, on every line.
        for y in 0..20 {
            for x in (0..21).chain(99..120) {
                assert_eq!(buf[(x, y)].symbol(), " ", "({x}, {y}):\n{}", s.join("\n"));
            }
        }
        let b = find(&s, "Built-in Display");
        assert_eq!(buf[(21, b as u16)].symbol(), "▌");
        // The kind ends at the content's right edge, not the terminal's.
        assert_eq!(buf[(98, b as u16)].symbol(), "s");
        assert!(s[b].ends_with("auto-brightness on · DisplayServices"));
        // The bar fills the 78-column layout: same cells as at 78 columns, shifted by 21.
        let at78 = screen(&a);
        assert_eq!(s[b + 1].trim_start(), at78[find(&at78, "Built-in") + 1]);
    }

    #[test]
    fn ctrl_c_quits_while_typing() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut a = app();
        a.on_key(Key::Digit(4));
        assert!(screen(&a).concat().contains("[ 4▏"));
        let key = crate::tui::map_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert_eq!(key, Some(Key::Quit));
        assert_eq!(a.on_key(key.unwrap()), Effect::Quit);
        // A plain `c` is not bound.
        let plain = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
        assert_eq!(crate::tui::map_key(plain), None);
    }

    #[test]
    fn esc_order_with_the_full_key_list_open() {
        let mut a = app();
        a.on_key(Key::Help);
        a.on_key(Key::Digit(4));
        let s = lines(&draw(&a, 78, 18));
        // While the box is open only the typing keys show.
        assert!(s.concat().contains("[ 4▏") && !s.concat().contains("t theme"));
        // First Esc: the typed number goes and the full list is back.
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        let s = lines(&draw(&a, 78, 18));
        assert!(!s.concat().contains('[') && s.concat().contains("t theme"));
        assert!(s.concat().contains(" 62%"));
        // Second Esc hides the list, third quits.
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        let s = lines(&draw(&a, 78, 18));
        assert!(!s.concat().contains("t theme") && s.concat().contains("? keys"));
        assert_eq!(a.on_key(Key::Esc), Effect::Quit);
    }

    #[test]
    fn step_clears_an_error_with_no_change() {
        let mut a = app();
        a.on_read(0, Ok(Percent::new(100).unwrap()));
        a.on_key(Key::Digit(1));
        a.on_key(Key::Digit(5));
        a.on_key(Key::Digit(0));
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        let s = screen(&a);
        assert!(s.concat().contains("150 is out of range"));
        // At 100 already: the error goes and nothing is written.
        assert_eq!(a.on_key(Key::Right), Effect::None);
        let s = screen(&a);
        assert!(!s.concat().contains("out of range"), "{}", s.join("\n"));
        assert!(s[find(&s, "Built-in") + 1].ends_with(" 100%"));
    }

    #[test]
    fn error_replaces_a_result() {
        let mut a = app();
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        a.on_key(Key::Match);
        let s = screen(&a);
        let y = find(&s, "every display set to 62%");
        for k in [Key::Digit(1), Key::Digit(5), Key::Digit(0), Key::Enter] {
            a.on_key(k);
        }
        let buf = draw(&a, 78, 14);
        let s = lines(&buf);
        // Only the error, bold, in the same place.
        assert_eq!(s[y].trim(), "150 is out of range (0–100)");
        let x = s[y][..s[y].find("150").unwrap()].chars().count() as u16;
        assert!(buf[(x, y as u16)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf[(x, y as u16)].fg, theme::get(0).error);
        // Moving to another display clears it.
        a.on_key(Key::Down);
        assert!(!screen(&a).concat().contains("out of range"));
    }

    #[test]
    fn narrow_bar_row_never_cuts_the_value_or_markers() {
        for nerd in [false, true] {
            for w in 8..=24u16 {
                let mut a = app();
                a.nerd_font = nerd;
                a.on_read(0, Ok(Percent::new(100).unwrap()));
                let ctx = |s: &[String]| format!("nerd={nerd} width={w}:\n{}", s.join("\n"));
                let s = lines(&draw(&a, w, 30));
                let b = find(&s, "▌") + 1;
                // The whole value, at the right edge, and nothing wider than the terminal.
                assert!(s[b].ends_with("100%"), "{}", ctx(&s));
                assert!(width(&s[b]) <= usize::from(w), "{}", ctx(&s));
                // The display still being read keeps its spinner.
                let ext = s.iter().rposition(|l| l.ends_with('⠋')).unwrap_or_else(|| {
                    panic!("no spinner: {}", ctx(&s));
                });
                assert!(ext > b, "{}", ctx(&s));
                // A failed write keeps its `!` after the value.
                let id = a.write_id(0);
                a.on_write_result(0, id, Err("gone".into()));
                let s = lines(&draw(&a, w, 30));
                assert!(s[find(&s, "▌") + 1].ends_with("100% !"), "{}", ctx(&s));
                // The open value box shows whole too, once there is room for it.
                if w >= 13 {
                    a.on_key(Key::Enter);
                    let s = lines(&draw(&a, w, 30));
                    assert!(s[find(&s, "▌") + 1].contains("[ ▏   ] %"), "{}", ctx(&s));
                }
            }
        }
        // The bar keeps at least one cell while there is room, and goes before the value does.
        assert_eq!(bar_width(12, &STANDARD), 1);
        assert_eq!(bar_width(10, &STANDARD), 1);
        assert_eq!(bar_width(9, &STANDARD), 0);
        let s = lines(&draw(&app(), 8, 30));
        assert_eq!(s[find(&s, "▌") + 1], "▌  62%");
    }

    #[test]
    fn no_bar_cells_hit_the_card() {
        let a = app();
        let area = Rect::new(0, 0, 8, 30);
        let y = bar_row(&a, area);
        for col in 0..8 {
            assert_eq!(hit(area, &a, col, y), Some(Hit::Card(0)), "col {col}");
        }
        assert_eq!(bar_value(area, &a, 0, 0), Some(Percent::MIN));
        assert_eq!(bar_value(area, &a, 0, 7), Some(Percent::new(100).unwrap()));
    }

    #[test]
    fn help_shows_when_the_content_just_fits() {
        let a = app();
        let n = content(&a, 78).0.len() as u16;
        let s = lines(&draw(&a, 78, n));
        // No blank top row then: the first line is the header and the last the key help.
        assert_eq!(s[0].trim(), "dyuti");
        assert!(s[n as usize - 1].contains("q quit"), "{}", s.join("\n"));
        // One row taller: the blank row comes back.
        let s = lines(&draw(&a, 78, n + 1));
        assert_eq!(s[0], "");
        assert!(s[n as usize].contains("q quit"), "{}", s.join("\n"));
    }

    /// Three DDC displays, each with an error line.
    fn three() -> App {
        let mut a = App::new(
            ["One", "Two", "Three"]
                .iter()
                .enumerate()
                .map(|(i, n)| DisplayInfo {
                    id: (*n).into(),
                    index: i + 1,
                    name: format!("{n} Monitor"),
                    kind: Kind::Ddc,
                })
                .collect(),
        );
        for i in 0..3 {
            a.on_read(i, Ok(Percent::new(40).unwrap()));
            a.on_read(i, Ok(Percent::new(40).unwrap()));
            let id = a.write_id(i);
            a.on_write_result(i, id, Err("gone".into()));
        }
        a
    }

    #[test]
    fn short_terminal_scrolls_the_selected_card_into_view() {
        let mut a = three();
        let area = Rect::new(0, 0, 78, 10);
        let s = lines(&draw(&a, 78, 10));
        // At the top, nothing is scrolled: the header shows.
        assert_eq!(s[0].trim(), "dyuti");
        a.on_key(Key::Down);
        a.on_key(Key::Down);
        assert_eq!(a.selected, 2);
        let buf = draw(&a, 78, 10);
        let s = lines(&buf);
        // The whole selected card shows: name, bar and error line.
        let n = find(&s, "Three Monitor");
        assert!(s[n].starts_with("▌ Three"), "{}", s.join("\n"));
        assert!(s[n + 1].ends_with(" 40% !"), "{}", s.join("\n"));
        assert_eq!(s[n + 2].trim(), "write failed: gone");
        // Clicks land on what is drawn.
        assert_eq!(hit(area, &a, 5, n as u16), Some(Hit::Card(2)));
        assert_eq!(hit(area, &a, 5, n as u16 + 2), Some(Hit::Card(2)));
        assert_eq!(
            hit(area, &a, width(MARK) as u16, n as u16 + 1),
            Some(Hit::Bar(2, Percent::MIN))
        );
        let two = find(&s, "Two Monitor");
        assert_eq!(hit(area, &a, 5, two as u16), Some(Hit::Card(1)));
        // Every bar row on screen hits its own card.
        for (y, l) in s.iter().enumerate() {
            if y > 0 && (l.contains('█') || l.contains('░')) {
                let card = ["One", "Two", "Three"]
                    .iter()
                    .position(|c| s[y - 1].contains(c))
                    .unwrap();
                assert!(
                    matches!(hit(area, &a, 5, y as u16), Some(Hit::Bar(i, _)) if i == card),
                    "row {y}"
                );
            }
        }
        // Back up to the first card: scrolled back to the top.
        a.on_key(Key::Up);
        a.on_key(Key::Up);
        assert_eq!(lines(&draw(&a, 78, 10))[0].trim(), "dyuti");
    }

    #[test]
    fn scroll_shows_a_tall_card_from_its_name() {
        let cards = [
            CardPos {
                top: 2,
                bar: 3,
                bottom: 4,
            },
            CardPos {
                top: 6,
                bar: 7,
                bottom: 10,
            },
        ];
        // Everything fits: no scroll.
        assert_eq!(scroll(&cards, 1, 12, 12), 0);
        // Just enough to show the last line of the card.
        assert_eq!(scroll(&cards, 1, 14, 8), 3);
        // Taller than the view: its name line at the top.
        assert_eq!(scroll(&cards, 1, 14, 2), 6);
        // The first card in view already.
        assert_eq!(scroll(&cards, 0, 14, 8), 0);
    }
}
