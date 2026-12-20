//! Interactive terminal UI: `dyuti` with no arguments.

pub mod app;
pub mod theme;
pub mod ui;
pub mod writer;

use std::fmt::Display;
use std::io::{IsTerminal, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event as TermEvent, KeyCode, KeyEvent,
    KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::Rect;

use crate::backend::{self, Backend, Discovered};
use crate::cli::{EXIT_BAD_ARGS, EXIT_DISPLAY, EXIT_OK};
use crate::model::{DisplayInfo, Percent};
use app::{App, Effect, Key};
use writer::{Event, Outcome, Writer};

const POLL: Duration = Duration::from_millis(50);
/// No refresh reads while the user is changing values, and for this long after.
const QUIET: Duration = Duration::from_secs(1);
/// Delay before the read that confirms a changed DDC value.
const CONFIRM: Duration = Duration::from_millis(300);
/// How often the display list is checked for displays plugged in or out.
const SCAN: Duration = Duration::from_secs(2);

/// How often a display is re-read to follow changes made outside dyuti. The built-in is a
/// cheap local call; a DDC read is a slow round trip over the cable, so it is rarer.
fn refresh_every(kind: crate::model::Kind) -> Duration {
    match kind {
        crate::model::Kind::Builtin => Duration::from_secs(1),
        crate::model::Kind::Ddc => Duration::from_secs(10),
    }
}

/// Start-up options from the environment: `DYUTI_THEME=<name>`, `DYUTI_NERD_FONT=1`, and
/// `NO_COLOR` (no-color.org: any non-empty value starts in `plain`; a known `DYUTI_THEME`
/// still wins, an unknown one does not).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub theme: usize,
    pub nerd_font: bool,
    /// Shown in the status line when a value was not understood.
    pub warning: Option<String>,
}

impl Options {
    pub fn from_env() -> Options {
        Options::from_vars(
            std::env::var_os("NO_COLOR").as_deref(),
            std::env::var("DYUTI_THEME").ok().as_deref(),
            std::env::var("DYUTI_NERD_FONT").ok().as_deref(),
        )
    }

    /// The options for these values of `NO_COLOR`, `DYUTI_THEME` and `DYUTI_NERD_FONT`
    /// (`None`: not set). An empty `NO_COLOR` is ignored.
    fn from_vars(
        no_color: Option<&std::ffi::OsStr>,
        theme_var: Option<&str>,
        nerd_var: Option<&str>,
    ) -> Options {
        Options::parse(theme_var, nerd_var, no_color.is_some_and(|v| !v.is_empty()))
    }

    pub fn parse(theme_var: Option<&str>, nerd_var: Option<&str>, no_color: bool) -> Options {
        let mut o = Options::default();
        if no_color {
            o.theme = theme::find("plain").unwrap_or(0);
        }
        // A known name wins over NO_COLOR; an unknown one keeps the start theme and warns.
        match theme_var.map(str::trim).filter(|v| !v.is_empty()) {
            None => {}
            Some(name) => match theme::find(name) {
                Some(i) => o.theme = i,
                None => {
                    let names: Vec<_> = theme::THEMES.iter().map(|t| t.name).collect();
                    o.warning = Some(format!(
                        "unknown DYUTI_THEME '{name}'; themes: {}",
                        names.join(", ")
                    ));
                }
            },
        }
        o.nerd_font = matches!(
            nerd_var.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
            Some("1" | "true" | "yes" | "on")
        );
        o
    }
}
/// How long quitting waits for the last values to reach the displays.
const QUIT_DEADLINE: Duration = Duration::from_secs(2);

/// Maps a terminal key to an app key. Release events are ignored, so a key never counts twice.
/// Ctrl+C quits; every other Ctrl or Alt chord does nothing, so a habit like Ctrl+L (redraw)
/// or Ctrl+U (clear line) never runs the bare key's action.
pub fn map_key(k: KeyEvent) -> Option<Key> {
    if !matches!(k.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    if ctrl && !alt && k.code == KeyCode::Char('c') {
        return Some(Key::Quit);
    }
    if ctrl || alt {
        return None;
    }
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    Some(match k.code {
        KeyCode::Up | KeyCode::Char('k') => Key::Up,
        KeyCode::Down | KeyCode::Char('j') => Key::Down,
        KeyCode::Left if shift => Key::BigLeft,
        KeyCode::Right if shift => Key::BigRight,
        KeyCode::Left | KeyCode::Char('h') => Key::Left,
        KeyCode::Right | KeyCode::Char('l') => Key::Right,
        KeyCode::Char('H') => Key::BigLeft,
        KeyCode::Char('L') => Key::BigRight,
        KeyCode::Char(c @ '0'..='9') => Key::Digit(c as u8 - b'0'),
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Char('q') => Key::Quit,
        KeyCode::Char('a') => Key::ToggleAll,
        KeyCode::Char('r') => Key::Reload,
        KeyCode::Char('t') => Key::Theme,
        KeyCode::Char('u') => Key::Undo,
        KeyCode::Char('?') => Key::Help,
        KeyCode::Char('m') => Key::Match,
        _ => return None,
    })
}

/// Exit code for a terminal error while the TUI runs.
const EXIT_TERMINAL: i32 = 1;

/// The checks before the terminal is touched: both ends must be a terminal (else exit 2),
/// and the display list must be readable (else exit 3). Prints the message on failure.
fn prepare(
    stdin_tty: bool,
    stdout_tty: bool,
    backend: &dyn Backend,
) -> Result<Vec<Discovered>, i32> {
    if !stdin_tty || !stdout_tty {
        eprintln!("dyuti: the TUI needs a terminal; use `dyuti list` or `dyuti set` in scripts");
        return Err(EXIT_BAD_ARGS);
    }
    backend.discover().map_err(|e| {
        eprintln!("dyuti: {e}");
        EXIT_DISPLAY
    })
}

/// The message printed for a terminal error.
fn terminal_error(e: &dyn Display) -> String {
    format!("dyuti: terminal error: {e}")
}

/// Sets up the terminal with `init`. On failure, `undo` reverses whatever part of the setup
/// worked, and the message to print comes back.
fn init_terminal<T>(
    init: impl FnOnce() -> std::io::Result<T>,
    undo: impl FnOnce(),
) -> Result<T, String> {
    init().map_err(|e| {
        undo();
        terminal_error(&e)
    })
}

/// The exit code for how the event loop ended, and the message to print, if any.
fn exit_status(result: std::io::Result<()>) -> (i32, Option<String>) {
    match result {
        Ok(()) => (EXIT_OK, None),
        Err(e) => (EXIT_TERMINAL, Some(terminal_error(&e))),
    }
}

/// The panic hook's work: mouse reporting off on `out` first, then `restore_screen` (the
/// hook that leaves raw mode and the alternate screen).
fn on_panic<I: ?Sized>(info: &I, out: &mut impl Write, restore_screen: impl FnOnce(&I)) {
    let _ = execute!(out, DisableMouseCapture);
    restore_screen(info);
}

/// Gives the terminal back: mouse reporting goes off, input read but not yet handled is
/// dropped (for at most 50 ms, so a terminal that keeps reporting cannot hold up the quit),
/// then raw mode and the alternate screen end. Runs before quitting waits for the last
/// writes, so nothing typed or moved during that wait arrives in the shell as escape codes.
fn restore_terminal() {
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(50)
        && matches!(event::poll(Duration::ZERO), Ok(true))
    {
        if event::read().is_err() {
            break;
        }
    }
    ratatui::restore();
}

pub fn run(backend: &dyn Backend) -> i32 {
    let found = match prepare(
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
        backend,
    ) {
        Ok(f) => f,
        Err(code) => return code,
    };
    let options = Options::from_env();
    // Undo whatever part of the setup worked.
    let mut terminal = match init_terminal(ratatui::try_init, || {
        let _ = ratatui::try_restore();
    }) {
        Ok(t) => t,
        Err(msg) => {
            eprintln!("{msg}");
            return EXIT_TERMINAL;
        }
    };
    // ratatui's panic hook restores raw mode and the screen but not mouse reporting; turn
    // that off first, or a crash leaves the shell printing mouse escape codes.
    let restore_screen = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        on_panic(info, &mut std::io::stdout(), |i| restore_screen(i));
    }));
    // Mouse: click to select, click or drag on a bar to set, wheel to step. Best effort: a
    // terminal without mouse reporting still works from the keyboard.
    let _ = execute!(std::io::stdout(), EnableMouseCapture);
    let result = event_loop(
        found,
        options,
        |app, workers, rx| run_loop(&mut terminal, backend, app, workers, rx),
        restore_terminal,
    );
    let (code, msg) = exit_status(result);
    if let Some(msg) = msg {
        eprintln!("{msg}");
    }
    code
}

