# Spec Delta

## Purpose

The one-shot command line interface: `dyuti list` and `dyuti set`. It serves people at a terminal and scripts such as Hammerspoon. Scripts get a stable `--json` output and fixed exit codes.

## ADDED Requirements

### Requirement: List displays as text
`dyuti list` SHALL print one line per display, in index order. Each line holds the index, name, kind, brightness percent (or `?` when unknown) and id. The command SHALL exit 0, even when a brightness is unknown.

#### Scenario: Two displays
- **WHEN** the built-in panel is at 62 and the external monitor at 30, and the user runs `dyuti list`
- **THEN** two lines are printed: `1`, `Built-in Display`, `builtin`, `62%` and the built-in's id first, then `2`, `External Monitor`, `ddc`, `30%` and the external monitor's id

#### Scenario: Unknown brightness shown as ?
- **WHEN** the external monitor's brightness cannot be read
- **THEN** its line shows `?` in place of the percent, and the exit code is 0

### Requirement: List displays as JSON
`dyuti list --json` SHALL print one JSON object to stdout: `{"displays": [...]}`. Each entry has exactly these keys: `id` (string), `index` (integer), `name` (string), `kind` (`"builtin"` or `"ddc"`) and `brightness` (integer 0–100, or `null` when unknown). Entries are in index order.

#### Scenario: JSON shape
- **WHEN** the user runs `dyuti list --json` with only the built-in panel online at 62
- **THEN** stdout is `{"displays":[{"id":"<UUID>","index":1,"name":"Built-in Display","kind":"builtin","brightness":62}]}`, give or take whitespace

### Requirement: Select a display
`dyuti set` SHALL take a display argument and check it in this order. (1) `all` selects every display. (2) A full display id, matched case-insensitively. (3) A whole number, matched as a list index. (4) Otherwise a name substring, matched case-insensitively.

#### Scenario: By id
- **WHEN** the user runs `dyuti set 37d8832a-0000-0000-0000-000000000000 50` and that id exists in any letter case
- **THEN** that display is set to 50

#### Scenario: By index
- **WHEN** the user runs `dyuti set 2 50`
- **THEN** the display with index 2 is set to 50

#### Scenario: By name substring
- **WHEN** the user runs `dyuti set external 50` and only the external monitor's name (`External Monitor`) contains `external`, ignoring case
- **THEN** the external monitor is set to 50

#### Scenario: All displays
- **WHEN** the user runs `dyuti set all 50`
- **THEN** every display is set to 50

### Requirement: Ambiguous or missing display
A name substring that matches more than one display SHALL be a bad argument: exit 2, nothing set, and the matching names reported. An argument that matches no display (also an index past the end) SHALL exit 3, since the display may be unplugged.

#### Scenario: Ambiguous name
- **WHEN** the user runs `dyuti set display 50` and two displays have `display` in their names
- **THEN** no display changes, both names are reported, and the exit code is 2

#### Scenario: External monitor unplugged
- **WHEN** the user runs `dyuti set external 50` while the external monitor is unplugged
- **THEN** nothing is set and the exit code is 3

### Requirement: Set output as text
After a set, `dyuti set` SHALL print one line per selected display with its name and new percent, or the reason it failed. Lines go to stdout on success and to stderr on failure.

#### Scenario: Set one display
- **WHEN** the user runs `dyuti set 1 40` and the write succeeds
- **THEN** stdout shows the built-in's name and `40%`, and the exit code is 0

### Requirement: Set output as JSON
`dyuti set ... --json` SHALL print one JSON object to stdout: `{"results": [...]}`. Each entry has `id`, `index`, `name`, `kind`, `ok` (boolean), `brightness` (the percent now in effect, or `null` when the write failed) and `error` (`null` or a message string). The output stays the same for both exit codes 0 and 3.

#### Scenario: Partial failure in JSON
- **WHEN** the user runs `dyuti set all 50 --json` and the write to the external monitor fails
- **THEN** the built-in's entry has `"ok":true,"brightness":50,"error":null`, the external monitor's entry has `"ok":false,"brightness":null` and an error string, and the exit code is 3

### Requirement: Errors as JSON
When `--json` is given and the command fails before any display is set (bad argument or no match), stdout SHALL be `{"error": {"code": ..., "message": ...}}`. `code` is one of `bad_arguments`, `ambiguous_display`, `no_display`.

#### Scenario: Percent out of range
- **WHEN** the user runs `dyuti set 1 150 --json`
- **THEN** stdout is an error object with code `bad_arguments`, and the exit code is 2

### Requirement: Exit codes
The CLI SHALL exit with 0 on success. It SHALL exit with 2 on a bad argument: an unknown subcommand or flag, a missing argument, a percent that is not an integer from 0 to 100, or an ambiguous name. It SHALL exit with 3 when a selected display matches nothing, refuses the write or cannot be reached. Exit 3 also applies when only some of the displays in `all` fail.

#### Scenario: Not a number
- **WHEN** the user runs `dyuti set 1 bright`
- **THEN** the exit code is 2 and no display changes

#### Scenario: All succeed
- **WHEN** the user runs `dyuti set all 70` and every write succeeds
- **THEN** the exit code is 0

### Requirement: One-shot
`dyuti list` and `dyuti set` SHALL do their work and exit. They SHALL NOT wait for input or leave a process running.

#### Scenario: Script call
- **WHEN** a script runs `dyuti set external 60`
- **THEN** the command returns after the write, without needing a terminal (TTY)
