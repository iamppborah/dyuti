# Tasks

Real-display rule: commands that touch the real displays run only with the user present. This change only reads the automatic-brightness setting; no task turns it on or off. Unit tests and `nix build` use the fake backend only.

## 1. Backend

- [x] 1.1 Add `Control::auto_brightness(&mut self) -> Option<bool>` with a default of `None`, and an `auto_brightness` value on `FakeDisplay` (built-in helper able to set it). Verify `cargo build` and a fake-backend unit test that returns on, off and unknown.
- [x] 1.2 In `backend/macos/builtin.rs`, `dlopen` CoreBrightness and implement `auto_brightness` with `BrightnessSystemClient` and `copyPropertyForKey:@"DisplayBrightnessAuto"` (client created lazily on first call, every failure → `None`, each `unsafe` block with a `// SAFETY:` note). Verify `cargo build` and `cargo clippy --all-targets -- -D warnings`.

## 2. CLI

- [x] 2.1 Add `auto_brightness` to `ListEntry` (after `brightness`, `null` when unknown), read it on the same scoped thread as brightness in `list`, and append `auto-brightness on|off` to the built-in panel's text line. Verify golden tests for the JSON shape (true / false / null, other fields unchanged) and the text line, and update the README's `list --json` example and the `list` description.

## 3. TUI

- [x] 3.1 Send the setting with each read from the display worker, keep it on the row, and show `auto-brightness on` on the built-in card's header line while it is on. Verify with app tests (on → off follows a re-read; unknown shows nothing) and a `TestBackend` rendering test, and document the indicator in the README's TUI section.
- [x] 3.2 While automatic brightness is on, keep one line under the built-in's bar: it shows "macOS may move this back · turn off auto-brightness in System Settings" in the tip colour while a change would reach the built-in (its card is selected, or all mode is on and its value is known), whether or not the user changes the value, and is blank otherwise so the cards below do not move; cut with `…` on a narrow terminal. (Replaces a first version shown once per session in the status line on the first change.) Verify with an app test (on when selected, kept through changes, off on another display, on in all mode, `u` text still in the status line, off when the setting turns off) and `TestBackend` tests (place under the bar and colour, blank line keeps the external monitor card in place, all mode, layout as before when off, cut on a narrow terminal).

## 4. Hardware check (user present, read-only)

- [x] 4.1 With the user present, run `dyuti list` and `dyuti list --json` and check that the built-in panel's state matches System Settings → Displays and `system_profiler SPDisplaysDataType`, and that the external monitor's is `null`. Then open the TUI, have the user switch the setting off and on in System Settings, and check the card follows within a few seconds. Note how long one read of the setting takes.
- [x] 4.2 Run `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `nix build` and `openspec validate add-auto-brightness-indicator --strict`, and check all pass.

## Workflow follow-up

- Archive `add-brightness-control` before archiving this change, so its specs exist under `openspec/specs/`.