/// What a mouse event does: left click selects a card or sets a bar's value, a drag that
/// started on a bar keeps setting that bar from the pointer's column (whatever line it is
/// on), the wheel steps the display under the pointer (else the selected one) by 1.
pub fn on_mouse(app: &mut App, area: Rect, m: MouseEvent) -> Effect {
    let hit = ui::hit(area, app, m.column, m.row);
    let row_of = |h: ui::Hit| match h {
        ui::Hit::Card(r) | ui::Hit::Bar(r, _) => r,
    };
    match m.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            app.drag_row = None;
            match hit {
                Some(ui::Hit::Bar(r, p)) => {
                    app.drag_row = Some(r);
                    app.set_value(r, p)
                }
                Some(ui::Hit::Card(r)) => {
                    app.select(r);
                    Effect::None
                }
                None => Effect::None,
            }
        }
        MouseEventKind::Up(_) => {
            app.drag_row = None;
            Effect::None
        }
        // Only the column counts, so a fast drag reaches 0% and 100% and drifting off the
        // bar's line does not stop it.
        MouseEventKind::Drag(MouseButton::Left) => match app.drag_row {
            Some(r) => match ui::bar_value(area, app, r, m.column) {
                Some(p) => app.set_value(r, p),
                None => Effect::None,
            },
            None => Effect::None,
        },
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let delta = if m.kind == MouseEventKind::ScrollUp {
                1
            } else {
                -1
            };
            let r = hit.map_or(app.selected, row_of);
            app.scroll(r, delta)
        }
        _ => Effect::None,
    }
}

/// Whether a terminal event can change values, and so pauses the refresh reads for `QUIET`:
/// a mapped key, a mouse press, drag or wheel step. Moving the pointer, releasing a button,
/// resizing and unmapped keys do not.
fn counts_as_input(ev: &TermEvent) -> bool {
    match ev {
        TermEvent::Key(k) => map_key(*k).is_some(),
        TermEvent::Mouse(m) => matches!(
            m.kind,
            MouseEventKind::Down(_)
                | MouseEventKind::Drag(_)
                | MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
        ),
        _ => false,
    }
}

/// Longest a reload waits for the old workers to finish their last write before new ones
/// start on the same displays.
const RELOAD_WAIT: Duration = Duration::from_secs(2);

/// Waits until every writer has finished, for at most `limit`. True if all finished.
fn wait_finished<'a>(writers: impl Iterator<Item = &'a Writer> + Clone, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if writers.clone().all(Writer::is_finished) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10).min(deadline - now));
    }
}

/// What a worker's display is, to tell which older workers a new one must wait for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag {
    id: String,
    kind: crate::model::Kind,
    /// The DDC pairing was a guess when this worker was started.
    guessed: bool,
}

impl Tag {
    fn of(d: &Discovered) -> Tag {
        Tag {
            id: d.info.id.clone(),
            kind: d.info.kind,
            guessed: d.pairing_guessed,
        }
    }

    /// Whether a worker for `self` may send on the same channel as an older worker for
    /// `old`: the same display, or two DDC displays when either pairing was a guess, as a
    /// guessed pairing can give one display's channel to the other. The built-in never
    /// shares a channel with a DDC display.
    fn may_share(&self, old: &Tag) -> bool {
        use crate::model::Kind::Ddc;
        self.id == old.id || (self.kind == Ddc && old.kind == Ddc && (self.guessed || old.guessed))
    }
}

/// The display workers and the clocks the event loop keeps for them.
struct Workers {
    tx: Sender<Event>,
    /// Bumped on each reload, so results from older workers are dropped.
    generation: u64,
    /// One per row of the app, in the same order.
    current: Vec<Writer>,
    /// The display of each current worker.
    tags: Vec<Tag>,
    /// Workers shut down by a reload that had not finished their last write in time, with
    /// their display. A new worker for the same display waits for them before it touches
    /// the display (any DDC worker, when a DDC pairing is a guess). Quitting still waits
    /// for them.
    retired: Vec<(Tag, Writer)>,
    /// When each current row was last asked for a read.
    last_read: Vec<Instant>,
}

impl Workers {
    fn start(found: Vec<Discovered>, tx: Sender<Event>) -> (Vec<DisplayInfo>, Workers) {
        let mut w = Workers {
            tx,
            generation: 0,
            current: Vec::new(),
            tags: Vec::new(),
            retired: Vec::new(),
            last_read: Vec::new(),
        };
        let infos = w.spawn(found);
        (infos, w)
    }

    /// Starts a worker per display. One whose display still has a retired worker running
    /// waits for it, so the two never send to the display at once; its row stays loading
    /// until then. Under a guessed DDC pairing a DDC worker waits for every retired DDC
    /// worker, as the channel it got may be one an older worker still uses.
    fn spawn(&mut self, found: Vec<Discovered>) -> Vec<DisplayInfo> {
        let mut infos = Vec::new();
        let mut writers = Vec::new();
        let mut tags = Vec::new();
        for (row, d) in found.into_iter().enumerate() {
            let tag = Tag::of(&d);
            let after: Vec<_> = self
                .retired
                .iter()
                .filter(|(old, _)| tag.may_share(old))
                .map(|(_, w)| w.done())
                .collect();
            let w = Writer::spawn(
                row,
                self.generation,
                d.control,
                self.tx.clone(),
                true,
                &after,
            );
            infos.push(d.info);
            writers.push(w);
            tags.push(tag);
        }
        self.tags = tags;
        self.current = writers;
        self.last_read = vec![Instant::now(); self.current.len()];
        infos
    }

    /// Finds the displays again. The old workers first finish what they have (for at most
    /// `wait`), so a display never has an old write and a new read going at once. A new
    /// worker for a display whose old worker is still running past the wait starts sending
    /// only once that old worker has ended.
    fn reload(&mut self, backend: &dyn Backend, app: &mut App, wait: Duration) {
        let old = std::mem::take(&mut self.current);
        let old_tags = std::mem::take(&mut self.tags);
        for w in &old {
            w.shutdown();
        }
        self.last_read.clear();
        // Only the workers retired now are waited on: one already stuck past an earlier
        // reload's wait would hold up every later reload. Quitting still waits for it.
        // Nor is one whose value is held behind such a stuck worker: it keeps the value and
        // sends it once the stuck write ends, and the new worker for that display waits for
        // it, so nothing overlaps and nothing is lost.
        wait_finished(old.iter().filter(|w| !w.is_held()), wait);
        self.retired.extend(old_tags.into_iter().zip(old));
        self.retired.retain(|(_, w)| !w.is_finished());
        self.generation += 1;
        match backend.discover() {
            Ok(found) => {
                let note = backend::pairing_note(&found);
                let infos = self.spawn(found);
                app.reload(infos);
                if let Some(n) = note {
                    app.show_note(n);
                }
            }
            Err(e) => {
                app.reload(Vec::new());
                app.status = Some(format!("reload failed: {e}"));
            }
        }
    }

    /// Asks every worker, current and retired, to send what is pending and exit, then waits
    /// for at most `limit`. True if all finished.
    fn finish(&mut self, limit: Duration) -> bool {
        for w in self
            .current
            .iter()
            .chain(self.retired.iter().map(|(_, w)| w))
        {
            w.shutdown();
        }
        let tags = std::mem::take(&mut self.tags);
        let current = std::mem::take(&mut self.current);
        self.retired.extend(tags.into_iter().zip(current));
        wait_finished(self.retired.iter().map(|(_, w)| w), limit)
    }
}

