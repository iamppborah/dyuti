//! Pure TUI state machine: keys in, row state and write requests out. No I/O.

use std::collections::HashMap;

use crate::model::{DisplayInfo, Percent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// First read still in progress.
    Loading,
    Known(Percent),
    /// The read failed.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub info: DisplayInfo,
    pub level: Level,
    /// Last write error on this display, cleared by the next change.
    pub error: Option<String>,
    /// Why the first read failed, while the value is unknown; cleared once a value is known.
    pub read_error: Option<String>,
    /// The latest value asked for that the display has not confirmed yet.
    pub sending: Option<Percent>,
    /// A DDC refresh read a different value; shown only once a second read agrees, since a
    /// garbled DDC reply can still pass its checksum.
    pub unconfirmed: Option<Percent>,
    /// Id of the latest write asked for on this display. Only the result of that write ends
    /// "sending" and may show a failure; an older write of the same value does not.
    pub write_id: u64,
    /// The first read after start or reload has not come back yet. A read arriving while a
    /// value is on its way is only taken as the start value for `u` when it is this one.
    pub first_read_pending: bool,
    /// macOS automatic brightness, built-in panel only; `None` when unknown.
    pub auto_brightness: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    BigLeft,
    BigRight,
    Digit(u8),
    Backspace,
    Enter,
    Esc,
    Quit,
    ToggleAll,
    Reload,
    /// Next colour theme.
    Theme,
    /// Put every display back to the value it had when dyuti opened.
    Undo,
    /// Show or hide the full key list.
    Help,
    /// Set every other display to the selected display's value.
    Match,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Send these values: (row position, percent).
    Write(Vec<(usize, Percent)>),
    Reload,
    Quit,
}

pub const MAX_TYPED: usize = 3;
/// How long the result of `u` or `m` stays, in ticks (50 ms each): 3 s.
pub const DONE_SHOWN: u64 = 60;
/// The tip shown under the card of a display that macOS also adjusts, while a change would
/// reach it.
pub const AUTO_TIP: &str = "macOS may move this back · turn off auto-brightness in System Settings";

#[derive(Clone, Debug, Default)]
pub struct App {
    pub rows: Vec<Row>,
    pub selected: usize,
    pub typed: String,
    /// The value box on the selected row is open for typing (Enter or a digit opens it).
    pub editing: bool,
    pub all_mode: bool,
    pub status: Option<String>,
    /// A tip (not an error) saying what `u` or `m` did, cleared by the next change.
    pub hint: Option<String>,
    /// `tick` after which `hint` is no longer shown.
    pub hint_until: Option<u64>,
    /// A note (not an error) that stays until the next change or reload, such as a guessed
    /// DDC pairing. Shown when no error and no result of `u` or `m` is showing, so an error
    /// from an action that changed nothing only hides it for a while.
    pub note: Option<String>,
    /// Position in `theme::THEMES`, wrapping around.
    pub theme: usize,
    /// `tick` when `t` was last pressed; the header names the theme for a moment after.
    pub theme_shown_at: Option<u64>,
    /// The full key list is open (`?`).
    pub show_keys: bool,
    /// Draw Nerd Font icons and round bar ends (`DYUTI_NERD_FONT`).
    pub nerd_font: bool,
    /// Time since the TUI opened, in 50 ms steps: drives the spinner and the timed texts.
    pub tick: u64,
    /// Each display's first value read, by id, for `u`. Kept across reloads.
    pub initial: HashMap<String, Percent>,
    /// The row whose bar a left-button drag started on, until the button is released. The
    /// drag keeps setting that row wherever the pointer goes.
    pub drag_row: Option<usize>,
    /// The last write id handed out; ids are unique across rows and reloads.
    pub last_write_id: u64,
}

impl App {
    pub fn new(infos: Vec<DisplayInfo>) -> App {
        App {
            rows: Self::loading_rows(infos),
            ..App::default()
        }
    }

    fn loading_rows(infos: Vec<DisplayInfo>) -> Vec<Row> {
        infos
            .into_iter()
            .map(|info| Row {
                info,
                level: Level::Loading,
                error: None,
                read_error: None,
                sending: None,
                unconfirmed: None,
                write_id: 0,
                first_read_pending: true,
                auto_brightness: None,
            })
            .collect()
    }

    /// New display list after `r`: keeps the selection by id, else the first row.
    pub fn reload(&mut self, infos: Vec<DisplayInfo>) {
        let keep = self.rows.get(self.selected).map(|r| r.info.id.clone());
        self.rows = Self::loading_rows(infos);
        self.selected = keep
            .and_then(|id| self.rows.iter().position(|r| r.info.id == id))
            .unwrap_or(0);
        self.close_editor();
        self.status = None;
        // A note about the old list (such as a guessed DDC pairing) no longer applies; the
        // caller shows it again when the new list still has it.
        self.hint = None;
        self.hint_until = None;
        self.note = None;
        // Row positions may now belong to other displays.
        self.drag_row = None;
    }

    fn close_editor(&mut self) {
        self.typed.clear();
        self.editing = false;
    }

    /// A read finished: the first one after start or reload, or a refresh that follows
    /// changes made outside dyuti (auto-brightness, brightness keys, the monitor's buttons).
    pub fn on_read(&mut self, row: usize, result: Result<Percent, String>) {
        let Some(r) = self.rows.get_mut(row) else {
            return;
        };
        let ddc = r.info.kind == crate::model::Kind::Ddc;
        let first = std::mem::replace(&mut r.first_read_pending, false);
        // A value read and accepted, to keep as the start value for `u` if there is none yet.
        let accepted = match result {
            Ok(p) if r.level == Level::Loading => {
                r.level = Level::Known(p);
                r.read_error = None;
                Some(p)
            }
            Ok(p) if r.sending.is_none() => {
                let changed = r.level != Level::Known(p);
                if ddc && changed && r.unconfirmed != Some(p) {
                    // Not confirmed yet: not shown, and not a start value either. A held
                    // value gets one confirming read; when that read disagrees, both are
                    // dropped and the normal pace resumes, so the display is not polled
                    // fast for as long as its reads keep changing.
                    r.unconfirmed = match r.unconfirmed {
                        None => Some(p),
                        Some(_) => None,
                    };
                    return;
                }
                r.unconfirmed = None;
                r.level = Level::Known(p);
                r.read_error = None;
                Some(p)
            }
            // Not shown, because a value set by the user is still on its way; it is still the
            // display's own value from before that change, so it counts as a start value.
            // A DDC refresh read is only trusted once a second read agrees, and none follows
            // while a value is on its way, so it is not a start value.
            Ok(p) if first || !ddc => Some(p),
            Ok(_) => None,
            Err(e) if r.level == Level::Loading => {
                r.level = Level::Unknown;
                r.read_error = Some(e);
                None
            }
            // A failed refresh keeps the last value. A held value loses its confirming read,
            // so it is dropped and the normal pace resumes.
            Err(_) => {
                r.unconfirmed = None;
                None
            }
        };
        if let Some(p) = accepted {
            self.initial.entry(r.info.id.clone()).or_insert(p);
        }
    }

