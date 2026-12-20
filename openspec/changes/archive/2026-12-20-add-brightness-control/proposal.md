# Proposal

## Why

Crisp.app is used here for one thing only: display brightness on an Apple Silicon Mac and an external monitor. dyuti replaces that with a small Rust tool: a TUI for adjusting by hand and a one-shot CLI that scripts (later Hammerspoon) can call. The repo is a fresh `cargo new` with a Nix flake, so this first change builds the whole tool.

## What Changes

- Find the online displays and read their brightness. The built-in panel goes through the private DisplayServices framework. External monitors use DDC/CI VCP 0x10 over IOAVService I2C.
- Give each display a stable id (the display UUID from CoreGraphics), a list index, a name and a kind (`builtin` or `ddc`).
- `dyuti list [--json]`: print every display with id, index, name, kind and brightness percent.
- `dyuti set <display|all> <percent> [--json]`: pick a display by UUID, list index or name substring, set its brightness and exit. Exit codes: 0 ok, 2 bad arguments, 3 display refused or unreachable.
- `dyuti` with no arguments opens a Ratatui TUI with one row per display: name, brightness bar and percent. Keys: ↑↓/j k pick a display. ←→/h l step 1, Shift+←→/H L step 10. Type a number and press Enter to set it. Esc clears the typed number, or quits when none is typed. `a` toggles "all displays together", `r` reloads, `q` quits.
- In the TUI, holding a key never queues up DDC writes. Each display gets only its latest value, with one write at a time.
- No daemon and no stored state. The monitor keeps its DDC value and macOS keeps the built-in's value. No TCC permissions are needed.
- Add `THIRD_PARTY_LICENSES` with Crisp's copyright and MIT notice for the DDC and DisplayServices code derived from it.

Out of scope: Extra Brightness/EDR, virtual displays, HiDPI, volume, input switching, rotation, colour, brightness keys, relative `set` values (such as `+10`), Intel Macs' IOFramebuffer DDC path.

## Capabilities

### New Capabilities
- `display-brightness`: covers which displays dyuti sees, how each is identified and named, and how brightness is read and set as a 0–100 percent on the built-in panel and on DDC monitors. Also covers what happens when a display refuses or cannot be reached.
- `brightness-cli`: the `list` and `set` subcommands, display selection, text and `--json` output, and exit codes.
- `brightness-tui`: the interactive screen, its key bindings, the all-displays mode, and write coalescing while keys are held.

### Modified Capabilities
None. No specs exist yet.

## Impact

- New code under `src/`: a display backend trait with a macOS implementation and a fake for tests, the DDC packet code, IOAVService pairing, the CLI and the TUI.
- New dependencies: `ratatui` 0.30 (with its crossterm backend), `clap`, `serde`/`serde_json`, `libc` (dlopen/dlsym), `core-foundation` and `io-kit-sys` (or equivalent raw FFI). `Cargo.lock` gets updated.
- Links the system frameworks IOKit, CoreGraphics, CoreFoundation and ColorSync. DisplayServices is loaded at runtime and not linked. `nix build` must keep working with the nixpkgs Darwin SDK.
- New files need `git add -N` before `nix build` can see them.
- New top-level `THIRD_PARTY_LICENSES`. The README gets usage notes.
