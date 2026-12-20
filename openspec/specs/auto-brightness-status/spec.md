# auto-brightness-status Specification

## Purpose

Shows whether macOS's "Automatically adjust brightness" setting is on for the built-in panel, so the user knows why its brightness moves by itself. dyuti only reads this setting; it never changes it.

## Requirements

### Requirement: Read the setting
dyuti SHALL read whether macOS automatic brightness is on for the built-in panel, as on, off or unknown. Reading it SHALL NOT need root or any macOS privacy (TCC) permission. When the setting cannot be read, its state SHALL be unknown, and listing and setting brightness SHALL still work.

#### Scenario: Setting on
- **WHEN** "Automatically adjust brightness" is on in System Settings
- **THEN** dyuti reads the built-in panel's automatic brightness as on

#### Scenario: No special permission
- **WHEN** automatic brightness is on and a normal user runs `dyuti list --json` without sudo, and the terminal has no privacy permissions granted
- **THEN** the built-in panel's `auto_brightness` is `true`, and no password or permission prompt appears

#### Scenario: Setting cannot be read
- **WHEN** macOS gives dyuti no on/off value for the setting
- **THEN** the state is unknown, `dyuti list` still lists every display with its brightness, and `dyuti set 1 40` still sets the built-in panel

### Requirement: Read only
dyuti SHALL NOT change macOS's automatic-brightness setting. No command, flag or key turns it on or off.

#### Scenario: Setting brightness
- **WHEN** the user runs `dyuti set 1 40` while automatic brightness is on
- **THEN** automatic brightness is still on afterwards

### Requirement: Built-in panel only
The state SHALL be reported only for the built-in panel. For external monitors it SHALL always be unknown.

#### Scenario: External monitor
- **WHEN** `dyuti list --json` runs with the external monitor connected
- **THEN** the external monitor's `auto_brightness` is `null`

### Requirement: In `list`
`dyuti list --json` SHALL include an `auto_brightness` field on every display: `true`, `false`, or `null` when unknown. The other fields are defined by brightness-cli (List displays as JSON). The text form of `dyuti list` SHALL show `auto-brightness on` or `auto-brightness off` at the end of the built-in panel's line, and nothing when the state is unknown.

#### Scenario: JSON
- **WHEN** automatic brightness is on and the user runs `dyuti list --json`
- **THEN** the built-in panel's entry has `"auto_brightness":true` and the external monitor's has `"auto_brightness":null`

#### Scenario: Text
- **WHEN** automatic brightness is off and the user runs `dyuti list`
- **THEN** the built-in panel's line ends with `auto-brightness off`, and the external monitor's line has no such text

#### Scenario: Text, state unknown
- **WHEN** the setting cannot be read and the user runs `dyuti list`
- **THEN** the built-in panel's line ends with its id, with no `auto-brightness` text

### Requirement: In the TUI
The TUI SHALL show `auto-brightness on` on the first line of the built-in panel's card while the setting is on (shortened only as brightness-tui, Narrow card heading, says), and nothing about it when the setting is off or unknown. While the TUI is open, it SHALL re-read the setting with every read of the built-in panel's brightness, on the schedule in brightness-tui (Live values).

#### Scenario: Turned off while open
- **WHEN** the TUI shows `auto-brightness on` and the user turns the setting off in System Settings
- **THEN** within about 2 seconds, if in that time the user does not press a key dyuti acts on or click, drag or scroll, the card no longer shows `auto-brightness on`

### Requirement: Tip under the built-in panel's card
While automatic brightness is on, the built-in panel's card SHALL keep one line under its bar, below any error line. While its card is selected, or all mode is on and its brightness is known, that line SHALL show the tip `macOS may move this back · turn off auto-brightness in System Settings`, cut with `…` when too narrow, whether or not the user changes the value. Otherwise the line SHALL be blank, so the cards below do not move.

#### Scenario: Built-in selected with automatic brightness on
- **WHEN** automatic brightness is on and the user selects the built-in panel's card
- **THEN** the line under its bar shows `macOS may move this back · turn off auto-brightness in System Settings`, and it stays while the user presses `l`

#### Scenario: Another display selected
- **WHEN** the tip is showing and the user selects the external monitor's card
- **THEN** the tip's line is blank, the external monitor's card stays on the same screen lines, and the tip comes back when the built-in panel's card is selected again

#### Scenario: All mode
- **WHEN** automatic brightness is on, all mode is on, and the user selects the external monitor's card, whose brightness is known
- **THEN** the tip still shows under the built-in panel's bar, because a change there also moves the built-in panel

#### Scenario: All mode, built-in value not known
- **WHEN** automatic brightness is on, all mode is on, the built-in panel's brightness is unknown or still being read, and the user selects the external monitor's card
- **THEN** the line under the built-in panel's bar stays but is blank, because a change there does not reach the built-in panel

#### Scenario: Tip with an error line
- **WHEN** the tip shows and the built-in panel's card also shows an error line
- **THEN** the error line comes first under the bar, and the tip comes after it

#### Scenario: Narrow terminal
- **WHEN** the tip shows and the terminal is too narrow for the full text
- **THEN** the tip is cut and ends with `…`

#### Scenario: Automatic brightness off
- **WHEN** automatic brightness is off
- **THEN** the built-in panel's card has no tip line