    /// The OS automatic-brightness state read with the latest read. Kept for the built-in
    /// panel only: it is never reported for external monitors.
    pub fn on_auto_brightness(&mut self, row: usize, auto: Option<bool>) {
        if let Some(r) = self.rows.get_mut(row) {
            r.auto_brightness = auto.filter(|_| r.info.kind == crate::model::Kind::Builtin);
        }
    }

    /// The ids shown, in order, to compare with the displays online now.
    pub fn ids(&self) -> Vec<&str> {
        self.rows.iter().map(|r| r.info.id.as_str()).collect()
    }

    /// The write id of the latest value asked for on `row`, to send along with that value.
    pub fn write_id(&self, row: usize) -> u64 {
        self.rows.get(row).map_or(0, |r| r.write_id)
    }

    /// A write finished. Only the write of the latest value asked for (matched by its id,
    /// not its value) ends "sending"; an older one finishing means a newer value is still on
    /// its way. A failure is shown on the display's card, unless a newer value has replaced
    /// the one that failed.
    pub fn on_write_result(&mut self, row: usize, id: u64, result: Result<Percent, String>) {
        let Some(r) = self.rows.get_mut(row) else {
            return;
        };
        if id != r.write_id {
            // Superseded: the newer write's result decides what the card shows.
            return;
        }
        r.sending = None;
        match result {
            Ok(_) => r.error = None,
            Err(e) => r.error = Some(e),
        }
    }

    /// Mouse: selects a display. Selecting another one clears a stale error.
    pub fn select(&mut self, row: usize) {
        if row < self.rows.len() && row != self.selected {
            self.close_editor();
            self.status = None;
            self.selected = row;
        }
    }

    /// Mouse: a click or drag on a display's bar sets it to `target` (in all mode, the others
    /// move by the same difference).
    pub fn set_value(&mut self, row: usize, target: Percent) -> Effect {
        if row >= self.rows.len() {
            return Effect::None;
        }
        self.select(row);
        // A typed number no longer matches the value just set, so it is dropped.
        self.close_editor();
        self.set_selected(target, false)
    }

    /// Mouse: the wheel over a display steps it by `delta`.
    pub fn scroll(&mut self, row: usize, delta: i64) -> Effect {
        if self.rows.is_empty() {
            // Nothing to step, but a step still clears an error.
            return self.step(delta);
        }
        if row >= self.rows.len() {
            return Effect::None;
        }
        self.select(row);
        self.step(delta)
    }

