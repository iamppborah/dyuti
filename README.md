# dyuti

Display brightness for macOS on Apple Silicon, from a terminal UI or a one-shot CLI.

![The dyuti TUI: a built-in display at 62% with auto-brightness on, and an external monitor at 45%](docs/tui.png)

- **Built-in display** through macOS's DisplayServices (same value as the Control Center slider).
- **External monitors** over DDC/CI (turn DDC/CI on in the monitor's menu).
- No daemon, no config file, no macOS privacy permissions.

## Install

```sh
brew install iamppborah/tap/dyuti
```

## Usage

```sh
dyuti                    # interactive TUI
dyuti list [--json]      # list displays and their brightness
dyuti set external 45    # by part of the name, a list index, or a display id
dyuti set all 60         # every display
```

### TUI keys

| Key | Action |
| --- | --- |
| `↑` `↓` / `k` `j` | select a display |
| `←` `→` / `h` `l` | brightness −1 / +1 (`Shift` or `H` `L`: ±10) |
| `Enter` or `0`–`9` | type an exact value |
| `a` | all mode: change every display together |
| `m` | match every display to the selected one |
| `u` | undo: back to the values dyuti first read |
| `r` | find displays again (also automatic on plug and unplug) |
| `t` | next colour theme |
| `?` | full key list |
| `q` / `Esc` / `Ctrl+C` | quit |

Mouse: click a card to select it, click or drag a bar to set it, scroll to step by 1.

On a card, `?` means the brightness could not be read, and `!` means the last write failed (the reason shows below the card).

### Settings

| Variable | Effect |
| --- | --- |
| `DYUTI_THEME` | `starship` (default, uses your terminal's colours), `cyan`, `amber`, `violet` or `plain` |
| `NO_COLOR` | any non-empty value starts in `plain` |
| `DYUTI_NERD_FONT=1` | Nerd Font icons and round bar ends |

### For scripts

`--json` output is stable:

```json
{"displays":[{"id":"…","index":1,"name":"Built-in Display","kind":"builtin","brightness":62,"auto_brightness":true}]}
```

Exit codes: `0` ok, `1` TUI terminal error, `2` bad arguments, `3` display not found or not reachable.

## Caveats

- If the built-in keeps changing by itself, turn off "Automatically adjust brightness" in System Settings → Displays. dyuti only shows it.
- Monitors in HDR mode often ignore DDC brightness writes.
- If a monitor stops answering, open and close its on-screen menu, or replug it.
- dyuti uses private macOS APIs, which a macOS update can break.

## Development

```sh
nix develop          # or direnv allow; otherwise use the latest stable Rust
cargo test           # uses a fake backend, never touches real displays
nix build            # release build at result/bin/dyuti
```

Behaviour specs live in `openspec/specs/`.

## Credits

DDC/CI and DisplayServices code derived from [Crisp](https://github.com/didriksg/Crisp) (MIT, © 2026 Didrik Galteland); see [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES). dyuti is MIT licensed; see [LICENSE](LICENSE).