/// Applies the results that arrived, dropping those from before the last reload: their row
/// numbers may now belong to another display.
fn drain(app: &mut App, rx: &Receiver<Event>, generation: u64) {
    while let Ok(ev) = rx.try_recv() {
        if ev.generation != generation {
            continue;
        }
        match ev.outcome {
            Outcome::Read { result, auto } => {
                app.on_read(ev.row, result);
                app.on_auto_brightness(ev.row, auto);
            }
            Outcome::Wrote { id, result, .. } => app.on_write_result(ev.row, id, result),
        }
    }
}

/// Which rows are due a refresh read at `now`, to follow changes made outside dyuti. None
/// within `QUIET` of the last input; never a row still loading or with a value on its way;
/// otherwise each kind at its own pace, or soon for a DDC value that needs confirming.
fn due_reads(
    rows: &[app::Row],
    last_read: &[Instant],
    last_input: Instant,
    now: Instant,
) -> Vec<usize> {
    if now.saturating_duration_since(last_input) < QUIET {
        return Vec::new();
    }
    rows.iter()
        .zip(last_read)
        .enumerate()
        .filter(|(_, (r, last))| {
            let idle = r.sending.is_none() && r.level != app::Level::Loading;
            let every = if r.unconfirmed.is_some() {
                CONFIRM
            } else {
                refresh_every(r.info.kind)
            };
            idle && now.saturating_duration_since(**last) >= every
        })
        .map(|(i, _)| i)
        .collect()
}

/// Whether the display list should be checked for displays plugged in or out.
fn scan_due(last_scan: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_scan) >= SCAN
}

/// Whether the online displays differ from the cards shown. A failed check changes nothing.
fn displays_changed(backend: &dyn Backend, app: &App) -> bool {
    matches!(backend.online_ids(), Ok(ids) if ids != app.ids())
}

/// Sends each display its new value, with the write id the app gave it.
fn send_writes(app: &App, workers: &Workers, changes: Vec<(usize, Percent)>) {
    for (row, p) in changes {
        if let Some(w) = workers.current.get(row) {
            w.set(p, app.write_id(row));
        }
    }
}

/// A reload, with `reloading…` drawn first: the reload may wait up to `wait` for writes
/// still on their way, and a pause must not look like a hang. An error or the result of `u`
/// or `m` showing is cleared, as the reload clears them anyway, so the note is not hidden
/// behind them. The reload clears the note.
fn reload_with_note(
    app: &mut App,
    workers: &mut Workers,
    backend: &dyn Backend,
    wait: Duration,
    draw: impl FnOnce(&App) -> std::io::Result<()>,
) -> std::io::Result<()> {
    app.status = None;
    app.hint = None;
    app.hint_until = None;
    app.show_note("reloading…".into());
    draw(app)?;
    workers.reload(backend, app, wait);
    Ok(())
}

/// Starts the workers and the app, then runs `run` (the loop over terminal events). Whatever
/// ends it, quit or a terminal error, `restore` gives the terminal back first, then the last
/// values still go out before this returns. A panic skips both: the panic hook restores
/// the terminal.
fn event_loop(
    found: Vec<Discovered>,
    options: Options,
    run: impl FnOnce(&mut App, &mut Workers, &Receiver<Event>) -> std::io::Result<()>,
    restore: impl FnOnce(),
) -> std::io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let note = backend::pairing_note(&found);
    let (infos, mut workers) = Workers::start(found, tx);
    let mut app = App::new(infos);
    app.theme = options.theme;
    app.nerd_font = options.nerd_font;
    app.status = options.warning;
    // A tip, not an error: an unknown DYUTI_THEME warning still shows over it.
    if let Some(n) = note {
        app.show_note(n);
    }
    let result = run(&mut app, &mut workers, &rx);
    // The wait below can take up to QUIT_DEADLINE; the terminal must not stay in raw mode
    // with mouse reporting on meanwhile.
    restore();
    // Whatever ended the loop, quit or a terminal error, the last values still go out.
    workers.finish(QUIT_DEADLINE);
    result
}