    pub fn on_key(&mut self, key: Key) -> Effect {
        match key {
            Key::Quit => Effect::Quit,
            Key::Esc if !self.editing && self.show_keys => {
                self.show_keys = false;
                Effect::None
            }
            Key::Esc if !self.editing => Effect::Quit,
            Key::Esc => {
                self.close_editor();
                Effect::None
            }
            // Moving the selection drops a half-typed value, so it never lands on another display.
            // An error about the display that was selected no longer applies.
            Key::Up => {
                self.close_editor();
                self.status = None;
                self.selected = self.selected.saturating_sub(1);
                Effect::None
            }
            Key::Down => {
                self.close_editor();
                self.status = None;
                if self.selected + 1 < self.rows.len() {
                    self.selected += 1;
                }
                Effect::None
            }
            Key::ToggleAll => {
                self.all_mode = !self.all_mode;
                self.status = None;
                Effect::None
            }
            Key::Reload => Effect::Reload,
            Key::Theme => {
                self.theme = self.theme.wrapping_add(1);
                self.theme_shown_at = Some(self.tick);
                Effect::None
            }
            Key::Help => {
                self.show_keys = !self.show_keys;
                Effect::None
            }
            Key::Undo => {
                self.close_editor();
                let changes = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, r)| self.initial.get(&r.info.id).map(|p| (i, *p)))
                    .collect();
                let effect = self.set_rows(changes, false);
                self.say_done(&effect, "restored the start values", "nothing to undo");
                effect
            }
            Key::Match => {
                self.close_editor();
                if self.rows.is_empty() {
                    // Nothing to set, but `m` still clears an error.
                    return self.set_rows(Vec::new(), false);
                }
                let Some(target) = self.selected_level() else {
                    self.fail(self.not_known());
                    return Effect::None;
                };
                // Every display whose value can be set; one still loading is left alone.
                let changes = self
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !matches!(r.level, Level::Loading))
                    .map(|(i, _)| (i, target))
                    .collect();
                let loading: Vec<&str> = self
                    .rows
                    .iter()
                    .filter(|r| r.level == Level::Loading)
                    .map(|r| r.info.name.as_str())
                    .collect();
                // Say which displays were left alone, so the result never claims to cover them.
                let (done, nothing) = if loading.is_empty() {
                    (
                        format!("every display set to {}%", target.get()),
                        "already the same".to_owned(),
                    )
                } else {
                    let names = loading.join(", ");
                    (
                        format!("set to {}%; still reading {names}", target.get()),
                        format!("nothing set yet; still reading {names}"),
                    )
                };
                let effect = self.set_rows(changes, false);
                self.say_done(&effect, &done, &nothing);
                effect
            }
            // With no displays there is nothing to type a value for.
            Key::Digit(_) if self.rows.is_empty() => Effect::None,
            Key::Digit(d) => {
                self.editing = true;
                if self.typed.len() < MAX_TYPED {
                    self.typed.push(char::from(b'0' + d));
                }
                Effect::None
            }
            Key::Backspace => {
                self.typed.pop();
                Effect::None
            }
            Key::Enter => self.enter(),
            Key::Left => self.step(-1),
            Key::Right => self.step(1),
            Key::BigLeft => self.step(-10),
            Key::BigRight => self.step(10),
        }
    }

    /// A tip saying what `u` or `m` did, shown for about 3 s.
    fn say_done(&mut self, effect: &Effect, done: &str, nothing: &str) {
        let text = if matches!(effect, Effect::None) {
            nothing
        } else {
            done
        };
        self.hint = Some(text.into());
        self.hint_until = Some(self.tick + DONE_SHOWN);
    }

    /// A tip (not an error) for the status line that stays until the next change, such as
    /// a note that a display's DDC pairing is a guess.
    pub fn show_note(&mut self, note: String) {
        self.note = Some(note);
    }

    /// The tip to show now in the status line, if any: what `u` or `m` just did, else the
    /// note.
    pub fn visible_hint(&self) -> Option<&str> {
        let done = match self.hint_until {
            Some(until) if self.tick >= until => None,
            _ => self.hint.as_deref(),
        };
        done.or(self.note.as_deref())
    }

    /// `AUTO_TIP` goes on row `i`'s card: macOS adjusts it, and a change would reach it (it is
    /// selected, or all mode is on and its value is known, so it moves with the selected one).
    pub fn auto_tip_on(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(|r| {
            r.auto_brightness == Some(true)
                && (i == self.selected || (self.all_mode && matches!(r.level, Level::Known(_))))
        })
    }

    fn selected_level(&self) -> Option<Percent> {
        match self.rows.get(self.selected)?.level {
            Level::Known(p) => Some(p),
            _ => None,
        }
    }

    /// Why the selected display cannot be stepped or matched: its first read is still
    /// running, or it failed and a typed value is needed.
    fn not_known(&self) -> String {
        match self.rows.get(self.selected) {
            Some(r) if r.level == Level::Loading => format!("still reading {}…", r.info.name),
            _ => "brightness not known yet: type a value and press Enter".into(),
        }
    }

    /// Shows an error in the status line. It replaces the result of an earlier `u` or `m`,
    /// so that result does not come back once the error is cleared. A note stays: nothing
    /// changed, so it shows again once the error clears.
    fn fail(&mut self, msg: String) {
        self.status = Some(msg);
        self.hint = None;
        self.hint_until = None;
    }

    fn step(&mut self, delta: i64) -> Effect {
        if self.rows.is_empty() {
            // Nothing to step, but a step still clears an error.
            return self.set_rows(Vec::new(), false);
        }
        // A typed number no longer matches the value after a step, so it is dropped.
        self.close_editor();
        let Some(current) = self.selected_level() else {
            self.fail(self.not_known());
            return Effect::None;
        };
        let target = current.offset(delta);
        self.apply(target, delta, false)
    }

    /// Enter opens the value box; with a number typed, it sets that number and closes the box.
    fn enter(&mut self) -> Effect {
        if self.rows.is_empty() {
            return Effect::None;
        }
        if self.typed.is_empty() {
            self.editing = !self.editing;
            return Effect::None;
        }
        self.editing = false;
        let typed = std::mem::take(&mut self.typed);
        let Some(target) = typed.parse::<i64>().ok().and_then(Percent::new) else {
            self.fail(format!("{typed} is out of range (0–100)"));
            return Effect::None;
        };
        self.set_selected(target, true)
    }

    /// Sets the selected display to `target`; in all mode, moves the other known displays by
    /// the same difference.
    fn set_selected(&mut self, target: Percent, force: bool) -> Effect {
        let delta = self
            .selected_level()
            .map(|c| i64::from(target.get()) - i64::from(c.get()));
        match delta {
            Some(d) => self.apply(target, d, force),
            // Unknown selected display: set it alone.
            None => self.set_rows(vec![(self.selected, target)], force),
        }
    }

    /// Sets the selected row to `target`; in all mode, moves every other known row by `delta`.
    fn apply(&mut self, target: Percent, delta: i64, force: bool) -> Effect {
        let mut changes = vec![(self.selected, target)];
        if self.all_mode {
            for (i, r) in self.rows.iter().enumerate() {
                if i != self.selected
                    && let Level::Known(p) = r.level
                {
                    changes.push((i, p.offset(delta)));
                }
            }
        }
        self.set_rows(changes, force)
    }

    /// Records new values at once (before the write lands) and returns the writes.
    /// Unchanged rows are skipped unless `force` (an explicit typed value). A row whose
    /// last write failed is never at its shown value for sure, so it is always written.
    fn set_rows(&mut self, changes: Vec<(usize, Percent)>, force: bool) -> Effect {
        self.status = None;
        self.hint = None;
        self.hint_until = None;
        self.note = None;
        let mut writes = Vec::new();
        for (i, p) in changes {
            let r = &mut self.rows[i];
            if force || r.error.is_some() || r.level != Level::Known(p) {
                r.level = Level::Known(p);
                r.error = None;
                // The value is known now, so an earlier read failure no longer applies.
                r.read_error = None;
                // A read held for confirmation is from before this change: a later read must
                // be confirmed by another one again.
                r.unconfirmed = None;
                r.sending = Some(p);
                self.last_write_id += 1;
                r.write_id = self.last_write_id;
                writes.push((i, p));
            }
        }
        if writes.is_empty() {
            Effect::None
        } else {
            Effect::Write(writes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn p(v: u8) -> Percent {
        Percent::new(v.into()).unwrap()
    }

    fn info(id: &str, name: &str, kind: Kind) -> DisplayInfo {
        DisplayInfo {
            id: id.into(),
            index: 0,
            name: name.into(),
            kind,
        }
    }

    fn app(levels: &[Option<u8>]) -> App {
        let infos = (0..levels.len())
            .map(|i| info(&format!("ID{i}"), &format!("D{i}"), Kind::Ddc))
            .collect();
        let mut a = App::new(infos);
        for (i, l) in levels.iter().enumerate() {
            a.on_read(i, l.map(p).ok_or_else(|| "bad".to_owned()));
        }
        a
    }

    /// With no displays, digits and Enter leave the value box closed.
    #[test]
    fn no_displays_no_value_box() {
        let mut a = App::new(vec![]);
        assert_eq!(a.on_key(Key::Digit(5)), Effect::None);
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert!(!a.editing && a.typed.is_empty());
        // `m` does nothing, and does not ask for a typed value.
        assert_eq!(a.on_key(Key::Match), Effect::None);
        assert_eq!(a.status, None);
    }

    /// With no displays, a step or `m` still clears an error, such as a failed reload.
    #[test]
    fn no_displays_step_and_match_clear_the_error() {
        let mut a = App::new(vec![]);
        for key in [Key::Right, Key::Left, Key::BigRight, Key::Match] {
            a.status = Some("reload failed: unreachable: gone".into());
            assert_eq!(a.on_key(key), Effect::None);
            assert_eq!(a.status, None, "{key:?}");
        }
        // The wheel too.
        a.status = Some("reload failed: unreachable: gone".into());
        assert_eq!(a.scroll(0, 1), Effect::None);
        assert_eq!(a.status, None);
    }

    #[test]
    fn opens_loading_first_row_selected() {
        let a = App::new(vec![info("A", "Built-in Display", Kind::Builtin)]);
        assert_eq!(a.selected, 0);
        assert_eq!(a.rows[0].level, Level::Loading);
    }

    #[test]
    fn selection_stops_at_ends() {
        let mut a = app(&[Some(1), Some(2)]);
        a.on_key(Key::Up);
        assert_eq!(a.selected, 0);
        a.on_key(Key::Down);
        assert_eq!(a.selected, 1);
        a.on_key(Key::Down);
        assert_eq!(a.selected, 1);
    }

    #[test]
    fn steps_and_clamps() {
        let mut a = app(&[Some(62)]);
        assert_eq!(a.on_key(Key::BigRight), Effect::Write(vec![(0, p(72))]));
        assert_eq!(a.rows[0].level, Level::Known(p(72)));
        assert_eq!(a.on_key(Key::Left), Effect::Write(vec![(0, p(71))]));
        let mut b = app(&[Some(95)]);
        assert_eq!(b.on_key(Key::BigRight), Effect::Write(vec![(0, p(100))]));
        assert_eq!(b.on_key(Key::Right), Effect::None);
        let mut c = app(&[Some(3)]);
        assert_eq!(c.on_key(Key::BigLeft), Effect::Write(vec![(0, p(0))]));
    }

    #[test]
    fn step_on_unknown_needs_typed_value() {
        let mut a = app(&[None]);
        assert_eq!(a.on_key(Key::Right), Effect::None);
        assert!(a.status.as_deref().unwrap().contains("type a value"));
        a.on_key(Key::Digit(5));
        a.on_key(Key::Digit(0));
        assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(0, p(50))]));
        assert_eq!(a.rows[0].level, Level::Known(p(50)));
    }

    #[test]
    fn step_while_loading_does_nothing() {
        let mut a = App::new(vec![info("A", "A", Kind::Ddc)]);
        assert_eq!(a.on_key(Key::Right), Effect::None);
    }

    #[test]
    fn step_and_match_while_loading_say_still_reading() {
        let mut a = App::new(vec![info("L", "External Monitor", Kind::Ddc)]);
        assert_eq!(a.on_key(Key::Right), Effect::None);
        assert_eq!(a.status.as_deref(), Some("still reading External Monitor…"));
        a.status = None;
        assert_eq!(a.on_key(Key::Match), Effect::None);
        assert_eq!(a.status.as_deref(), Some("still reading External Monitor…"));
        // Once the read has failed, a typed value is needed instead.
        a.on_read(0, Err("bad".into()));
        a.on_key(Key::Match);
        assert!(a.status.as_deref().unwrap().contains("type a value"));
    }

    #[test]
    fn read_failure_kept_until_a_value_is_known() {
        let mut a = App::new(vec![
            info("B", "B", Kind::Builtin),
            info("L", "L", Kind::Ddc),
        ]);
        a.on_read(0, Err("no reply".into()));
        a.on_read(1, Err("checksum".into()));
        assert_eq!(a.rows[0].level, Level::Unknown);
        assert_eq!(a.rows[0].read_error.as_deref(), Some("no reply"));
        // A later read that succeeds clears it (DDC: once two reads agree).
        a.on_read(0, Ok(p(50)));
        assert_eq!(a.rows[0].read_error, None);
        a.on_read(1, Ok(p(40)));
        assert_eq!(a.rows[1].read_error.as_deref(), Some("checksum"));
        a.on_read(1, Ok(p(40)));
        assert_eq!(a.rows[1].level, Level::Known(p(40)));
        assert_eq!(a.rows[1].read_error, None);
        // Typing a value clears it too.
        a.reload(vec![info("L", "L", Kind::Ddc)]);
        a.on_read(0, Err("checksum".into()));
        a.on_key(Key::Digit(5));
        a.on_key(Key::Enter);
        assert_eq!(a.rows[0].read_error, None);
    }

    #[test]
    fn typed_value() {
        let mut a = app(&[Some(10)]);
        a.on_key(Key::Digit(4));
        a.on_key(Key::Digit(5));
        assert_eq!(a.typed, "45");
        assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(0, p(45))]));
        assert!(a.typed.is_empty());
    }

    #[test]
    fn typed_value_limits() {
        let mut a = app(&[Some(10)]);
        for d in [3, 0, 0, 7] {
            a.on_key(Key::Digit(d));
        }
        assert_eq!(a.typed, "300");
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert!(a.status.as_deref().unwrap().contains("out of range"));
        assert!(a.typed.is_empty());
        assert_eq!(a.rows[0].level, Level::Known(p(10)));
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        a.on_key(Key::Digit(4));
        a.on_key(Key::Digit(2));
        a.on_key(Key::Backspace);
        assert_eq!(a.typed, "4");
    }

    #[test]
    fn enter_opens_value_box_esc_closes_it() {
        let mut a = app(&[Some(10), Some(20)]);
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert!(a.editing);
        // Esc closes the open box instead of quitting.
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        assert!(!a.editing);
        a.on_key(Key::Enter);
        a.on_key(Key::Digit(7));
        a.on_key(Key::Digit(0));
        assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(0, p(70))]));
        assert!(!a.editing && a.typed.is_empty());
        // Moving the selection drops a half-typed value.
        a.on_key(Key::Digit(5));
        a.on_key(Key::Down);
        assert!(!a.editing && a.typed.is_empty());
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert!(a.editing);
    }

    #[test]
    fn esc_clears_then_quits() {
        let mut a = app(&[Some(10)]);
        a.on_key(Key::Digit(4));
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        assert!(a.typed.is_empty());
        assert_eq!(a.on_key(Key::Esc), Effect::Quit);
        a.on_key(Key::Digit(4));
        assert_eq!(a.on_key(Key::Quit), Effect::Quit);
    }

    #[test]
    fn all_mode_step_keeps_offset() {
        let mut a = app(&[Some(60), Some(40)]);
        a.on_key(Key::ToggleAll);
        assert!(a.all_mode);
        assert_eq!(
            a.on_key(Key::Right),
            Effect::Write(vec![(0, p(61)), (1, p(41))])
        );
    }

    #[test]
    fn all_mode_typed_keeps_offset() {
        let mut a = app(&[Some(60), Some(40)]);
        a.on_key(Key::ToggleAll);
        a.on_key(Key::Digit(7));
        a.on_key(Key::Digit(0));
        assert_eq!(
            a.on_key(Key::Enter),
            Effect::Write(vec![(0, p(70)), (1, p(50))])
        );
    }

    #[test]
    fn all_mode_clamps_per_display() {
        let mut a = app(&[Some(95), Some(40)]);
        a.on_key(Key::ToggleAll);
        assert_eq!(
            a.on_key(Key::BigRight),
            Effect::Write(vec![(0, p(100)), (1, p(50))])
        );
    }

    #[test]
    fn all_mode_skips_unknown_and_toggles_off() {
        let mut a = app(&[Some(60), None]);
        a.on_key(Key::ToggleAll);
        assert_eq!(a.on_key(Key::Right), Effect::Write(vec![(0, p(61))]));
        a.on_key(Key::ToggleAll);
        assert!(!a.all_mode);
        // Toggled on and then off, with two known displays: a change moves the selected one only.
        let mut b = app(&[Some(60), Some(40)]);
        b.on_key(Key::ToggleAll);
        assert_eq!(
            b.on_key(Key::Right),
            Effect::Write(vec![(0, p(61)), (1, p(41))])
        );
        b.on_key(Key::ToggleAll);
        assert_eq!(b.on_key(Key::Right), Effect::Write(vec![(0, p(62))]));
        b.on_key(Key::Digit(7));
        b.on_key(Key::Digit(0));
        assert_eq!(b.on_key(Key::Enter), Effect::Write(vec![(0, p(70))]));
        assert_eq!(b.rows[1].level, Level::Known(p(41)));
    }

    /// In all mode with the selected display unknown, a typed value sets it alone: the others
    /// have no difference to keep, so they stay.
    #[test]
    fn all_mode_typed_value_on_unknown_selected_sets_it_alone() {
        let mut a = app(&[None, Some(40)]);
        a.on_key(Key::ToggleAll);
        a.on_key(Key::Digit(7));
        a.on_key(Key::Digit(0));
        assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(0, p(70))]));
        assert_eq!(a.rows[1].level, Level::Known(p(40)));
        assert_eq!(a.rows[1].sending, None);
    }

    /// A step at 100 changes nothing but still clears the error in the status line.
    #[test]
    fn step_with_no_change_still_clears_the_error() {
        let mut a = app(&[Some(100)]);
        a.status = Some("150 is out of range (0–100)".into());
        assert_eq!(a.on_key(Key::Right), Effect::None);
        assert_eq!(a.status, None);
    }

    /// Esc with the full key list open: it first clears the typed number (the list stays
    /// asked for), then hides the list, then quits.
    #[test]
    fn esc_order_with_the_key_list_open() {
        let mut a = app(&[Some(10)]);
        a.on_key(Key::Help);
        assert!(a.show_keys);
        a.on_key(Key::Digit(4));
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        assert!(!a.editing && a.typed.is_empty());
        assert!(a.show_keys);
        assert_eq!(a.on_key(Key::Esc), Effect::None);
        assert!(!a.show_keys);
        assert_eq!(a.on_key(Key::Esc), Effect::Quit);
    }

    /// A note stays in the status line as a tip until the next change, however long that is.
    #[test]
    fn note_stays_until_the_next_change() {
        let mut a = app(&[Some(60)]);
        a.show_note("could not tell A, B apart; DDC pairing is a guess".into());
        a.tick += DONE_SHOWN * 10;
        assert_eq!(
            a.visible_hint(),
            Some("could not tell A, B apart; DDC pairing is a guess")
        );
        assert_eq!(a.status, None);
        a.on_key(Key::Right);
        assert_eq!(a.visible_hint(), None);
    }

    /// An error from a typed value, a step or `m` replaces the result of an earlier `u` or
    /// `m`, so the result does not come back once the error is cleared.
    #[test]
    fn error_replaces_an_earlier_result() {
        // Out-of-range typed value after `m`.
        let mut a = app(&[Some(60), Some(40)]);
        a.on_key(Key::Match);
        assert_eq!(a.visible_hint(), Some("every display set to 60%"));
        for d in [1, 5, 0] {
            a.on_key(Key::Digit(d));
        }
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert!(a.status.is_some());
        a.on_key(Key::Down);
        assert_eq!(a.status, None);
        assert_eq!(a.visible_hint(), None);
        // A step on an unknown display after `u`.
        let mut b = app(&[Some(60), None]);
        b.on_key(Key::Undo);
        assert!(b.visible_hint().is_some());
        b.selected = 1;
        assert_eq!(b.on_key(Key::Right), Effect::None);
        assert!(b.status.is_some());
        b.on_key(Key::Up);
        assert_eq!(b.visible_hint(), None);
        // `m` on an unknown display after `u`.
        let mut c = app(&[Some(60), None]);
        c.on_key(Key::Undo);
        c.selected = 1;
        assert_eq!(c.on_key(Key::Match), Effect::None);
        assert!(c.status.is_some());
        c.on_key(Key::Up);
        assert_eq!(c.visible_hint(), None);
        // A step on a display still loading.
        let mut d = App::new(vec![info("L", "L", Kind::Ddc)]);
        d.hint = Some("restored the start values".into());
        d.hint_until = Some(DONE_SHOWN);
        d.on_key(Key::Right);
        d.status = None;
        assert_eq!(d.visible_hint(), None);
    }

    /// The failure of a write whose value was already replaced by a newer one is not shown:
    /// it belongs to a value the user no longer wants.
    #[test]
    fn superseded_write_failure_is_not_shown() {
        let mut a = app(&[Some(60)]);
        a.on_key(Key::Right);
        a.on_key(Key::Right);
        assert_eq!(a.rows[0].sending, Some(p(62)));
        let latest = a.write_id(0);
        a.on_write_result(0, latest - 1, Err("timeout".into()));
        assert_eq!(a.rows[0].error, None);
        assert_eq!(a.rows[0].sending, Some(p(62)));
        // The latest write's failure is shown.
        a.on_write_result(0, latest, Err("timeout".into()));
        assert_eq!(a.rows[0].error.as_deref(), Some("timeout"));
    }

    /// A-B-A: back to a value whose older write is still on its way. That older write
    /// finishing, or failing, does not end "sending" or show its failure; only the newest
    /// request does.
    #[test]
    fn only_the_newest_request_ends_sending_even_for_the_same_value() {
        let mut a = app(&[Some(60)]);
        a.on_key(Key::Right);
        let first = a.write_id(0);
        a.on_key(Key::Right);
        a.on_key(Key::Left);
        let newest = a.write_id(0);
        assert_eq!(a.rows[0].sending, Some(p(61)));
        assert_ne!(first, newest);
        a.on_write_result(0, first, Err("timeout".into()));
        assert_eq!(a.rows[0].sending, Some(p(61)));
        assert_eq!(a.rows[0].error, None);
        a.on_write_result(0, newest, Ok(p(61)));
        assert_eq!(a.rows[0].sending, None);
        assert_eq!(a.rows[0].error, None);
    }

    /// A display whose last write failed may not be at the value shown, so `m` and a step
    /// that clamps write it again; the `!` mark stays until then.
    #[test]
    fn a_failed_write_is_written_again() {
        let mut a = App::new(vec![
            info("B", "B", Kind::Builtin),
            info("L", "L", Kind::Ddc),
        ]);
        a.on_read(0, Ok(p(60)));
        a.on_read(1, Ok(p(40)));
        a.on_key(Key::Down);
        a.on_key(Key::Digit(6));
        a.on_key(Key::Digit(0));
        assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(1, p(60))]));
        let id = a.write_id(1);
        a.on_write_result(1, id, Err("timeout".into()));
        assert_eq!(a.rows[1].level, Level::Known(p(60)));
        assert_eq!(a.rows[1].error.as_deref(), Some("timeout"));
        // `m` from the built-in at 60 retries the external, not "already the same".
        a.on_key(Key::Up);
        assert_eq!(a.on_key(Key::Match), Effect::Write(vec![(1, p(60))]));
        assert_eq!(a.hint.as_deref(), Some("every display set to 60%"));
        assert_eq!(a.rows[1].error, None);
        // It fails again at 100: a step that clamps there writes 100 again.
        let id = a.write_id(1);
        a.on_write_result(1, id, Err("timeout".into()));
        a.rows[1].level = Level::Known(p(100));
        a.on_key(Key::Down);
        assert_eq!(a.on_key(Key::Right), Effect::Write(vec![(1, p(100))]));
        // Once written, an unchanged value is skipped again.
        let id = a.write_id(1);
        a.on_write_result(1, id, Ok(p(100)));
        assert_eq!(a.on_key(Key::Right), Effect::None);
    }

    /// A value held for confirmation before the user changed the display does not confirm
    /// a later read: two reads must agree again after the change.
    #[test]
    fn a_user_change_drops_an_unconfirmed_read() {
        let mut a = app(&[Some(45)]);
        a.on_read(0, Ok(p(47)));
        assert_eq!(a.rows[0].unconfirmed, Some(p(47)));
        a.on_key(Key::Right);
        assert_eq!(a.rows[0].unconfirmed, None);
        let id = a.write_id(0);
        a.on_write_result(0, id, Ok(p(46)));
        a.on_read(0, Ok(p(47)));
        assert_eq!(a.rows[0].level, Level::Known(p(46)));
        a.on_read(0, Ok(p(47)));
        assert_eq!(a.rows[0].level, Level::Known(p(47)));
    }

    /// `m` says which displays it left alone because they are still being read, and never
    /// claims the values are already the same then.
    #[test]
    fn match_names_displays_still_being_read() {
        let mut a = App::new(vec![
            info("B", "Built-in", Kind::Builtin),
            info("L", "External", Kind::Ddc),
        ]);
        a.on_read(0, Ok(p(60)));
        assert_eq!(a.on_key(Key::Match), Effect::None);
        assert_eq!(
            a.visible_hint(),
            Some("nothing set yet; still reading External")
        );
        // One known display to set, one still loading.
        let mut b = App::new(vec![
            info("B", "Built-in", Kind::Builtin),
            info("X", "Side", Kind::Ddc),
            info("L", "External", Kind::Ddc),
        ]);
        b.on_read(0, Ok(p(60)));
        b.on_read(1, Ok(p(40)));
        assert_eq!(b.on_key(Key::Match), Effect::Write(vec![(1, p(60))]));
        assert_eq!(b.visible_hint(), Some("set to 60%; still reading External"));
    }

    /// A step, a wheel turn or a bar click closes the value box and drops the typed number,
    /// so a later Enter cannot replace the value just set.
    #[test]
    fn step_wheel_and_click_close_the_value_box() {
        let mut a = app(&[Some(60)]);
        a.on_key(Key::Digit(4));
        assert_eq!(a.on_key(Key::Right), Effect::Write(vec![(0, p(61))]));
        assert!(!a.editing && a.typed.is_empty());
        a.on_key(Key::Digit(4));
        assert_eq!(a.scroll(0, 1), Effect::Write(vec![(0, p(62))]));
        assert!(!a.editing && a.typed.is_empty());
        a.on_key(Key::Digit(4));
        assert_eq!(a.set_value(0, p(70)), Effect::Write(vec![(0, p(70))]));
        assert!(!a.editing && a.typed.is_empty());
        // Enter now only opens an empty box.
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert_eq!(a.rows[0].level, Level::Known(p(70)));
    }

    #[test]
    fn write_failure_marks_row() {
        let mut a = app(&[Some(60), Some(40)]);
        let id = a.write_id(1);
        a.on_write_result(1, id, Err("unreachable: gone".into()));
        assert_eq!(a.rows[1].error.as_deref(), Some("unreachable: gone"));
        a.selected = 1;
        a.on_key(Key::Right);
        assert_eq!(a.rows[1].error, None);
    }

    #[test]
    fn sending_until_the_latest_value_is_written() {
        let mut a = app(&[Some(60)]);
        a.on_key(Key::Right);
        let older = a.write_id(0);
        a.on_key(Key::Right);
        let latest = a.write_id(0);
        assert_eq!(a.rows[0].sending, Some(p(62)));
        // The older write finishing does not end it; the latest one does.
        a.on_write_result(0, older, Ok(p(61)));
        assert_eq!(a.rows[0].sending, Some(p(62)));
        a.on_write_result(0, latest, Ok(p(62)));
        assert_eq!(a.rows[0].sending, None);
        // A failed latest write ends it too, and marks the row.
        a.on_key(Key::Right);
        let id = a.write_id(0);
        a.on_write_result(0, id, Err("gone".into()));
        assert_eq!(a.rows[0].sending, None);
        assert!(a.rows[0].error.is_some());
    }

    #[test]
    fn refresh_follows_outside_changes_but_not_over_a_pending_value() {
        let mut a = app(&[Some(60)]);
        // DDC rows: a changed value shows once two reads agree.
        a.on_read(0, Ok(p(80)));
        a.on_read(0, Ok(p(80)));
        assert_eq!(a.rows[0].level, Level::Known(p(80)));
        // A failed refresh keeps the last value.
        a.on_read(0, Err("busy".into()));
        assert_eq!(a.rows[0].level, Level::Known(p(80)));
        a.on_key(Key::Right);
        // Even two agreeing DDC reads do not replace a value on its way.
        a.on_read(0, Ok(p(30)));
        a.on_read(0, Ok(p(30)));
        assert_eq!(a.rows[0].level, Level::Known(p(81)));
        // Nor does a built-in read, which is otherwise trusted at once.
        let mut b = App::new(vec![info("B", "B", Kind::Builtin)]);
        b.on_read(0, Ok(p(60)));
        b.on_key(Key::Right);
        b.on_read(0, Ok(p(30)));
        assert_eq!(b.rows[0].level, Level::Known(p(61)));
        let id = b.write_id(0);
        b.on_write_result(0, id, Ok(p(61)));
        b.on_read(0, Ok(p(30)));
        assert_eq!(b.rows[0].level, Level::Known(p(30)));
    }

    /// A held DDC read gets one confirming read. A failed or disagreeing one drops it, so
    /// nothing is left waiting for a confirmation that may never come.
    #[test]
    fn a_held_ddc_read_is_dropped_when_its_confirming_read_fails_or_disagrees() {
        let mut a = app(&[Some(40)]);
        a.on_read(0, Ok(p(60)));
        assert_eq!(a.rows[0].unconfirmed, Some(p(60)));
        a.on_read(0, Err("no reply".into()));
        assert_eq!(a.rows[0].unconfirmed, None);
        assert_eq!(a.rows[0].level, Level::Known(p(40)));
        // Drifting reads: each disagreeing confirm drops what was held.
        a.on_read(0, Ok(p(50)));
        a.on_read(0, Ok(p(51)));
        assert_eq!(a.rows[0].unconfirmed, None);
        a.on_read(0, Ok(p(52)));
        assert_eq!(a.rows[0].unconfirmed, Some(p(52)));
        a.on_read(0, Ok(p(52)));
        assert_eq!(a.rows[0].level, Level::Known(p(52)));
    }

    /// The DDC pairing note is only hidden by an error from an action that changed nothing:
    /// it comes back once the error clears. A real change ends it.
    #[test]
    fn a_rejected_action_does_not_end_the_pairing_note() {
        let note = "could not tell A, B apart; DDC pairing is a guess";
        let mut a = app(&[Some(60), None]);
        a.show_note(note.into());
        // Out-of-range typed value.
        for d in [1, 5, 0] {
            a.on_key(Key::Digit(d));
        }
        assert_eq!(a.on_key(Key::Enter), Effect::None);
        assert!(a.status.is_some());
        a.on_key(Key::Down);
        assert_eq!(a.status, None);
        assert_eq!(a.visible_hint(), Some(note));
        // A step and `m` on an unknown display.
        assert_eq!(a.on_key(Key::Right), Effect::None);
        assert_eq!(a.on_key(Key::Match), Effect::None);
        a.on_key(Key::Up);
        assert_eq!(a.visible_hint(), Some(note));
        // A step on a display still being read.
        let mut b = App::new(vec![info("L", "L", Kind::Ddc)]);
        b.show_note(note.into());
        assert_eq!(b.on_key(Key::Right), Effect::None);
        b.status = None;
        assert_eq!(b.visible_hint(), Some(note));
        // A change ends it, and a reload clears it.
        assert_eq!(a.on_key(Key::Right), Effect::Write(vec![(0, p(61))]));
        assert_eq!(a.visible_hint(), None);
        b.reload(vec![info("L", "L", Kind::Ddc)]);
        assert_eq!(b.visible_hint(), None);
    }

    /// While a display's first read runs, a click on its bar is written (and the late read
    /// does not replace it); the wheel says it is still being read and writes nothing.
    #[test]
    fn bar_click_on_a_display_still_being_read_is_written() {
        let mut a = App::new(vec![info("L", "External Monitor", Kind::Ddc)]);
        assert_eq!(a.scroll(0, 1), Effect::None);
        assert_eq!(a.status.as_deref(), Some("still reading External Monitor…"));
        assert_eq!(a.set_value(0, p(40)), Effect::Write(vec![(0, p(40))]));
        assert_eq!(a.status, None);
        a.on_read(0, Ok(p(70)));
        assert_eq!(a.rows[0].level, Level::Known(p(40)));
    }

    /// In all mode, a click on the bar of a display whose value is unknown or still being
    /// read sets it alone.
    #[test]
    fn all_mode_bar_click_on_unknown_or_loading_selected_sets_it_alone() {
        let mut a = app(&[None, Some(40)]);
        a.on_key(Key::ToggleAll);
        assert_eq!(a.set_value(0, p(70)), Effect::Write(vec![(0, p(70))]));
        assert_eq!(a.rows[1].level, Level::Known(p(40)));
        assert_eq!(a.rows[1].sending, None);
        let mut b = App::new(vec![info("L", "L", Kind::Ddc), info("X", "X", Kind::Ddc)]);
        b.on_read(1, Ok(p(40)));
        b.on_key(Key::ToggleAll);
        assert_eq!(b.set_value(0, p(70)), Effect::Write(vec![(0, p(70))]));
        assert_eq!(b.rows[1].level, Level::Known(p(40)));
        assert_eq!(b.rows[1].sending, None);
    }

    /// A bar click at the value shown, or `u` with the start values already in place,
    /// changes nothing but still clears the error, an earlier result and the pairing note.
    #[test]
    fn click_or_undo_with_no_change_still_clears_the_error_and_result() {
        let note = "could not tell A, B apart; DDC pairing is a guess";
        let mut a = app(&[Some(60)]);
        a.status = Some("150 is out of range (0–100)".into());
        a.hint = Some("already the same".into());
        a.hint_until = Some(a.tick + DONE_SHOWN);
        a.show_note(note.into());
        assert_eq!(a.set_value(0, p(60)), Effect::None);
        assert_eq!(a.status, None);
        assert_eq!(a.visible_hint(), None);
        assert_eq!(a.note, None);
        a.status = Some("150 is out of range (0–100)".into());
        a.show_note(note.into());
        assert_eq!(a.on_key(Key::Undo), Effect::None);
        assert_eq!(a.status, None);
        assert_eq!(a.visible_hint(), Some("nothing to undo"));
        assert_eq!(a.note, None);
    }

    #[test]
    fn ddc_refresh_needs_two_agreeing_reads() {
        let mut a = App::new(vec![
            info("B", "B", Kind::Builtin),
            info("L", "L", Kind::Ddc),
        ]);
        a.on_read(0, Ok(p(50)));
        a.on_read(1, Ok(p(45)));
        // One stray DDC value is held back, then dropped when the next read disagrees.
        a.on_read(1, Ok(p(47)));
        assert_eq!(a.rows[1].level, Level::Known(p(45)));
        assert_eq!(a.rows[1].unconfirmed, Some(p(47)));
        a.on_read(1, Ok(p(45)));
        assert_eq!(a.rows[1].level, Level::Known(p(45)));
        assert_eq!(a.rows[1].unconfirmed, None);
        // A real change shows once two reads agree.
        a.on_read(1, Ok(p(60)));
        a.on_read(1, Ok(p(60)));
        assert_eq!(a.rows[1].level, Level::Known(p(60)));
        // The built-in's reads are trusted at once.
        a.on_read(0, Ok(p(70)));
        assert_eq!(a.rows[0].level, Level::Known(p(70)));
    }

    #[test]
    fn auto_brightness_follows_reads_on_the_builtin_only() {
        let mut a = App::new(vec![
            info("B", "B", Kind::Builtin),
            info("L", "L", Kind::Ddc),
        ]);
        a.on_auto_brightness(0, Some(true));
        assert_eq!(a.rows[0].auto_brightness, Some(true));
        a.on_auto_brightness(0, Some(false));
        assert_eq!(a.rows[0].auto_brightness, Some(false));
        a.on_auto_brightness(0, None);
        assert_eq!(a.rows[0].auto_brightness, None);
        a.on_auto_brightness(1, Some(true));
        assert_eq!(a.rows[1].auto_brightness, None);
    }

    #[test]
    fn auto_tip_while_a_change_reaches_the_display() {
        let mut a = App::new(vec![
            info("B", "B", Kind::Builtin),
            info("L", "L", Kind::Ddc),
        ]);
        a.on_read(0, Ok(p(50)));
        a.on_read(1, Ok(p(40)));
        // Off or unknown: no tip.
        assert!(!a.auto_tip_on(0));
        a.on_auto_brightness(0, Some(true));
        // On as soon as the built-in is selected, before any change, and through changes.
        assert!(a.auto_tip_on(0));
        a.on_key(Key::Right);
        a.on_key(Key::Right);
        a.tick += 1000;
        assert!(a.auto_tip_on(0));
        // Off when the focus moves to another display; back on return. Never on the external monitor's card.
        a.on_key(Key::Down);
        assert!(!a.auto_tip_on(0) && !a.auto_tip_on(1));
        // In all mode a change on the external monitor also moves the built-in, so the tip is on there too.
        a.on_key(Key::ToggleAll);
        assert!(a.auto_tip_on(0) && !a.auto_tip_on(1));
        // A built-in whose value is not known does not move with the external monitor, so no tip.
        a.rows[0].level = Level::Unknown;
        assert!(!a.auto_tip_on(0));
        a.rows[0].level = Level::Known(p(52));
        a.on_key(Key::ToggleAll);
        assert!(!a.auto_tip_on(0));
        a.on_key(Key::Up);
        assert!(a.auto_tip_on(0));
        // It is not a status-line tip, so what `u` did shows there as usual.
        assert_eq!(a.visible_hint(), None);
        a.on_key(Key::Undo);
        assert_eq!(a.visible_hint(), Some("restored the start values"));
        assert!(a.auto_tip_on(0));
        // Turned off in System Settings: gone.
        a.on_auto_brightness(0, Some(false));
        assert!(!a.auto_tip_on(0));
        assert!(!a.auto_tip_on(5));
    }

    #[test]
    fn undo_restores_the_first_values_read() {
        let mut a = app(&[Some(60), Some(40), None]);
        assert_eq!(a.on_key(Key::Undo), Effect::None);
        assert_eq!(a.hint.as_deref(), Some("nothing to undo"));
        a.on_key(Key::ToggleAll);
        a.on_key(Key::BigRight);
        a.on_read(1, Ok(p(55)));
        assert_eq!(
            a.on_key(Key::Undo),
            Effect::Write(vec![(0, p(60)), (1, p(40))])
        );
        // Kept across a reload, by id.
        let infos: Vec<_> = a.rows.iter().map(|r| r.info.clone()).collect();
        a.reload(infos);
        a.on_read(0, Ok(p(10)));
        // The external monitor is still loading after the reload; undo sets it too.
        assert_eq!(
            a.on_key(Key::Undo),
            Effect::Write(vec![(0, p(60)), (1, p(40))])
        );
        assert_eq!(a.hint.as_deref(), Some("restored the start values"));
    }

    #[test]
    fn match_sets_every_display_to_the_selected_value() {
        let mut a = app(&[Some(60), Some(40), None]);
        a.rows.push(a.rows[0].clone());
        a.rows[3].level = Level::Loading;
        a.rows[3].info.name = "D3".into();
        // The unknown display is set too; the one still loading is left alone.
        assert_eq!(
            a.on_key(Key::Match),
            Effect::Write(vec![(1, p(60)), (2, p(60))])
        );
        assert_eq!(a.hint.as_deref(), Some("set to 60%; still reading D3"));
        // Nothing still loading: every display is set.
        let mut b = app(&[Some(60), Some(40)]);
        assert_eq!(b.on_key(Key::Match), Effect::Write(vec![(1, p(60))]));
        assert_eq!(b.hint.as_deref(), Some("every display set to 60%"));
        assert_eq!(b.on_key(Key::Match), Effect::None);
        assert_eq!(b.hint.as_deref(), Some("already the same"));
        // It fades after about 3 s.
        assert_eq!(b.visible_hint(), Some("already the same"));
        b.tick += DONE_SHOWN;
        assert_eq!(b.visible_hint(), None);
        // Nothing to match to while the selected value is unknown.
        a.selected = 3;
        assert_eq!(a.on_key(Key::Match), Effect::None);
        assert!(a.status.is_some());
    }

    #[test]
    fn mouse_select_set_and_scroll() {
        let mut a = app(&[Some(60), Some(40)]);
        a.on_key(Key::Digit(4));
        a.select(1);
        assert_eq!(a.selected, 1);
        assert!(!a.editing && a.typed.is_empty());
        assert_eq!(a.set_value(0, p(75)), Effect::Write(vec![(0, p(75))]));
        assert_eq!(a.selected, 0);
        // Dragging over the same value sends nothing new.
        assert_eq!(a.set_value(0, p(75)), Effect::None);
        assert_eq!(a.scroll(1, -1), Effect::Write(vec![(1, p(39))]));
        assert_eq!(a.selected, 1);
        a.on_key(Key::ToggleAll);
        assert_eq!(
            a.set_value(1, p(49)),
            Effect::Write(vec![(1, p(49)), (0, p(85))])
        );
        assert_eq!(a.set_value(5, p(1)), Effect::None);
    }

    #[test]
    fn stale_error_clears_when_it_stops_applying() {
        let err = |a: &mut App| a.status = Some("out of range".into());
        let mut a = app(&[Some(60), Some(40)]);
        err(&mut a);
        a.on_key(Key::Down);
        assert_eq!(a.status, None);
        err(&mut a);
        a.on_key(Key::Up);
        assert_eq!(a.status, None);
        err(&mut a);
        a.on_key(Key::ToggleAll);
        assert_eq!(a.status, None);
        // Clicking the selected display again keeps it; another display clears it.
        err(&mut a);
        a.select(0);
        assert!(a.status.is_some());
        a.select(1);
        assert_eq!(a.status, None);
    }

    #[test]
    fn read_does_not_override_user_value() {
        let mut a = App::new(vec![info("A", "A", Kind::Ddc)]);
        a.on_key(Key::Digit(5));
        a.on_key(Key::Enter);
        a.on_read(0, Ok(p(20)));
        assert_eq!(a.rows[0].level, Level::Known(p(5)));
    }

    /// A lone DDC refresh read that no second read confirms is never kept as the start value.
    #[test]
    fn undo_never_restores_an_unconfirmed_ddc_read() {
        // The first read fails; a lone odd refresh read is not confirmed, so it is not the
        // start value either.
        let mut a = app(&[None]);
        a.on_read(0, Ok(p(37)));
        // The next read disagrees: both are dropped.
        a.on_read(0, Ok(p(50)));
        assert_eq!(a.rows[0].level, Level::Unknown);
        a.on_read(0, Ok(p(50)));
        a.on_read(0, Ok(p(50)));
        assert_eq!(a.rows[0].level, Level::Known(p(50)));
        a.on_key(Key::Right);
        let id = a.write_id(0);
        a.on_write_result(0, id, Ok(p(51)));
        assert_eq!(a.on_key(Key::Undo), Effect::Write(vec![(0, p(50))]));
    }

    /// A DDC refresh read that lands while a value is on its way is not confirmed, so it is not
    /// the start value for `u`. A built-in read is trusted at once, so it is.
    #[test]
    fn undo_ignores_an_unconfirmed_ddc_read_that_arrived_while_sending() {
        let mut a = App::new(vec![
            info("L", "L", Kind::Ddc),
            info("B", "B", Kind::Builtin),
        ]);
        a.on_read(0, Err("no reply".into()));
        a.on_read(1, Err("busy".into()));
        for row in [0, 1] {
            a.selected = row;
            a.on_key(Key::Digit(5));
            a.on_key(Key::Digit(0));
            assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(row, p(50))]));
            // The refresh read that was already running comes back while 50 is on its way.
            a.on_read(row, Ok(p(80)));
            let id = a.write_id(row);
            a.on_write_result(row, id, Ok(p(50)));
        }
        assert_eq!(a.on_key(Key::Undo), Effect::Write(vec![(1, p(80))]));
    }

    /// A value typed while the first read is still running does not become the start value:
    /// the first read, not shown, is still what `u` restores.
    #[test]
    fn undo_restores_a_first_read_that_arrived_while_sending() {
        let mut a = App::new(vec![info("L", "L", Kind::Ddc)]);
        a.on_key(Key::Digit(7));
        a.on_key(Key::Digit(0));
        assert_eq!(a.on_key(Key::Enter), Effect::Write(vec![(0, p(70))]));
        a.on_read(0, Ok(p(40)));
        assert_eq!(a.rows[0].level, Level::Known(p(70)));
        let id = a.write_id(0);
        a.on_write_result(0, id, Ok(p(70)));
        a.on_read(0, Ok(p(70)));
        assert_eq!(a.on_key(Key::Undo), Effect::Write(vec![(0, p(40))]));
    }

    #[test]
    fn reload_closes_the_value_box() {
        let mut a = app(&[Some(30)]);
        a.on_key(Key::Digit(4));
        assert!(a.editing);
        a.reload(vec![info("ID0", "D0", Kind::Ddc)]);
        assert!(!a.editing && a.typed.is_empty());
    }

    #[test]
    fn reload_keeps_selection_by_id() {
        let mut a = App::new(vec![info("B", "Built-in", Kind::Builtin)]);
        assert_eq!(a.on_key(Key::Reload), Effect::Reload);
        a.reload(vec![
            info("B", "Built-in", Kind::Builtin),
            info("L", "External", Kind::Ddc),
        ]);
        assert_eq!((a.rows.len(), a.selected), (2, 0));
        a.selected = 1;
        a.reload(vec![
            info("X", "Other", Kind::Ddc),
            info("L", "External", Kind::Ddc),
        ]);
        assert_eq!(a.selected, 1);
        a.reload(vec![info("B", "Built-in", Kind::Builtin)]);
        assert_eq!(a.selected, 0);
        assert_eq!(a.rows[0].level, Level::Loading);
    }

    #[test]
    fn reload_ends_a_drag() {
        let mut a = app(&[Some(10), Some(20)]);
        a.drag_row = Some(1);
        a.reload(vec![info("ID1", "D1", Kind::Ddc)]);
        assert_eq!(a.drag_row, None);
    }
}
