# Tasks

Real-display rule for every task below: run any command that touches the real displays (`dyuti list`, `dyuti set`, the TUI) only with the user present. Before changing a real brightness, ask first and note the current values (`dyuti list --json`). Put the values back afterwards. Unit tests and `nix build` use the fake backend only.

## 1. Scaffolding

- [x] 1.1 Add the dependencies from design §7 to `Cargo.toml`, with the macOS-only crates under `[target.'cfg(target_os = "macos")'.dependencies]`. Verify `cargo build` succeeds and `Cargo.lock` is updated.
- [x] 1.2 Create the module skeleton from design §1 (`model`, `backend/{mod,fake}`, `backend/macos/*`, `select`, `cli`, `output`, `tui/{app,writer,ui}`) with empty or `todo!()` bodies. Run `git add -N` on the new files. Verify `cargo build` and `cargo clippy -- -D warnings` pass.
- [x] 1.3 Add `THIRD_PARTY_LICENSES` with Crisp's copyright line (`Copyright (c) 2026 Didrik Galteland`), the repo URL and the full MIT text. Verify the file matches Crisp's `LICENSE` text, and run `git add -N` on it.
- [x] 1.4 Verify `nix build` succeeds with the skeleton, so that framework linking and the new files work in the flake before any FFI is written.

## 2. Model, backend trait and fake

- [x] 2.1 Implement `model.rs`: `DisplayInfo { id, index, name, kind }`, `Kind::{Builtin, Ddc}` (serialised as `"builtin"`/`"ddc"`), and `Percent`, which only builds for 0–100. Verify with unit tests for the `Percent` bounds and the `Kind` serialisation.
- [x] 2.2 Implement the `Backend`/`Control` traits and `BackendError::{Refused, Unreachable, Unreadable}` with messages people can read. Verify `cargo build`.
- [x] 2.3 Implement `FakeBackend`: a scripted display list, plus per-display brightness, read/write failure modes, an optional write delay and a log of the writes received. Verify with unit tests that the fake records writes and returns the scripted errors.

## 3. Pure DDC logic

- [x] 3.1 Implement `backend/ddc.rs` as plain, safe Rust that builds on every platform: the Set VCP and Get VCP encoders, the checksum, reply validation (header, VCP echo, result code, checksum, max > 0), and percent↔raw mapping with rounding. Verify with unit tests. Cover a known-good reply, a null frame `6E 80 BE…`, a bad checksum, a wrong VCP echo, max 0, max 100 cur 37 → 37, and max 255 at 50% → 128.
- [x] 3.2 Port `DDCServiceMatcher` to `backend/matcher.rs`, with a header naming the Crisp source file. Verify with unit tests for each step: location, serial, vendor+product, the traversal fallback, and a display with no channel.

## 4. CLI against the fake

- [x] 4.1 Implement `select.rs` (`all`, then id case-insensitive, then index, then name substring case-insensitive) with `Ambiguous` and `NoMatch` errors. Verify with unit tests for every brightness-cli "Select a display" and "Ambiguous or missing display" scenario.
- [x] 4.2 Implement `output.rs` serde structs and text formatting for `list` and `set`, plus the error object. Verify with golden-string tests for the JSON shapes in the brightness-cli spec, including `null` brightness and partial failure.
- [x] 4.3 Implement `cli.rs` and the clap wiring in `main.rs`: `list [--json]` and `set <display|all> <percent> [--json]`, parallel reads and writes with scoped threads, and exit codes 0/2/3. With `--json`, parse errors still print the JSON error object. Verify with tests that call `cli::run` against `FakeBackend` and check stdout, stderr and the exit code. Cover the out-of-range percent, a non-integer percent, an ambiguous name, no match, and a partial `all` failure.

## 5. macOS backend

- [x] 5.1 Implement `cg.rs`: online display list, `CGDisplayIsBuiltin`, UUID via `CGDisplayCreateUUIDFromDisplayID`, and vendor/model/serial. Implement `names.rs`: `NSScreen.localizedName` by `NSScreenNumber`, with the fallbacks. Add discovery ordering (built-in first). Verify `cargo build`, and add unit tests for the pure ordering and fallback-name helpers.
- [x] 5.2 Implement `builtin.rs`: dlopen DisplayServices, resolve `CanChangeBrightness`/`GetBrightness`/`SetBrightness` with dlsym, and give `Refused` when a symbol is missing. Verify `cargo build`, and test the float↔percent rounding helper.
- [x] 5.3 Implement `avservice.rs`: the registry walk (identity tracking, `DCPAVServiceProxy` with `Location` External or missing), the `IOAVServiceCreateWithService` wrapper (`CFRelease` on drop, `Send`), and `CoreDisplay_DisplayCreateInfoDictionary` location via dlsym. Add the I2C send/read using the design §4 timing, the 3 attempts with deaf-channel cut-off, the 50 ms pacing and the CLI max fallback. Mark every `unsafe` block with a `// SAFETY:` note. Verify `cargo build` and `cargo clippy -- -D warnings`.
- [x] 5.4 With the user present (read-only), run `dyuti list` and `dyuti list --json` with the external monitor plugged in. Check: two displays, built-in first, the names match System Settings, kinds `builtin`/`ddc`, and the percents match Control Center and the external monitor's OSD. Then unplug the external monitor and check that only the built-in is listed. Record the results in the PR or notes.

