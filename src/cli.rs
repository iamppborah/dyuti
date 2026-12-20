//! `dyuti list` and `dyuti set`: one-shot commands with text or `--json` output.

use std::ffi::OsString;
use std::io::Write;
use std::thread;

use clap::error::ErrorKind;
use clap::{Parser, Subcommand};

use crate::backend::{self, Backend, BackendError, Discovered};
use crate::model::Percent;
use crate::output::{self, ErrorCode, ListEntry, ListJson, SetEntry, SetJson};
use crate::select::{self, SelectError};

pub const EXIT_OK: i32 = 0;
pub const EXIT_BAD_ARGS: i32 = 2;
pub const EXIT_DISPLAY: i32 = 3;

#[derive(Parser, Debug)]
#[command(
    name = "dyuti",
    version,
    about = "Display brightness for macOS. Run with no arguments for the TUI."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// List displays with id, index, name, kind and brightness.
    List {
        /// Print one JSON object for scripts.
        #[arg(long)]
        json: bool,
    },
    /// Set brightness on one display or all of them.
    Set {
        /// `all`, a display id (UUID), a list index, or part of a display name. May start
        /// with `-` (such as `-in` for "Built-in"); put `--` first to pass one that looks like a flag.
        #[arg(allow_hyphen_values = true)]
        display: String,
        /// Brightness percent, an integer from 0 to 100.
        #[arg(allow_hyphen_values = true)]
        percent: String,
        /// Print one JSON object for scripts.
        #[arg(long)]
        json: bool,
    },
}

/// Process entry point: the TUI with no arguments, else the CLI.
pub fn main_entry() -> i32 {
    // args_os: an argument that is not valid UTF-8 becomes a clap error (exit 2), not a panic.
    let args: Vec<OsString> = std::env::args_os().collect();
    #[cfg(target_os = "macos")]
    {
        let backend = crate::backend::macos::MacBackend::new();
        if args.len() <= 1 {
            return crate::tui::run(&backend);
        }
        run(
            &args,
            &backend,
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = args;
        eprintln!("dyuti: macOS only");
        1
    }
}

/// A clap error as one line for JSON: every line before `Usage:`, so a missing argument's
/// name (on the line after the header) is kept.
fn json_message(rendered: &str) -> String {
    let msg = rendered
        .lines()
        .take_while(|l| !l.starts_with("Usage:"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let msg = msg.trim_start_matches("error: ");
    if msg.is_empty() {
        "bad arguments".to_owned()
    } else {
        msg.to_owned()
    }
}

/// Runs one CLI invocation against `backend`. `args[0]` is the program name.
pub fn run(
    args: &[OsString],
    backend: &dyn Backend,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // `--json` after `--` is a display name, not the flag.
    let wants_json = args
        .iter()
        .skip(1)
        .take_while(|a| *a != "--")
        .any(|a| a == "--json");
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(e) => {
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) {
                let _ = write!(out, "{}", e.render());
                return EXIT_OK;
            }
            if wants_json {
                let msg = json_message(&e.render().to_string());
                let _ = writeln!(out, "{}", output::error_json(ErrorCode::BadArguments, &msg));
            }
            let _ = write!(err, "{}", e.render());
            return EXIT_BAD_ARGS;
        }
    };
    match cli.command {
        None => {
            // Only reached with flags but no subcommand, which clap rejects; keep it explicit.
            let _ = writeln!(
                err,
                "dyuti: run without arguments for the TUI, or use `list` / `set`"
            );
            EXIT_BAD_ARGS
        }
        Some(Command::List { json }) => list(backend, json, out, err),
        Some(Command::Set {
            display,
            percent,
            json,
        }) => set(backend, &display, &percent, json, out, err),
    }
}

fn fail(
    json: bool,
    code: ErrorCode,
    message: &str,
    exit: i32,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if json {
        let _ = writeln!(out, "{}", output::error_json(code, message));
    }
    let _ = writeln!(err, "dyuti: {message}");
    exit
}

/// Prints a note that some displays' DDC pairing is a guess. On stderr only, so stdout
/// (and the JSON) stays the same.
fn note(note: Option<String>, err: &mut dyn Write) {
    if let Some(n) = note {
        let _ = writeln!(err, "dyuti: note: {n}");
    }
}

fn discover(backend: &dyn Backend) -> Result<Vec<Discovered>, BackendError> {
    backend.discover()
}

fn list(backend: &dyn Backend, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let found = match discover(backend) {
        Ok(f) => f,
        Err(e) => {
            return fail(
                json,
                ErrorCode::NoDisplay,
                &e.to_string(),
                EXIT_DISPLAY,
                out,
                err,
            );
        }
    };
    note(backend::pairing_note(&found), err);
    let (infos, mut controls): (Vec<_>, Vec<_>) =
        found.into_iter().map(|d| (d.info, d.control)).unzip();
    // One thread per display: a slow monitor never stacks on top of the others.
    let readings: Vec<(Option<Percent>, Option<bool>)> = thread::scope(|s| {
        let handles: Vec<_> = controls
            .iter_mut()
            .map(|c| s.spawn(move || (c.read().ok(), c.auto_brightness())))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or((None, None)))
            .collect()
    });
    let entries: Vec<ListEntry> = infos
        .iter()
        .zip(readings)
        .map(|(i, (b, auto))| ListEntry::new(i, b, auto))
        .collect();
    if json {
        let _ = writeln!(out, "{}", output::json(&ListJson { displays: entries }));
    } else {
        let _ = write!(out, "{}", output::list_text(&entries));
    }
    EXIT_OK
}

