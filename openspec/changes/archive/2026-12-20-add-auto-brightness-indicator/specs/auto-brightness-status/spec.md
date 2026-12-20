# Spec Delta

## Purpose

Shows whether macOS's "Automatically adjust brightness" setting is on for the built-in panel, so the user knows why its brightness moves by itself. dyuti only reads this setting; it never changes it.

## ADDED Requirements

### Requirement: Read the setting
dyuti SHALL read whether macOS automatic brightness is on for the built-in panel, as on, off or unknown. Reading it SHALL NOT need root or any macOS privacy (TCC) permission. When the setting cannot be read, its state SHALL be unknown, and listing and setting brightness SHALL work as before.

#### Scenario: Setting on
- **WHEN** "Automatically adjust brightness" is on in System Settings
- **THEN** dyuti reads the built-in panel's automatic brightness as on

#### Scenario: Framework not available
- **WHEN** macOS does not provide the setting to dyuti
- **THEN** the state is unknown, and `dyuti list` still lists every display with its brightness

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
`dyuti list --json` SHALL include an `auto_brightness` field on every display: `true`, `false`, or `null` when unknown. All other fields SHALL stay as they are. The text form of `dyuti list` SHALL show `auto-brightness on` or `auto-brightness off` at the end of the built-in panel's line, and nothing when the state is unknown.

#### Scenario: JSON
- **WHEN** automatic brightness is on and the user runs `dyuti list --json`
- **THEN** the built-in panel's entry has `"auto_brightness":true` and the external monitor's has `"auto_brightness":null`

#### Scenario: Text
- **WHEN** automatic brightness is off and the user runs `dyuti list`
- **THEN** the built-in panel's line ends with `auto-brightness off`, and the external monitor's line has no such text

### Requirement: In the TUI
The TUI SHALL show `auto-brightness on` (shortened to `auto` when the card's first line is too narrow) on the built-in panel's card while the setting is on, and nothing about it when the setting is off or unknown. While the TUI is open, it SHALL follow changes to the setting within about the same time as it follows the built-in panel's brightness.

#### Scenario: Turned off while open
- **WHEN** the TUI shows `auto-brightness on` and the user turns the setting off in System Settings
- **THEN** within a few seconds the card no longer shows `auto-brightness on`

### Requirement: Hint under the built-in panel's card
While automatic brightness is on, the built-in panel's card SHALL keep one line under its bar. While a change would reach the built-in panel (its card is selected, or "all displays together" is on and its value is known), that line SHALL show, as a tip and not an error, that macOS may move the value back and that the setting is turned off in System Settings, whether or not the user changes the value. Otherwise the line SHALL be blank, so the cards below do not move.

#### Scenario: Built-in selected with automatic brightness on
- **WHEN** automatic brightness is on and the user selects the built-in panel's card
- **THEN** the line under its bar shows that macOS may move the value back, and it stays while the user presses `l`

#### Scenario: Another display selected
- **WHEN** the tip is showing and the user selects the external monitor's card
- **THEN** the tip's line is blank, the external monitor's card stays on the same rows, and the tip comes back when the built-in panel's card is selected again

#### Scenario: All displays together
- **WHEN** automatic brightness is on, "all displays together" is on, and the user selects the external monitor's card
- **THEN** the tip still shows under the built-in panel's bar, because a change there also moves the built-in panel

#### Scenario: Automatic brightness off
- **WHEN** automatic brightness is off
- **THEN** the built-in panel's card has no tip line