## 6. TUI

- [x] 6.1 Implement `tui/app.rs` as a pure state machine (selection, stepping, typed values, Esc and quit, all mode with per-display clamping, Loading/Known/Unknown states, error marking, reload keeping the selection by id). Verify with unit tests for every brightness-tui scenario that needs no terminal or threads.
- [x] 6.2 Implement `tui/writer.rs`: a per-display worker with the latest-value slot, the read-first request, the results channel, the DDC pacing floor, and shutdown that flushes the pending value. Verify with tests on a slow fake `Control`. 30 values sent during one write must give exactly 2 writes (the first, then the last). A slow display must not delay writes to another display. Shutdown must flush the last value within the deadline.
- [x] 6.3 Implement `tui/ui.rs` rendering (rows with name, bar, percent `…`/`?`/`N%`, the highlight, `!` on error, and the status line showing all mode, typed number, error and key help). Verify with snapshot-style assertions on a ratatui `TestBackend` buffer.
- [x] 6.4 Wire `tui::run`: the TTY check (exit 2), `ratatui::init`/`restore`, the 50 ms poll loop, Press/Repeat filtering, both Shift forms, reload, and quit with the 2 s join deadline. Verify that `dyuti > /tmp/out` exits 2 with an error on stderr, and that `cargo test` passes.
- [x] 6.5 Rework the TUI look after the user's review: two-line cards with a gap, an accent bar instead of reverse video, a value box that `Enter` or a digit opens, colour themes cycled with `t` (`tui/theme.rs`). Verify with `TestBackend` tests, and by rendering the real TUI under herdr (`hc read`).
- [x] 6.6 UX pass after review: per-display write spinner and loading spinner, write errors on the card, all-mode markers on every moving card, key help that follows editing, vertical centring, mouse (click, drag, wheel), live values (built-in ~1 s, DDC ~10 s with a confirming second read), automatic reload when displays come or go (`Backend::online_ids`), `u` undo, `DYUTI_THEME`/`DYUTI_NERD_FONT`/`NO_COLOR`. Verify with unit tests and a read-only run under herdr.
- [x] 6.7 UI tidy-up: the percent shown plainly (bold when selected), with the box only while typing; the theme name in the header for about 2 s after `t`; a short help line (`←→ adjust`, `? keys`) and `?` for the full key list with the mouse actions. Verify with `TestBackend` tests and a read-only run under herdr.
- [x] 6.8 Small UX additions: `m` sets every display to the selected value, `u` and `m` say what they did in the status line for about 3 s, the help line shows `? less` while the full list is open, a one-line mouse entry in that list, `m match` on the help line, and key help that wraps between entries on narrow terminals.
- [x] 6.9 Fixes from an independent UX review: status line (error replaces tip, bold, cut with `…`, stale errors clear), read-failure line and "still reading" message, accurate `?` list (`hl`, `HL`, `jk`), no value box without displays, drag follows the column from the bar it started on, only real input pauses live refresh, undo start value kept when the first read arrives while sending (never an unconfirmed DDC read), plain + Nerd Font bars keep a shaded track, narrow head lines drop the kind first, dimmed secondary text in starship, widths in terminal cells. Verify with unit and `TestBackend` tests. Verify with app and `TestBackend` tests.

## 7. Documentation

- [x] 7.1 Write `README.md`: install (`nix build` / `nix profile install`), usage for `dyuti`, `list` and `set`, the TUI keys, the JSON shapes, the exit codes, the HDR-mode caveat, DDC recovery steps, and the Crisp credit pointing to `THIRD_PARTY_LICENSES`. Verify that every command in the README matches `dyuti --help` and `dyuti set --help`.

## 8. Hardware verification (user present)

- [x] 8.1 Ask the user before changing any brightness. Record the current values with `dyuti list --json`. Run `dyuti set 1 40`, `dyuti set external 40`, `dyuti set all 55` and `dyuti set all 55 --json`. Check the change on each panel and in Control Center (built-in), and check exit code 0. Then restore the recorded values with `dyuti set` and confirm with `dyuti list`.
- [x] 8.2 With the external monitor unplugged, check that `dyuti set external 50` exits 3 and changes nothing. Check that `dyuti set all 50` sets only the built-in and exits 0. Restore the built-in's recorded value afterwards.
- [x] 8.3 After asking, open the TUI and check, by watching the screen:
  - each key binding;
  - holding `L`/`H` on the external monitor keeps up without lag after release;
  - all mode keeps the offset;
  - `q` right after a change still applies it;
  - `r` after plugging in the external monitor shows it.

  Restore the recorded values before finishing.
- [x] 8.4 Run `cargo test`, `cargo clippy -- -D warnings`, `cargo fmt --check` and `nix build`. Check that all pass and that `./result/bin/dyuti list` runs (user present).