fn parse_percent(s: &str) -> Option<Percent> {
    s.parse::<i64>().ok().and_then(Percent::new)
}

fn set(
    backend: &dyn Backend,
    target: &str,
    percent: &str,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(percent) = parse_percent(percent) else {
        let msg = format!("percent must be an integer from 0 to 100, got '{percent}'");
        return fail(json, ErrorCode::BadArguments, &msg, EXIT_BAD_ARGS, out, err);
    };
    // An empty argument (say an unset shell variable) is a mistake, not "every name".
    if target.trim().is_empty() {
        let msg = "display must not be empty: give `all`, an id, an index or part of a name";
        return fail(json, ErrorCode::BadArguments, msg, EXIT_BAD_ARGS, out, err);
    }
    let found = match discover(backend) {
        Ok(f) => f,
        Err(e) => {
            return fail(
                json,
                ErrorCode::NoDisplay,
                &e.to_string(),
                EXIT_DISPLAY,
                out,
                err,
            );
        }
    };
    let infos: Vec<_> = found.iter().map(|d| d.info.clone()).collect();
    let picked = match select::resolve(target, &infos) {
        Ok(p) => p,
        Err(SelectError::Ambiguous(names)) => {
            let msg = format!(
                "'{target}' matches more than one display: {}",
                names.join(", ")
            );
            return fail(
                json,
                ErrorCode::AmbiguousDisplay,
                &msg,
                EXIT_BAD_ARGS,
                out,
                err,
            );
        }
        Err(SelectError::NoMatch) => {
            let msg = format!("no display matches '{target}'");
            return fail(json, ErrorCode::NoDisplay, &msg, EXIT_DISPLAY, out, err);
        }
    };
    let guess_note = backend::pairing_note(&found);
    let mut targets: Vec<Discovered> = found
        .into_iter()
        .enumerate()
        .filter(|(i, _)| picked.contains(i))
        .map(|(_, d)| d)
        .collect();
    // Only when a guessed display is about to be set; setting another one needs no note.
    if targets.iter().any(|d| d.pairing_guessed) {
        note(guess_note, err);
    }
    let results: Vec<Result<Percent, String>> = thread::scope(|s| {
        let handles: Vec<_> = targets
            .iter_mut()
            .map(|d| s.spawn(move || d.control.write(percent).map_err(|e| e.to_string())))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("internal error".into())))
            .collect()
    });
    let entries: Vec<SetEntry> = targets
        .iter()
        .zip(results)
        .map(|(d, r)| SetEntry::new(&d.info, r))
        .collect();
    let all_ok = entries.iter().all(|e| e.ok);
    if json {
        let _ = writeln!(out, "{}", output::json(&SetJson { results: entries }));
    } else {
        for e in &entries {
            match (&e.brightness, &e.error) {
                (Some(p), _) => {
                    let _ = writeln!(out, "{}: {p}", e.name);
                }
                (None, Some(msg)) => {
                    let _ = writeln!(err, "{}: failed: {msg}", e.name);
                }
                (None, None) => {}
            }
        }
    }
    if all_ok { EXIT_OK } else { EXIT_DISPLAY }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake::{FakeBackend, FakeDisplay};

    struct Outcome {
        code: i32,
        out: String,
        err: String,
    }

    fn run_with(backend: &FakeBackend, args: &[&str]) -> Outcome {
        let argv: Vec<OsString> = std::iter::once("dyuti")
            .chain(args.iter().copied())
            .map(OsString::from)
            .collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&argv, backend, &mut out, &mut err);
        Outcome {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn two() -> (FakeBackend, FakeDisplay, FakeDisplay) {
        let b = FakeDisplay::builtin(62);
        let ext = FakeDisplay::external(Some(30));
        (FakeBackend::new(vec![b.clone(), ext.clone()]), b, ext)
    }

    #[test]
    fn list_text_two_displays() {
        let (backend, _, _) = two();
        let o = run_with(&backend, &["list"]);
        assert_eq!(o.code, 0);
        let lines: Vec<&str> = o.out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("1  Built-in Display  builtin   62%"));
        assert!(lines[1].starts_with("2  External Monitor  ddc       30%"));
    }

    #[test]
    fn list_unknown_brightness_is_question_mark_exit_0() {
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(62), FakeDisplay::external(None)]);
        let o = run_with(&backend, &["list"]);
        assert_eq!(o.code, 0);
        assert!(o.out.lines().nth(1).unwrap().contains("  ?  "));
        let j = run_with(&backend, &["list", "--json"]);
        assert!(j.out.contains(r#""brightness":null"#));
    }

    #[test]
    fn list_deaf_monitor_is_unknown() {
        let ext = FakeDisplay::external(Some(30))
            .failing_reads(BackendError::Unreachable("no ack".into()));
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(62), ext]);
        let o = run_with(&backend, &["list", "--json"]);
        assert_eq!(o.code, 0);
        assert!(o.out.contains(r#""kind":"ddc","brightness":null"#));
    }

    #[test]
    fn list_json_one_display() {
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(62)]);
        let o = run_with(&backend, &["list", "--json"]);
        assert_eq!(
            o.out.trim(),
            r#"{"displays":[{"id":"11111111-1111-1111-1111-111111111111","index":1,"name":"Built-in Display","kind":"builtin","brightness":62,"auto_brightness":null}]}"#
        );
    }

    #[test]
    fn list_shows_auto_brightness_for_the_builtin_only() {
        let b = FakeDisplay::builtin(62).with_auto_brightness(Some(true));
        let ext = FakeDisplay::external(Some(30)).with_auto_brightness(Some(true));
        let backend = FakeBackend::new(vec![b, ext]);
        let j = run_with(&backend, &["list", "--json"]);
        assert!(
            j.out
                .contains(r#""kind":"builtin","brightness":62,"auto_brightness":true"#)
        );
        assert!(
            j.out
                .contains(r#""kind":"ddc","brightness":30,"auto_brightness":null"#)
        );
        let t = run_with(&backend, &["list"]);
        let lines: Vec<&str> = t.out.lines().collect();
        assert!(lines[0].ends_with("  auto-brightness on"));
        assert!(!lines[1].contains("auto-brightness"));
    }

    #[test]
    fn set_by_index_and_name() {
        let (backend, b, ext) = two();
        let o = run_with(&backend, &["set", "1", "40"]);
        assert_eq!((o.code, o.out.trim()), (0, "Built-in Display: 40%"));
        assert_eq!(b.writes(), vec![40]);
        assert_eq!(run_with(&backend, &["set", "external", "50"]).code, 0);
        assert_eq!(ext.writes(), vec![50]);
    }

    #[test]
    fn set_by_id_any_case() {
        let (backend, _, ext) = two();
        assert_eq!(
            run_with(
                &backend,
                &["set", "22222222-2222-2222-2222-222222222222", "5"]
            )
            .code,
            0
        );
        assert_eq!(ext.writes(), vec![5]);
        // The stored id has letters in mixed case; each argument uses a different case.
        let d = FakeDisplay::new(
            "AbCdEf00-0000-0000-0000-000000000003",
            "Side Monitor",
            crate::model::Kind::Ddc,
            Some(10),
        );
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(62), d.clone()]);
        for arg in [
            "abcdef00-0000-0000-0000-000000000003",
            "ABCDEF00-0000-0000-0000-000000000003",
            "aBcDeF00-0000-0000-0000-000000000003",
        ] {
            assert_ne!(arg, d.id);
            let o = run_with(&backend, &["set", arg, "7"]);
            assert_eq!((o.code, o.out.trim()), (0, "Side Monitor: 7%"), "arg {arg}");
        }
        assert_eq!(d.writes(), vec![7, 7, 7]);
        assert!(backend.displays[0].writes().is_empty());
    }

    #[test]
    fn set_all_any_case() {
        let (backend, b, ext) = two();
        for arg in ["ALL", "All"] {
            assert_eq!(run_with(&backend, &["set", arg, "70"]).code, 0, "arg {arg}");
        }
        assert_eq!((b.writes(), ext.writes()), (vec![70, 70], vec![70, 70]));
        let none = FakeBackend::new(vec![]);
        let j = run_with(&none, &["set", "ALL", "50", "--json"]);
        assert_eq!(j.code, 3);
        assert!(j.out.contains("no_display"));
    }

    #[test]
    fn list_with_no_display_prints_nothing_exit_0() {
        let none = FakeBackend::new(vec![]);
        let o = run_with(&none, &["list"]);
        assert_eq!((o.code, o.out.as_str(), o.err.as_str()), (0, "", ""));
        let j = run_with(&none, &["list", "--json"]);
        assert_eq!(j.code, 0);
        assert_eq!(j.out.trim(), r#"{"displays":[]}"#);
        assert!(j.err.is_empty());
    }

    #[test]
    fn empty_display_is_rejected_before_discovery() {
        // If discovery ran, this backend would answer exit 3 / `no_display`.
        let broken = FakeBackend::new(vec![FakeDisplay::builtin(62)])
            .failing_discover(BackendError::Unreachable("discovery ran".into()));
        for arg in ["", "  "] {
            let o = run_with(&broken, &["set", arg, "10", "--json"]);
            assert_eq!(o.code, 2, "arg {arg:?}");
            assert!(o.out.starts_with(r#"{"error":{"code":"bad_arguments""#));
            assert!(!o.err.contains("discovery ran"), "{}", o.err);
            let o = run_with(&broken, &["set", arg, "10"]);
            assert_eq!(o.code, 2, "arg {arg:?}");
            assert!(!o.err.contains("discovery ran"), "{}", o.err);
        }
        assert!(no_writes(&broken));
    }

    #[test]
    fn set_all() {
        let (backend, b, ext) = two();
        assert_eq!(run_with(&backend, &["set", "all", "70"]).code, 0);
        assert_eq!((b.writes(), ext.writes()), (vec![70], vec![70]));
    }

    #[test]
    fn out_of_range_percent() {
        let (backend, b, ext) = two();
        let o = run_with(&backend, &["set", "1", "150", "--json"]);
        assert_eq!(o.code, 2);
        assert!(o.out.starts_with(r#"{"error":{"code":"bad_arguments""#));
        assert_eq!(run_with(&backend, &["set", "1", "-5"]).code, 2);
        assert!(b.writes().is_empty() && ext.writes().is_empty());
    }

    #[test]
    fn non_integer_percent() {
        let (backend, b, _) = two();
        let o = run_with(&backend, &["set", "1", "bright"]);
        assert_eq!(o.code, 2);
        assert!(o.err.contains("integer from 0 to 100"));
        assert!(b.writes().is_empty());
    }

    #[test]
    fn ambiguous_name_exit_2() {
        let backend = FakeBackend::new(vec![
            FakeDisplay::builtin(62),
            FakeDisplay::new("X", "Studio Display", crate::model::Kind::Ddc, Some(10)),
        ]);
        let o = run_with(&backend, &["set", "display", "50", "--json"]);
        assert_eq!(o.code, 2);
        assert!(o.out.contains("ambiguous_display"));
        assert!(o.out.contains("Built-in Display") && o.out.contains("Studio Display"));
        assert!(backend.displays.iter().all(|d| d.writes().is_empty()));
    }

    #[test]
    fn no_match_exit_3() {
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(62)]);
        let o = run_with(&backend, &["set", "external", "50"]);
        assert_eq!(o.code, 3);
        assert!(o.err.contains("no display matches 'external'"));
        let j = run_with(&backend, &["set", "9", "50", "--json"]);
        assert_eq!(j.code, 3);
        assert!(j.out.contains("no_display"));
        assert!(backend.displays[0].writes().is_empty());
        // `all` with no display online is no match too.
        let none = FakeBackend::new(vec![]);
        assert_eq!(run_with(&none, &["set", "all", "50"]).code, 3);
        let j = run_with(&none, &["set", "all", "50", "--json"]);
        assert_eq!(j.code, 3);
        assert!(j.out.contains("no_display"));
    }

    #[test]
    fn partial_failure_json_exit_3() {
        let b = FakeDisplay::builtin(62);
        let ext = FakeDisplay::external(Some(30))
            .failing_writes(BackendError::Unreachable("no reply".into()));
        let backend = FakeBackend::new(vec![b.clone(), ext]);
        let o = run_with(&backend, &["set", "all", "50", "--json"]);
        assert_eq!(o.code, 3);
        assert!(
            o.out
                .contains(r#""kind":"builtin","ok":true,"brightness":50,"error":null"#)
        );
        assert!(o.out.contains(
            r#""kind":"ddc","ok":false,"brightness":null,"error":"unreachable: no reply""#
        ));
        assert_eq!(b.writes(), vec![50]);
        let t = run_with(&backend, &["set", "all", "50"]);
        assert_eq!(t.code, 3);
        assert!(t.out.contains("Built-in Display: 50%"));
        assert!(t.err.contains("External Monitor: failed: unreachable"));
    }

    #[test]
    fn parse_errors_exit_2_with_json_object() {
        let (backend, _, _) = two();
        assert_eq!(run_with(&backend, &["frobnicate"]).code, 2);
        let o = run_with(&backend, &["set", "1", "--json"]);
        assert_eq!(o.code, 2);
        assert!(o.out.starts_with(r#"{"error":{"code":"bad_arguments""#));
        assert_eq!(run_with(&backend, &["--help"]).code, 0);
    }

    #[test]
    fn unknown_flag_exits_2() {
        let (backend, b, ext) = two();
        for args in [
            &["list", "--frob"][..],
            &["set", "1", "50", "--frob"],
            &["--frob"],
        ] {
            let o = run_with(&backend, args);
            assert_eq!((o.code, o.out.as_str()), (2, ""), "args {args:?}");
            assert!(o.err.contains("--frob"), "args {args:?}: {}", o.err);
            // With --json the error is a bad_arguments object naming the flag.
            let with_json: Vec<&str> = args.iter().copied().chain(["--json"]).collect();
            let o = run_with(&backend, &with_json);
            assert_eq!(o.code, 2, "args {with_json:?}");
            let v: serde_json::Value = serde_json::from_str(o.out.trim()).unwrap();
            assert_eq!(v["error"]["code"], "bad_arguments", "args {with_json:?}");
            let msg = v["error"]["message"].as_str().unwrap();
            assert!(msg.contains("--frob"), "message was: {msg}");
        }
        assert!(b.writes().is_empty() && ext.writes().is_empty());
    }

    /// Two displays whose names both contain "monitor".
    fn two_monitors() -> FakeBackend {
        FakeBackend::new(vec![
            FakeDisplay::new("A", "Left Monitor", crate::model::Kind::Ddc, Some(10)),
            FakeDisplay::new("B", "Right Monitor", crate::model::Kind::Ddc, Some(20)),
        ])
    }

    fn no_writes(backend: &FakeBackend) -> bool {
        backend.displays.iter().all(|d| d.writes().is_empty())
    }

    #[test]
    fn missing_argument_json_message_names_it() {
        let (backend, _, _) = two();
        let o = run_with(&backend, &["set", "1", "--json"]);
        assert_eq!(o.code, 2);
        let v: serde_json::Value = serde_json::from_str(o.out.trim()).unwrap();
        assert_eq!(v["error"]["code"], "bad_arguments");
        let msg = v["error"]["message"].as_str().unwrap();
        assert!(msg.contains("<PERCENT>"), "message was: {msg}");
        assert!(!msg.starts_with("error:") && !msg.contains("Usage"));
    }

    #[test]
    fn empty_display_is_a_bad_argument() {
        // Only one display online: an empty name must not quietly select it.
        let one = FakeBackend::new(vec![FakeDisplay::builtin(62)]);
        for arg in ["", "   "] {
            let o = run_with(&one, &["set", arg, "10", "--json"]);
            assert_eq!(o.code, 2, "arg {arg:?}");
            assert!(o.out.starts_with(r#"{"error":{"code":"bad_arguments""#));
            assert!(!o.err.is_empty());
        }
        let (two, _, _) = two();
        let o = run_with(&two, &["set", "", "10", "--json"]);
        assert_eq!(o.code, 2);
        assert!(o.out.contains("bad_arguments"));
        assert!(no_writes(&one) && no_writes(&two));
        // A bad percent is still the error reported first.
        let o = run_with(&one, &["set", "", "abc"]);
        assert!(o.err.contains("integer from 0 to 100"));
    }

    #[test]
    fn non_utf8_argument_exits_2() {
        use std::os::unix::ffi::OsStringExt;
        let (backend, b, ext) = two();
        for json in [false, true] {
            let mut argv: Vec<OsString> = vec!["dyuti".into(), "set".into()];
            argv.push(OsString::from_vec(vec![0xff]));
            argv.push("50".into());
            if json {
                argv.push("--json".into());
            }
            let (mut out, mut err) = (Vec::new(), Vec::new());
            assert_eq!(run(&argv, &backend, &mut out, &mut err), 2);
            let out = String::from_utf8(out).unwrap();
            if json {
                assert!(out.starts_with(r#"{"error":{"code":"bad_arguments""#));
            } else {
                assert!(out.is_empty());
            }
            assert!(!err.is_empty());
        }
        assert!(b.writes().is_empty() && ext.writes().is_empty());
    }

    #[test]
    fn display_starting_with_dash_is_looked_up() {
        let (backend, b, _) = two();
        // A name substring that starts with '-' ("Built-in").
        let o = run_with(&backend, &["set", "-in", "40"]);
        assert_eq!((o.code, o.out.trim()), (0, "Built-in Display: 40%"));
        assert_eq!(b.writes(), vec![40]);
        // One that matches nothing is a miss (exit 3), not an unknown flag.
        let o = run_with(&backend, &["set", "-1", "50", "--json"]);
        assert_eq!(o.code, 3);
        assert!(o.out.contains("no_display"));
        // After `--` everything is positional, so `--json` there is a display name.
        let o = run_with(&backend, &["set", "--", "-in", "45"]);
        assert_eq!(o.code, 0);
        assert_eq!(b.writes(), vec![40, 45]);
        let o = run_with(&backend, &["set", "--", "--json", "45"]);
        assert_eq!((o.code, o.out.as_str()), (3, ""));
        assert!(o.err.contains("no display matches '--json'"));
        // A parse error after `--` gives no JSON object either.
        let o = run_with(&backend, &["set", "--", "--json"]);
        assert_eq!((o.code, o.out.as_str()), (2, ""));
        // Flags still work where a display could stand.
        let o = run_with(&backend, &["set", "--json", "1", "30"]);
        assert_eq!(o.code, 0);
        assert!(o.out.starts_with(r#"{"results":"#));
        let o = run_with(&backend, &["set", "--help"]);
        assert_eq!(o.code, 0);
        assert!(o.out.contains("Usage"));
    }

    #[test]
    fn discovery_failure_exits_3() {
        let backend = FakeBackend::new(vec![FakeDisplay::builtin(62)])
            .failing_discover(BackendError::Unreachable("list unavailable".into()));
        let o = run_with(&backend, &["list"]);
        assert_eq!((o.code, o.out.as_str()), (3, ""));
        assert!(o.err.contains("list unavailable"));
        let o = run_with(&backend, &["list", "--json"]);
        assert_eq!(o.code, 3);
        assert_eq!(
            o.out.trim(),
            r#"{"error":{"code":"no_display","message":"unreachable: list unavailable"}}"#
        );
        assert!(o.err.contains("list unavailable"));
        let o = run_with(&backend, &["set", "1", "50", "--json"]);
        assert_eq!(o.code, 3);
        assert!(o.out.contains("no_display"));
        assert!(no_writes(&backend));
    }

    #[test]
    fn bad_percent_is_reported_first() {
        let bad = |o: &Outcome| {
            o.code == 2
                && o.out.starts_with(r#"{"error":{"code":"bad_arguments""#)
                && o.err.contains("integer from 0 to 100")
        };
        // Ambiguous name.
        let monitors = two_monitors();
        assert!(bad(&run_with(
            &monitors,
            &["set", "monitor", "abc", "--json"]
        )));
        assert_eq!(
            run_with(&monitors, &["set", "monitor", "50", "--json"]).code,
            2
        );
        assert!(no_writes(&monitors));
        // Unplugged display.
        let builtin = FakeBackend::new(vec![FakeDisplay::builtin(62)]);
        assert!(bad(&run_with(
            &builtin,
            &["set", "external", "150", "--json"]
        )));
        assert!(no_writes(&builtin));
        // Display list cannot be read.
        let broken = FakeBackend::new(vec![FakeDisplay::builtin(62)])
            .failing_discover(BackendError::Unreachable("gone".into()));
        assert!(bad(&run_with(&broken, &["set", "1", "150", "--json"])));
        // A negative percent is a bad percent, not a parse error.
        let o = run_with(&builtin, &["set", "1", "-5"]);
        assert_eq!(o.code, 2);
        assert!(o.err.contains("integer from 0 to 100, got '-5'"));
    }

    #[test]
    fn digits_never_match_a_name() {
        let backend = FakeBackend::new(vec![
            FakeDisplay::builtin(62),
            FakeDisplay::new("M", "Monitor 27", crate::model::Kind::Ddc, Some(10)),
        ]);
        let o = run_with(&backend, &["set", "27", "50", "--json"]);
        assert_eq!(o.code, 3);
        assert!(o.out.contains("no_display"));
        assert!(no_writes(&backend));
    }

    #[test]
    fn version_goes_to_stdout() {
        let (backend, _, _) = two();
        let o = run_with(&backend, &["--version"]);
        assert_eq!(o.code, 0);
        assert_eq!(o.out.trim(), format!("dyuti {}", env!("CARGO_PKG_VERSION")));
        assert!(o.err.is_empty());
        let h = run_with(&backend, &["--help"]);
        assert!(h.out.contains("Usage") && h.err.is_empty());
    }

    #[test]
    fn extra_argument_exits_2() {
        let (backend, b, ext) = two();
        let o = run_with(&backend, &["list", "foo"]);
        assert_eq!((o.code, o.out.as_str()), (2, ""));
        assert!(!o.err.is_empty());
        let o = run_with(&backend, &["set", "1", "50", "60", "--json"]);
        assert_eq!(o.code, 2);
        assert!(o.out.contains("bad_arguments"));
        assert!(b.writes().is_empty() && ext.writes().is_empty());
    }

    #[test]
    fn ambiguous_name_stderr_lists_names_in_text_mode() {
        let backend = FakeBackend::new(vec![
            FakeDisplay::builtin(62),
            FakeDisplay::new("X", "Studio Display", crate::model::Kind::Ddc, Some(10)),
        ]);
        let o = run_with(&backend, &["set", "display", "50"]);
        assert_eq!((o.code, o.out.as_str()), (2, ""));
        assert!(o.err.contains("Built-in Display") && o.err.contains("Studio Display"));
        assert!(no_writes(&backend));
    }

    /// The built-in plus two identical monitors that could not be told apart.
    fn guessed(guess: bool) -> FakeBackend {
        let mark = |d: FakeDisplay| if guess { d.guessed_pairing() } else { d };
        FakeBackend::new(vec![
            FakeDisplay::builtin(62),
            mark(FakeDisplay::new(
                "A",
                "Left",
                crate::model::Kind::Ddc,
                Some(10),
            )),
            mark(FakeDisplay::new(
                "B",
                "Right",
                crate::model::Kind::Ddc,
                Some(20),
            )),
        ])
    }

    const NOTE: &str = "dyuti: note: could not tell Left, Right apart; DDC pairing is a guess
";

    #[test]
    fn guessed_pairing_note_goes_to_stderr_only() {
        for args in [&["list"][..], &["list", "--json"][..]] {
            let g = run_with(&guessed(true), args);
            let plain = run_with(&guessed(false), args);
            assert_eq!(g.code, 0);
            assert_eq!(g.err, NOTE);
            assert!(plain.err.is_empty());
            // stdout, JSON included, is byte for byte what it is without the guess.
            assert_eq!(g.out, plain.out);
        }
        let o = run_with(&guessed(true), &["set", "left", "40", "--json"]);
        assert_eq!(o.code, 0);
        assert_eq!(o.err, NOTE);
        assert_eq!(
            o.out,
            run_with(&guessed(false), &["set", "left", "40", "--json"]).out
        );
        let o = run_with(&guessed(true), &["set", "all", "40"]);
        assert_eq!(o.err, NOTE);
        // Setting only a display that was not guessed needs no note.
        let o = run_with(&guessed(true), &["set", "1", "40"]);
        assert_eq!((o.code, o.err.as_str()), (0, ""));
    }

    #[test]
    fn set_one_display_stderr_is_empty() {
        let (backend, _, _) = two();
        let o = run_with(&backend, &["set", "1", "40"]);
        assert_eq!(o.code, 0);
        assert!(o.err.is_empty());
    }

    #[test]
    fn set_prints_the_value_in_effect_not_the_request() {
        let d = FakeDisplay::builtin(50).settling_at(41);
        let backend = FakeBackend::new(vec![d.clone()]);
        let o = run_with(&backend, &["set", "1", "40"]);
        assert_eq!((o.code, o.out.as_str()), (0, "Built-in Display: 41%\n"));
        let j = run_with(&backend, &["set", "1", "40", "--json"]);
        assert_eq!(j.code, 0);
        assert!(j.out.contains("\"brightness\":41"), "{}", j.out);
        assert_eq!(d.writes(), vec![40, 40]);
    }
}