fn run_loop(
    terminal: &mut DefaultTerminal,
    backend: &dyn Backend,
    app: &mut App,
    workers: &mut Workers,
    rx: &Receiver<Event>,
) -> std::io::Result<()> {
    let start = Instant::now();
    let (mut last_input, mut last_scan) = (start, start);

    loop {
        drain(app, rx, workers.generation);
        // Wall-clock time in POLL steps, so timers and the spinner keep their pace however
        // many events arrive (each event wakes the loop early).
        app.tick = (start.elapsed().as_millis() / POLL.as_millis()) as u64;
        terminal.draw(|f| ui::render(f, app))?;

        let now = Instant::now();
        for i in due_reads(&app.rows, &workers.last_read, last_input, now) {
            workers.current[i].request_read();
            workers.last_read[i] = now;
        }

        // Checked on every pass, so a steady stream of mouse moves or key repeats cannot
        // hold off noticing a display plugged in or out.
        let mut effect = Effect::None;
        if scan_due(last_scan, now) {
            last_scan = now;
            if displays_changed(backend, app) {
                // As if `r` was pressed.
                effect = Effect::Reload;
            }
        }
        if effect == Effect::None && event::poll(POLL)? {
            let ev = event::read()?;
            if counts_as_input(&ev) {
                last_input = Instant::now();
            }
            effect = match ev {
                TermEvent::Key(k) => match map_key(k) {
                    Some(key) => app.on_key(key),
                    None => Effect::None,
                },
                TermEvent::Mouse(m) => {
                    let size = terminal.size()?;
                    on_mouse(app, Rect::new(0, 0, size.width, size.height), m)
                }
                _ => Effect::None,
            };
        }
        match effect {
            Effect::None => {}
            Effect::Write(changes) => send_writes(app, workers, changes),
            Effect::Reload => {
                // The reload may wait up to RELOAD_WAIT for writes still on their way; say so,
                // so a pause does not look like a hang. The reload clears this note.
                reload_with_note(app, workers, backend, RELOAD_WAIT, |app| {
                    terminal.draw(|f| ui::render(f, app)).map(|_| ())
                })?;
            }
            Effect::Quit => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyEventState;

    fn key(code: KeyCode, mods: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: mods,
            kind,
            state: KeyEventState::NONE,
        }
    }

    fn press(code: KeyCode) -> Option<Key> {
        map_key(key(code, KeyModifiers::NONE, KeyEventKind::Press))
    }

    #[test]
    fn maps_bindings() {
        assert_eq!(press(KeyCode::Up), Some(Key::Up));
        assert_eq!(press(KeyCode::Char('k')), Some(Key::Up));
        assert_eq!(press(KeyCode::Char('j')), Some(Key::Down));
        assert_eq!(press(KeyCode::Char('h')), Some(Key::Left));
        assert_eq!(press(KeyCode::Right), Some(Key::Right));
        assert_eq!(press(KeyCode::Char('L')), Some(Key::BigRight));
        assert_eq!(press(KeyCode::Char('7')), Some(Key::Digit(7)));
        assert_eq!(press(KeyCode::Esc), Some(Key::Esc));
        assert_eq!(press(KeyCode::Char('q')), Some(Key::Quit));
        assert_eq!(press(KeyCode::Char('a')), Some(Key::ToggleAll));
        assert_eq!(press(KeyCode::Char('r')), Some(Key::Reload));
        assert_eq!(press(KeyCode::Char('t')), Some(Key::Theme));
        assert_eq!(press(KeyCode::Char('u')), Some(Key::Undo));
        assert_eq!(press(KeyCode::Char('?')), Some(Key::Help));
        assert_eq!(press(KeyCode::Char('m')), Some(Key::Match));
        assert_eq!(press(KeyCode::Char('x')), None);
    }

    #[test]
    fn ctrl_c_quits_and_other_ctrl_or_alt_keys_do_nothing() {
        let with = |code, mods| map_key(key(code, mods, KeyEventKind::Press));
        let (ctrl, alt) = (KeyModifiers::CONTROL, KeyModifiers::ALT);
        assert_eq!(with(KeyCode::Char('c'), ctrl), Some(Key::Quit));
        for c in ['u', 'l', 'h', 'j', 'k', 'r', 'a', 't', 'q', 'm', '4', '7'] {
            assert_eq!(with(KeyCode::Char(c), ctrl), None, "ctrl+{c}");
            assert_eq!(with(KeyCode::Char(c), alt), None, "alt+{c}");
        }
        assert_eq!(with(KeyCode::Char('c'), alt), None);
        assert_eq!(with(KeyCode::Char('L'), ctrl | KeyModifiers::SHIFT), None);
    }

    #[test]
    fn both_shift_forms() {
        let s = KeyModifiers::SHIFT;
        assert_eq!(
            map_key(key(KeyCode::Right, s, KeyEventKind::Press)),
            Some(Key::BigRight)
        );
        assert_eq!(
            map_key(key(KeyCode::Left, s, KeyEventKind::Press)),
            Some(Key::BigLeft)
        );
        assert_eq!(
            map_key(key(KeyCode::Char('H'), s, KeyEventKind::Press)),
            Some(Key::BigLeft)
        );
        assert_eq!(
            map_key(key(KeyCode::Char('L'), s, KeyEventKind::Repeat)),
            Some(Key::BigRight)
        );
    }

    #[test]
    fn options_from_env_values() {
        assert_eq!(Options::parse(None, None, false), Options::default());
        let o = Options::parse(Some("Amber"), Some("1"), false);
        assert_eq!(theme::get(o.theme).name, "amber");
        assert!(o.nerd_font && o.warning.is_none());
        for v in ["true", "YES", " on "] {
            assert!(Options::parse(None, Some(v), false).nerd_font, "{v}");
        }
        for v in ["0", "false", "", "nerd"] {
            assert!(!Options::parse(None, Some(v), false).nerd_font, "{v}");
        }
        let o = Options::parse(Some("neon"), None, false);
        assert_eq!(o.theme, 0);
        assert!(o.warning.unwrap().contains("unknown DYUTI_THEME 'neon'"));
        assert_eq!(Options::parse(Some("  "), None, false), Options::default());
    }

    #[test]
    fn no_color_starts_plain_unless_a_theme_is_named() {
        assert_eq!(
            theme::get(Options::parse(None, None, true).theme).name,
            "plain"
        );
        assert_eq!(
            theme::get(Options::parse(Some(""), None, true).theme).name,
            "plain"
        );
        let o = Options::parse(Some("violet"), None, true);
        assert_eq!(theme::get(o.theme).name, "violet");
        // An unknown name does not override NO_COLOR, but still warns.
        let o = Options::parse(Some("neno"), None, true);
        assert_eq!(theme::get(o.theme).name, "plain");
        assert!(o.warning.unwrap().contains("unknown DYUTI_THEME 'neno'"));
    }

    /// The variables as read from the environment: an empty NO_COLOR is ignored (no-color.org),
    /// any other value starts in plain, a known DYUTI_THEME wins and an unknown one does not.
    #[test]
    fn no_color_from_the_environment_values() {
        use std::ffi::OsStr;
        let name = |o: Options| theme::get(o.theme).name;
        assert_eq!(name(Options::from_vars(None, None, None)), "starship");
        assert_eq!(
            name(Options::from_vars(Some(OsStr::new("")), None, None)),
            "starship"
        );
        assert_eq!(
            name(Options::from_vars(Some(OsStr::new("1")), None, None)),
            "plain"
        );
        assert_eq!(
            name(Options::from_vars(
                Some(OsStr::new("1")),
                Some("amber"),
                None
            )),
            "amber"
        );
        let o = Options::from_vars(Some(OsStr::new("1")), Some("neon"), Some("1"));
        assert!(o.nerd_font);
        assert!(o.warning.as_deref().unwrap().contains("'neon'"));
        assert_eq!(name(o), "plain");
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn mouse_click_drag_and_wheel() {
        use crate::model::{DisplayInfo, Kind, Percent};
        let info = |id: &str, kind| DisplayInfo {
            id: id.into(),
            index: 0,
            name: id.into(),
            kind,
        };
        let mut a = App::new(vec![info("B", Kind::Builtin), info("L", Kind::Ddc)]);
        a.on_read(0, Ok(Percent::new(50).unwrap()));
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        let area = Rect::new(0, 0, 78, 20);
        // Find the two bar rows by asking the layout.
        let bar_row = |a: &App, r: usize| {
            (0..20)
                .find(|y| matches!(ui::hit(area, a, 10, *y), Some(ui::Hit::Bar(i, _)) if i == r))
                .unwrap()
        };
        let (b0, b1) = (bar_row(&a, 0), bar_row(&a, 1));
        // Click on the far left of the external monitor's bar: selects it and sets 0.
        let e = on_mouse(
            &mut a,
            area,
            mouse(MouseEventKind::Down(MouseButton::Left), 2, b1),
        );
        assert_eq!(e, Effect::Write(vec![(1, Percent::new(0).unwrap())]));
        assert_eq!(a.selected, 1);
        // Dragging along the bar the press started on sets it.
        let drag = MouseEventKind::Drag(MouseButton::Left);
        assert!(matches!(
            on_mouse(&mut a, area, mouse(drag, 30, b1)),
            Effect::Write(_)
        ));
        on_mouse(
            &mut a,
            area,
            mouse(MouseEventKind::Up(MouseButton::Left), 30, b1),
        );
        // The wheel over the built-in steps it and selects it.
        let e = on_mouse(&mut a, area, mouse(MouseEventKind::ScrollUp, 30, b0 - 1));
        assert_eq!(e, Effect::Write(vec![(0, Percent::new(51).unwrap())]));
        assert_eq!(a.selected, 0);
        // A click on the name line only selects.
        let e = on_mouse(
            &mut a,
            area,
            mouse(MouseEventKind::Down(MouseButton::Left), 10, b1 - 1),
        );
        assert_eq!(e, Effect::None);
        assert_eq!(a.selected, 1);
    }

    #[test]
    fn drag_follows_the_column_from_the_bar_it_started_on() {
        use crate::model::{DisplayInfo, Kind, Percent};
        let info = |id: &str| DisplayInfo {
            id: id.into(),
            index: 0,
            name: id.into(),
            kind: Kind::Ddc,
        };
        let mut a = App::new(vec![info("A"), info("B")]);
        a.on_read(0, Ok(Percent::new(50).unwrap()));
        a.on_read(1, Ok(Percent::new(40).unwrap()));
        let area = Rect::new(0, 0, 78, 20);
        let bar_row = |a: &App, r: usize| {
            (0..20)
                .find(|y| matches!(ui::hit(area, a, 10, *y), Some(ui::Hit::Bar(i, _)) if i == r))
                .unwrap()
        };
        let (b0, b1) = (bar_row(&a, 0), bar_row(&a, 1));
        let pct = |v| Percent::new(v).unwrap();
        let (down, drag, up) = (
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        );
        // A drag that did not start on a bar does nothing, even over the selected bar.
        on_mouse(&mut a, area, mouse(down, 10, b1 - 1));
        assert_eq!(a.selected, 1);
        assert_eq!(on_mouse(&mut a, area, mouse(drag, 30, b1)), Effect::None);
        // Pressed on the second bar: the drag keeps setting it off its line, past both
        // ends and over the value column.
        assert!(matches!(
            on_mouse(&mut a, area, mouse(down, 30, b1)),
            Effect::Write(_)
        ));
        assert_eq!(a.drag_row, Some(1));
        let e = on_mouse(&mut a, area, mouse(drag, 77, 0));
        assert_eq!(e, Effect::Write(vec![(1, pct(100))]));
        let e = on_mouse(&mut a, area, mouse(drag, 0, b0));
        assert_eq!(e, Effect::Write(vec![(1, pct(0))]));
        assert_eq!(a.rows[0].level, app::Level::Known(pct(50)));
        // Releasing the button ends it.
        assert_eq!(on_mouse(&mut a, area, mouse(up, 0, b0)), Effect::None);
        assert_eq!(a.drag_row, None);
        assert_eq!(on_mouse(&mut a, area, mouse(drag, 40, b1)), Effect::None);
    }

    #[test]
    fn only_events_that_change_values_pause_the_refresh() {
        let k = |code, kind| TermEvent::Key(key(code, KeyModifiers::NONE, kind));
        let m = |kind| TermEvent::Mouse(mouse(kind, 1, 1));
        assert!(counts_as_input(&k(KeyCode::Right, KeyEventKind::Press)));
        assert!(counts_as_input(&k(KeyCode::Char('q'), KeyEventKind::Press)));
        assert!(!counts_as_input(&k(
            KeyCode::Char('x'),
            KeyEventKind::Press
        )));
        assert!(!counts_as_input(&k(KeyCode::Right, KeyEventKind::Release)));
        // Ctrl and Alt chords do nothing, so they do not pause it either; Ctrl+C quits.
        let chord = |c, mods| TermEvent::Key(key(KeyCode::Char(c), mods, KeyEventKind::Press));
        assert!(!counts_as_input(&chord('l', KeyModifiers::CONTROL)));
        assert!(!counts_as_input(&chord('r', KeyModifiers::ALT)));
        assert!(counts_as_input(&chord('c', KeyModifiers::CONTROL)));
        assert!(counts_as_input(&m(MouseEventKind::Down(MouseButton::Left))));
        assert!(counts_as_input(&m(MouseEventKind::Drag(MouseButton::Left))));
        assert!(counts_as_input(&m(MouseEventKind::ScrollUp)));
        assert!(counts_as_input(&m(MouseEventKind::ScrollDown)));
        assert!(!counts_as_input(&m(MouseEventKind::Moved)));
        assert!(!counts_as_input(&m(MouseEventKind::Up(MouseButton::Left))));
        assert!(!counts_as_input(&TermEvent::Resize(80, 24)));
        assert!(!counts_as_input(&TermEvent::FocusGained));
    }

    #[test]
    fn ignores_release() {
        assert_eq!(
            map_key(key(
                KeyCode::Right,
                KeyModifiers::NONE,
                KeyEventKind::Release
            )),
            None
        );
    }

    use crate::backend::BackendError;
    use crate::backend::fake::{FakeBackend, FakeDisplay};
    use crate::model::{Kind, Percent};

    fn pct(v: u8) -> Percent {
        Percent::new(v.into()).unwrap()
    }

    /// A backend whose display list cannot be read.
    struct Broken;

    impl Backend for Broken {
        fn discover(&self) -> Result<Vec<Discovered>, BackendError> {
            Err(BackendError::Unreachable("bus gone".into()))
        }
    }

    fn app_for(backend: &dyn Backend) -> App {
        App::new(
            backend
                .discover()
                .unwrap()
                .into_iter()
                .map(|d| d.info)
                .collect(),
        )
    }

    #[test]
    fn prepare_exit_codes() {
        let ok = FakeBackend::new(vec![FakeDisplay::builtin(50)]);
        assert_eq!(prepare(false, true, &ok).err(), Some(EXIT_BAD_ARGS));
        assert_eq!(prepare(true, false, &ok).err(), Some(EXIT_BAD_ARGS));
        // Not a terminal is reported before the displays are looked at.
        assert_eq!(prepare(false, false, &Broken).err(), Some(EXIT_BAD_ARGS));
        assert_eq!(prepare(true, true, &Broken).err(), Some(EXIT_DISPLAY));
        assert_eq!(prepare(true, true, &ok).map(|f| f.len()).ok(), Some(1));
    }

    #[test]
    fn drain_drops_results_from_before_a_reload() {
        let backend = FakeBackend::new(vec![FakeDisplay::external(Some(30))]);
        let mut a = app_for(&backend);
        let (tx, rx) = mpsc::channel();
        let ev = |generation, outcome| Event {
            generation,
            row: 0,
            outcome,
        };
        let read = |v| Outcome::Read {
            result: Ok(pct(v)),
            auto: None,
        };
        tx.send(ev(0, read(90))).unwrap();
        tx.send(ev(1, read(40))).unwrap();
        tx.send(ev(0, read(10))).unwrap();
        drain(&mut a, &rx, 1);
        assert_eq!(a.rows[0].level, app::Level::Known(pct(40)));
        // A stale failed write does not mark the new display's card.
        a.rows[0].sending = Some(pct(60));
        tx.send(ev(
            0,
            Outcome::Wrote {
                requested: pct(60),
                id: 0,
                result: Err("old".into()),
            },
        ))
        .unwrap();
        drain(&mut a, &rx, 1);
        assert_eq!(a.rows[0].error, None);
        assert_eq!(a.rows[0].sending, Some(pct(60)));
    }

    /// The automatic-brightness state read with the brightness reaches the app, unless it is
    /// from before the last reload.
    #[test]
    fn drain_passes_the_auto_brightness_state_on() {
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(50)]);
        let mut a = app_for(&backend);
        let (tx, rx) = mpsc::channel();
        let read = |generation, auto| Event {
            generation,
            row: 0,
            outcome: Outcome::Read {
                result: Ok(pct(50)),
                auto,
            },
        };
        tx.send(read(0, Some(true))).unwrap();
        drain(&mut a, &rx, 1);
        assert_eq!(a.rows[0].auto_brightness, None);
        tx.send(read(1, Some(true))).unwrap();
        drain(&mut a, &rx, 1);
        assert_eq!(a.rows[0].auto_brightness, Some(true));
        tx.send(read(1, Some(false))).unwrap();
        drain(&mut a, &rx, 1);
        assert_eq!(a.rows[0].auto_brightness, Some(false));
    }

    #[test]
    fn refresh_schedule() {
        let backend = FakeBackend::new(vec![
            FakeDisplay::builtin(50),
            FakeDisplay::external(Some(30)),
        ]);
        let mut a = app_for(&backend);
        assert_eq!(a.rows[1].info.kind, Kind::Ddc);
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let last = [t0, t0];
        // Still loading: never re-read.
        assert!(due_reads(&a.rows, &last, t0, ms(20_000)).is_empty());
        a.on_read(0, Ok(pct(50)));
        a.on_read(1, Ok(pct(30)));
        // Built-in about every 1 s, DDC about every 10 s. The last input is long past here,
        // so QUIET does not hide the built-in's pace.
        let past = [ms(2_000), ms(2_000)];
        assert!(due_reads(&a.rows, &past, t0, ms(2_999)).is_empty());
        assert_eq!(due_reads(&a.rows, &past, t0, ms(3_000)), vec![0]);
        assert_eq!(due_reads(&a.rows, &past, t0, ms(11_999)), vec![0]);
        assert_eq!(due_reads(&a.rows, &past, t0, ms(12_000)), vec![0, 1]);
        assert_eq!(due_reads(&a.rows, &last, t0, ms(999)), Vec::<usize>::new());
        assert_eq!(due_reads(&a.rows, &last, t0, ms(1_000)), vec![0]);
        assert_eq!(due_reads(&a.rows, &last, t0, ms(9_999)), vec![0]);
        assert_eq!(due_reads(&a.rows, &last, t0, ms(10_000)), vec![0, 1]);
        // Nothing within QUIET of the last input, however long ago the last read.
        assert!(due_reads(&a.rows, &last, ms(19_500), ms(20_000)).is_empty());
        assert_eq!(
            due_reads(&a.rows, &last, ms(19_000), ms(20_000)),
            vec![0, 1]
        );
        // No re-read while a value is on its way.
        a.rows[0].sending = Some(pct(70));
        assert_eq!(due_reads(&a.rows, &last, t0, ms(20_000)), vec![1]);
        a.rows[0].sending = None;
        // A changed DDC value gets its confirming read after CONFIRM, not 10 s.
        a.on_read(1, Ok(pct(45)));
        assert_eq!(a.rows[1].unconfirmed, Some(pct(45)));
        let last = [ms(5_000), ms(5_000)];
        assert!(due_reads(&a.rows, &last, t0, ms(5_299)).is_empty());
        assert_eq!(due_reads(&a.rows, &last, t0, ms(5_300)), vec![1]);
        // That one quick read only: when it fails, or disagrees, the held value is dropped
        // and the DDC pace is back to about every 10 s.
        let last = [ms(5_300), ms(5_300)];
        a.on_read(1, Err("no reply".into()));
        assert!(!due_reads(&a.rows, &last, t0, ms(15_299)).contains(&1));
        assert!(due_reads(&a.rows, &last, t0, ms(15_300)).contains(&1));
        a.on_read(1, Ok(pct(50)));
        assert!(due_reads(&a.rows, &last, t0, ms(5_600)).contains(&1));
        a.on_read(1, Ok(pct(55)));
        assert!(!due_reads(&a.rows, &last, t0, ms(15_299)).contains(&1));
        assert!(due_reads(&a.rows, &last, t0, ms(15_300)).contains(&1));
    }

    #[test]
    fn scan_schedule_and_change_check() {
        let t0 = Instant::now();
        assert!(!scan_due(t0, t0 + Duration::from_millis(1_999)));
        assert!(scan_due(t0, t0 + SCAN));
        let one = FakeBackend::new(vec![FakeDisplay::builtin(50)]);
        let two = FakeBackend::new(vec![
            FakeDisplay::builtin(50),
            FakeDisplay::external(Some(30)),
        ]);
        let a = app_for(&one);
        assert!(!displays_changed(&one, &a));
        assert!(displays_changed(&two, &a));
        assert!(displays_changed(&FakeBackend::default(), &a));
        // A failed check is not taken as every display gone.
        assert!(!displays_changed(&Broken, &a));
    }

    /// Receives events until one from `generation` arrives.
    fn next_of(rx: &Receiver<Event>, generation: u64) -> Event {
        loop {
            let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            if ev.generation == generation {
                return ev;
            }
        }
    }

    #[test]
    fn reload_lets_the_old_write_land_before_the_new_read() {
        let d = FakeDisplay::external(Some(40)).slow_writes(Duration::from_millis(200));
        let backend = FakeBackend::new(vec![d.clone()]);
        let (tx, rx) = mpsc::channel();
        let (infos, mut w) = Workers::start(backend.discover().unwrap(), tx);
        let mut a = App::new(infos);
        assert!(matches!(next_of(&rx, 0).outcome, Outcome::Read { .. }));
        w.current[0].set(pct(50), 1);
        w.reload(&backend, &mut a, Duration::from_secs(10));
        assert_eq!(w.generation, 1);
        assert!(w.retired.is_empty());
        assert_eq!(d.writes(), vec![50]);
        // The new worker's first read sees the value the old one wrote.
        assert_eq!(
            next_of(&rx, 1).outcome,
            Outcome::Read {
                result: Ok(pct(50)),
                auto: None
            }
        );
        assert!(w.finish(Duration::from_secs(5)));
    }

    #[test]
    fn reload_and_quit_waits_are_bounded_and_quit_flushes_retired_workers() {
        let d = FakeDisplay::external(Some(40));
        let backend = FakeBackend::new(vec![d.clone()]);
        let mut found = backend.discover().unwrap();
        let (control, started, release) = writer::gate::gated(found.remove(0).control);
        found.push(Discovered {
            info: app_for(&backend).rows[0].info.clone(),
            control,
            pairing_guessed: false,
        });
        let (tx, rx) = mpsc::channel();
        let (infos, mut w) = Workers::start(found, tx);
        let mut a = App::new(infos);
        next_of(&rx, 0);
        w.current[0].set(pct(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        // The old write is stuck: the reload gives up waiting and keeps it as retired.
        w.reload(&backend, &mut a, Duration::from_millis(50));
        assert_eq!((w.current.len(), w.retired.len()), (1, 1));
        // Quitting waits for it too, but only up to its limit.
        let t = Instant::now();
        assert!(!w.finish(Duration::from_millis(100)));
        assert!(t.elapsed() < Duration::from_secs(2));
        // Once the write can go through, quitting sees it land.
        drop(release);
        assert!(w.finish(Duration::from_secs(5)));
        assert_eq!(d.writes(), vec![50]);
    }

    #[test]
    fn reload_notes_a_guessed_ddc_pairing() {
        let plain = FakeBackend::new(vec![FakeDisplay::builtin(50)]);
        let guessed = FakeBackend::new(vec![
            FakeDisplay::builtin(50),
            FakeDisplay::new("A", "Left", Kind::Ddc, Some(10)).guessed_pairing(),
            FakeDisplay::new("B", "Right", Kind::Ddc, Some(20)).guessed_pairing(),
        ]);
        let (tx, _rx) = mpsc::channel();
        let (infos, mut w) = Workers::start(plain.discover().unwrap(), tx);
        let mut a = App::new(infos);
        assert_eq!(a.visible_hint(), None);
        w.reload(&guessed, &mut a, Duration::from_secs(5));
        assert_eq!(
            a.visible_hint(),
            Some("could not tell Left, Right apart; DDC pairing is a guess")
        );
        // A tip, not an error.
        assert_eq!(a.status, None);
        assert!(w.finish(Duration::from_secs(5)));
    }

    #[test]
    fn failed_reload_shows_no_cards_and_the_reason() {
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(50)]);
        let (tx, _rx) = mpsc::channel();
        let (infos, mut w) = Workers::start(backend.discover().unwrap(), tx);
        let mut a = App::new(infos);
        w.reload(&Broken, &mut a, Duration::from_secs(5));
        assert!(a.rows.is_empty() && w.current.is_empty() && w.last_read.is_empty());
        assert_eq!(
            a.status.as_deref(),
            Some("reload failed: unreachable: bus gone")
        );
        assert!(w.finish(Duration::from_secs(5)));
    }

    /// The visible text of the screen `app` draws, one string per line.
    fn screen_text(app: &App) -> String {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut t = Terminal::new(TestBackend::new(78, 14)).unwrap();
        t.draw(|f| ui::render(f, app)).unwrap();
        let buf = t.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    /// A worker whose writes are held by the gate until released.
    fn gated_start(
        d: &FakeDisplay,
    ) -> (
        Workers,
        App,
        Receiver<Event>,
        Receiver<u8>,
        mpsc::Sender<()>,
    ) {
        let backend = FakeBackend::new(vec![d.clone()]);
        let mut found = backend.discover().unwrap();
        let (control, started, release) = writer::gate::gated(found.remove(0).control);
        found.push(Discovered {
            info: app_for(&backend).rows[0].info.clone(),
            control,
            pairing_guessed: false,
        });
        let (tx, rx) = mpsc::channel();
        let (infos, w) = Workers::start(found, tx);
        (w, App::new(infos), rx, started, release)
    }

    #[test]
    fn a_worker_stuck_since_an_earlier_reload_does_not_hold_up_the_next() {
        let d = FakeDisplay::external(Some(40));
        let backend = FakeBackend::new(vec![d.clone()]);
        let (mut w, mut a, rx, started, release) = gated_start(&d);
        next_of(&rx, 0);
        w.current[0].set(pct(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        w.reload(&backend, &mut a, Duration::from_millis(50));
        assert_eq!(w.retired.len(), 1);
        // The new worker waits for the stuck one, so its first read has not gone out.
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        // It has nothing pending: the next reload does not wait out the full limit for the
        // old stuck write.
        let t = Instant::now();
        w.reload(&backend, &mut a, Duration::from_secs(3));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert_eq!(w.retired.len(), 1);
        // The stuck write is still not lost: quitting sees it land.
        drop(release);
        assert!(w.finish(Duration::from_secs(5)));
        assert_eq!(d.writes(), vec![50]);
    }

    /// A reload that gives up waiting for a stuck write keeps the new worker for that display
    /// from sending until the old one ends: the card stays loading, a value set on it waits,
    /// and the old write cannot land after the newer one.
    #[test]
    fn a_new_worker_waits_for_the_old_stuck_write_before_sending() {
        let d = FakeDisplay::external(Some(40));
        let backend = FakeBackend::new(vec![d.clone()]);
        let (mut w, mut a, rx, started, release) = gated_start(&d);
        next_of(&rx, 0);
        w.current[0].set(pct(30), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(30));
        w.reload(&backend, &mut a, Duration::from_millis(50));
        assert_eq!(w.retired.len(), 1);
        // The new card stays loading while the old write runs.
        thread::sleep(Duration::from_millis(100));
        drain(&mut a, &rx, w.generation);
        assert_eq!(a.rows[0].level, app::Level::Loading);
        // A click on its bar is still taken; the value waits.
        let Effect::Write(changes) = a.set_value(0, pct(80)) else {
            panic!("80 is written");
        };
        send_writes(&a, &w, changes);
        thread::sleep(Duration::from_millis(100));
        assert!(d.writes().is_empty());
        drop(release);
        // The old write lands first; then the new worker reads, and writes 80.
        let end = Instant::now() + Duration::from_secs(5);
        while d.writes().len() < 2 && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(d.writes(), vec![30, 80]);
        assert!(w.finish(Duration::from_secs(5)));
        drain(&mut a, &rx, w.generation);
        assert_eq!(a.rows[0].level, app::Level::Known(pct(80)));
        assert_eq!(a.rows[0].sending, None);
    }

    #[test]
    fn reloading_note_shows_over_an_error_during_the_wait() {
        let d = FakeDisplay::external(Some(40));
        let backend = FakeBackend::new(vec![d.clone()]);
        let (mut w, mut a, rx, started, release) = gated_start(&d);
        next_of(&rx, 0);
        a.status = Some("unknown DYUTI_THEME 'neon'; themes: …".into());
        // A write is on its way, so the reload has to wait for it.
        w.current[0].set(pct(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        let mut drawn = String::new();
        reload_with_note(&mut a, &mut w, &backend, Duration::from_millis(50), |app| {
            drawn = screen_text(app);
            Ok(())
        })
        .unwrap();
        assert!(drawn.contains("reloading…"), "{drawn}");
        assert!(!drawn.contains("DYUTI_THEME"), "{drawn}");
        // The reload clears the note.
        assert_eq!(a.visible_hint(), None);
        drop(release);
        assert!(w.finish(Duration::from_secs(5)));
    }

    #[test]
    fn reloading_note_shows_over_the_result_of_u_or_m_during_the_wait() {
        for k in [Key::Match, Key::Undo] {
            let d = FakeDisplay::external(Some(40));
            let backend = FakeBackend::new(vec![d.clone()]);
            let (mut w, mut a, rx, started, release) = gated_start(&d);
            let Outcome::Read { result, .. } = next_of(&rx, 0).outcome else {
                panic!("the first read comes first");
            };
            a.on_read(0, result);
            // The result of `m` or `u` shows for a while.
            a.on_key(k);
            let result = a.visible_hint().expect("a result shows").to_owned();
            // A write is on its way, so the reload has to wait for it.
            w.current[0].set(pct(50), 1);
            assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
            let mut drawn = String::new();
            reload_with_note(&mut a, &mut w, &backend, Duration::from_millis(50), |app| {
                drawn = screen_text(app);
                Ok(())
            })
            .unwrap();
            assert!(drawn.contains("reloading…"), "{k:?}: {drawn}");
            assert!(!drawn.contains(&result), "{k:?}: {drawn}");
            drop(release);
            assert!(w.finish(Duration::from_secs(5)));
        }
    }

    /// Discovery of `displays` with display `i`'s writes held by a gate until released.
    fn discover_gated(
        displays: &[FakeDisplay],
        i: usize,
    ) -> (Vec<Discovered>, Receiver<u8>, mpsc::Sender<()>) {
        let mut found = FakeBackend::new(displays.to_vec()).discover().unwrap();
        let d = found.remove(i);
        let (control, started, release) = writer::gate::gated(d.control);
        found.insert(
            i,
            Discovered {
                info: d.info,
                control,
                pairing_guessed: d.pairing_guessed,
            },
        );
        (found, started, release)
    }

    /// Receives events from `generation` until `n` reads have come, for at most `limit`.
    /// The rows they were for, in order.
    fn reads_of(rx: &Receiver<Event>, generation: u64, n: usize, limit: Duration) -> Vec<usize> {
        let end = Instant::now() + limit;
        let mut rows = Vec::new();
        while rows.len() < n {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(ev) = rx.recv_timeout(left) else { break };
            if ev.generation == generation && matches!(ev.outcome, Outcome::Read { .. }) {
                rows.push(ev.row);
            }
        }
        rows
    }

    /// A write stuck past a reload holds up only the new worker for that display: the
    /// built-in and another external monitor are read and set at once.
    #[test]
    fn only_the_same_display_waits_for_a_stuck_write() {
        let displays = [
            FakeDisplay::builtin(50),
            FakeDisplay::new("X", "Left", Kind::Ddc, Some(10)),
            FakeDisplay::new("Y", "Right", Kind::Ddc, Some(20)),
        ];
        let backend = FakeBackend::new(displays.to_vec());
        let (found, started, release) = discover_gated(&displays, 1);
        let (tx, rx) = mpsc::channel();
        let (infos, mut w) = Workers::start(found, tx);
        let mut a = App::new(infos);
        assert_eq!(reads_of(&rx, 0, 3, Duration::from_secs(5)).len(), 3);
        w.current[1].set(pct(30), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(30));
        w.reload(&backend, &mut a, Duration::from_millis(50));
        assert_eq!(w.retired.len(), 1);
        // The built-in and the other monitor are read; the stuck one's display is not.
        let mut rows = reads_of(&rx, 1, 2, Duration::from_secs(5));
        rows.sort_unstable();
        assert_eq!(rows, vec![0, 2]);
        assert!(reads_of(&rx, 1, 1, Duration::from_millis(100)).is_empty());
        // A value set on the built-in is written while the old write is still held.
        w.current[0].set(pct(60), 2);
        let end = Instant::now() + Duration::from_secs(5);
        while displays[0].writes().is_empty() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(displays[0].writes(), vec![60]);
        assert!(displays[1].writes().is_empty());
        drop(release);
        assert_eq!(reads_of(&rx, 1, 1, Duration::from_secs(5)), vec![1]);
        assert!(w.finish(Duration::from_secs(5)));
    }

    /// Under a guessed DDC pairing a reload can give one monitor's channel to the other, so
    /// every new DDC worker waits for a stuck DDC write; the built-in does not.
    #[test]
    fn a_guessed_pairing_makes_every_ddc_display_wait_for_a_stuck_write() {
        let displays = [
            FakeDisplay::builtin(50),
            FakeDisplay::new("X", "Left", Kind::Ddc, Some(10)).guessed_pairing(),
            FakeDisplay::new("Y", "Right", Kind::Ddc, Some(20)).guessed_pairing(),
        ];
        let backend = FakeBackend::new(displays.to_vec());
        let (found, started, release) = discover_gated(&displays, 1);
        let (tx, rx) = mpsc::channel();
        let (infos, mut w) = Workers::start(found, tx);
        let mut a = App::new(infos);
        assert_eq!(reads_of(&rx, 0, 3, Duration::from_secs(5)).len(), 3);
        w.current[1].set(pct(30), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(30));
        w.reload(&backend, &mut a, Duration::from_millis(50));
        // Only the built-in is read while the old write is held.
        assert_eq!(reads_of(&rx, 1, 1, Duration::from_secs(5)), vec![0]);
        assert!(reads_of(&rx, 1, 1, Duration::from_millis(150)).is_empty());
        w.current[2].set(pct(70), 2);
        thread::sleep(Duration::from_millis(50));
        assert!(displays[2].writes().is_empty());
        drop(release);
        let mut rows = reads_of(&rx, 1, 2, Duration::from_secs(5));
        rows.sort_unstable();
        assert_eq!(rows, vec![1, 2]);
        assert!(w.finish(Duration::from_secs(5)));
        assert_eq!(displays[2].writes(), vec![70]);
    }

    /// A value typed while the old write is stuck waits behind it. The next reload does not
    /// wait for it, and it is not lost: it lands once the stuck write ends, before the new
    /// worker's first read.
    #[test]
    fn a_value_held_behind_a_stuck_write_does_not_hold_up_the_next_reload() {
        let d = FakeDisplay::external(Some(40));
        let backend = FakeBackend::new(vec![d.clone()]);
        let (mut w, mut a, rx, started, release) = gated_start(&d);
        next_of(&rx, 0);
        w.current[0].set(pct(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        w.reload(&backend, &mut a, Duration::from_millis(50));
        w.current[0].set(pct(40), 2);
        let t = Instant::now();
        w.reload(&backend, &mut a, Duration::from_secs(3));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert_eq!(w.retired.len(), 2);
        assert!(d.writes().is_empty());
        drop(release);
        // The newest worker reads only after 40 has landed.
        assert_eq!(
            next_of(&rx, 2).outcome,
            Outcome::Read {
                result: Ok(pct(40)),
                auto: None
            }
        );
        assert_eq!(d.writes(), vec![50, 40]);
        assert!(w.finish(Duration::from_secs(5)));
    }

    /// Spec "Quit while the old write is stuck": quitting waits at most its limit, and the
    /// value typed behind the stuck write is not sent while that write runs.
    #[test]
    fn quit_while_the_old_write_is_stuck_does_not_send_the_value_behind_it() {
        let d = FakeDisplay::external(Some(40));
        let backend = FakeBackend::new(vec![d.clone()]);
        let (mut w, mut a, rx, started, release) = gated_start(&d);
        next_of(&rx, 0);
        w.current[0].set(pct(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        w.reload(&backend, &mut a, Duration::from_millis(50));
        w.current[0].set(pct(40), 2);
        let t = Instant::now();
        assert!(!w.finish(Duration::from_millis(100)));
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        // Neither the stuck 50 nor the 40 behind it has gone out.
        assert!(d.writes().is_empty());
        drop(release);
        assert!(w.finish(Duration::from_secs(5)));
    }

    /// Quit or a terminal error: the terminal is given back before the wait for the last
    /// writes, and those writes still land before the return.
    #[test]
    fn a_terminal_error_still_sends_the_last_values() {
        for end in ["quit", "error"] {
            let d = FakeDisplay::external(Some(40)).slow_writes(Duration::from_millis(200));
            let backend = FakeBackend::new(vec![d.clone()]);
            let mut at_restore = None;
            let result = event_loop(
                backend.discover().unwrap(),
                Options::default(),
                |app, workers, _rx| {
                    app.on_key(Key::Digit(7));
                    app.on_key(Key::Digit(0));
                    let Effect::Write(changes) = app.on_key(Key::Enter) else {
                        panic!("70 is written");
                    };
                    send_writes(app, workers, changes);
                    match end {
                        "quit" => Ok(()),
                        _ => Err(std::io::Error::other("tty gone")),
                    }
                },
                || at_restore = Some(d.writes()),
            );
            // The terminal was given back while the write was still on its way.
            assert_eq!(at_restore, Some(vec![]), "{end}");
            // It landed before the return.
            assert_eq!(d.writes(), vec![70], "{end}");
            let want = match end {
                "quit" => (EXIT_OK, None),
                _ => (
                    EXIT_TERMINAL,
                    Some("dyuti: terminal error: tty gone".into()),
                ),
            };
            assert_eq!(exit_status(result), want);
        }
    }

    #[test]
    fn pairing_note_at_start_with_the_theme_warning_over_it() {
        let backend = FakeBackend::new(vec![
            FakeDisplay::builtin(50),
            FakeDisplay::new("A", "Left", Kind::Ddc, Some(10)).guessed_pairing(),
            FakeDisplay::new("B", "Right", Kind::Ddc, Some(20)).guessed_pairing(),
        ]);
        let note = "could not tell Left, Right apart; DDC pairing is a guess";
        let options = Options::parse(Some("neon"), None, false);
        let result = event_loop(
            backend.discover().unwrap(),
            options,
            |app, _, _| {
                let s = screen_text(app);
                assert!(s.contains("unknown DYUTI_THEME 'neon'"), "{s}");
                assert!(!s.contains(note), "{s}");
                // The warning is an error: bold, in the error colour.
                let warning = text_style(app, "unknown DYUTI_THEME").expect("drawn");
                assert_eq!(warning, (Some(theme::get(app.theme).error), true));
                // Once the warning clears, the note shows again.
                app.on_key(Key::Down);
                let s = screen_text(app);
                assert!(s.contains(note), "{s}");
                assert!(!s.contains("DYUTI_THEME"), "{s}");
                Ok(())
            },
            || {},
        );
        assert!(result.is_ok());
        // With no warning, the note shows from the start, in the colour of a `u` or `m`
        // result and not in bold.
        let result = event_loop(
            backend.discover().unwrap(),
            Options::default(),
            |app, _, _| {
                assert!(screen_text(app).contains(note));
                let (fg, bold) = text_style(app, note).expect("the note is drawn");
                assert_eq!(fg, Some(theme::get(app.theme).badge));
                assert!(!bold);
                Ok(())
            },
            || {},
        );
        assert!(result.is_ok());
    }

    /// The colour and boldness of the first cell of `text` on the screen `app` draws.
    fn text_style(app: &App, text: &str) -> Option<(Option<ratatui::style::Color>, bool)> {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        use ratatui::style::Modifier;
        let mut t = Terminal::new(TestBackend::new(78, 14)).unwrap();
        t.draw(|f| ui::render(f, app)).unwrap();
        let buf = t.backend().buffer();
        let first = text.chars().next()?.to_string();
        for y in 0..buf.area.height {
            let line: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if let Some(byte) = line.find(text) {
                // Columns, not bytes: count the cells before the match.
                let x = line[..byte].chars().count() as u16;
                let cell = &buf[(x, y)];
                assert_eq!(cell.symbol(), first);
                let style = cell.style();
                return Some((style.fg, style.add_modifier.contains(Modifier::BOLD)));
            }
        }
        None
    }

    #[test]
    fn wheel_outside_any_card_steps_the_selected_display() {
        let backend = FakeBackend::new(vec![
            FakeDisplay::builtin(50),
            FakeDisplay::external(Some(40)),
        ]);
        let mut a = app_for(&backend);
        a.on_read(0, Ok(pct(50)));
        a.on_read(1, Ok(pct(40)));
        a.on_key(Key::Down);
        let area = Rect::new(0, 0, 78, 20);
        let y = (0..20)
            .rev()
            .find(|y| ui::hit(area, &a, 10, *y).is_none())
            .unwrap();
        let e = on_mouse(&mut a, area, mouse(MouseEventKind::ScrollDown, 10, y));
        assert_eq!(e, Effect::Write(vec![(1, pct(39))]));
        let e = on_mouse(&mut a, area, mouse(MouseEventKind::ScrollUp, 10, y));
        assert_eq!(e, Effect::Write(vec![(1, pct(40))]));
        assert_eq!(a.selected, 1);
    }

    /// A writer into a shared buffer, so the test can see what was written when.
    struct Shared<'a>(&'a std::cell::RefCell<Vec<u8>>);

    impl Write for Shared<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn panic_hook_turns_mouse_reporting_off_before_restoring_the_screen() {
        let out = std::cell::RefCell::new(Vec::new());
        let mut seen_at_restore = None;
        on_panic(&"boom", &mut Shared(&out), |info| {
            assert_eq!(*info, "boom");
            seen_at_restore = Some(String::from_utf8_lossy(&out.borrow()).into_owned());
        });
        let seen = seen_at_restore.expect("the screen is restored");
        // DisableMouseCapture: normal, button-event, any-event and SGR reporting off.
        for code in ["\x1b[?1000l", "\x1b[?1002l", "\x1b[?1003l", "\x1b[?1006l"] {
            assert!(seen.contains(code), "{code:?} not in {seen:?}");
        }
    }

    #[test]
    fn terminal_setup_failure_is_undone_and_reported() {
        let mut undone = false;
        let r: Result<(), String> = init_terminal(
            || Err(std::io::Error::other("no alternate screen")),
            || undone = true,
        );
        assert_eq!(
            r,
            Err("dyuti: terminal error: no alternate screen".to_owned())
        );
        assert!(undone);
        let mut undone = false;
        assert_eq!(init_terminal(|| Ok(5), || undone = true), Ok(5));
        assert!(!undone);
    }
}
