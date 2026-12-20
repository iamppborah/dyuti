# brightness-cli Specification

## Purpose

The one-shot command line interface: `dyuti list` and `dyuti set`. It serves people at a terminal and scripts such as Hammerspoon. Scripts get a stable `--json` output and fixed exit codes.

## Requirements

### Requirement: List displays as text
`dyuti list` SHALL print one line per display, in index order. Each line holds the index, name, kind, brightness percent (or `?` when unknown) and id; the built-in panel's line may end with its auto-brightness state (see auto-brightness-status). The command SHALL exit 0, even when a brightness is unknown. With no display online it prints nothing. It SHALL exit 3 only when the list of online displays cannot be read; with `--json`, the error code is `no_display`.

#### Scenario: Two displays
- **WHEN** the built-in panel is at 62 and the external monitor at 30, and the user runs `dyuti list`
- **THEN** two lines are printed: `1`, `Built-in Display`, `builtin`, `62%` and the built-in's id first, then `2`, `External Monitor`, `ddc`, `30%` and the external monitor's id

#### Scenario: Unknown brightness shown as ?
- **WHEN** the external monitor's brightness cannot be read
- **THEN** its line shows `?` in place of the percent, and the exit code is 0

#### Scenario: Display list cannot be read
- **WHEN** the user runs `dyuti list` and the list of online displays cannot be read
- **THEN** an error message goes to stderr and the exit code is 3

### Requirement: List displays as JSON
`dyuti list --json` SHALL print one JSON object to stdout: `{"displays": [...]}`. Each entry has exactly these keys: `id` (string), `index` (integer), `name` (string), `kind` (`"builtin"` or `"ddc"`), `brightness` (integer 0–100, or `null` when unknown) and `auto_brightness` (`true`, `false`, or `null` when unknown; see auto-brightness-status). Entries are in index order.

#### Scenario: JSON shape
- **WHEN** the user runs `dyuti list --json` with only the built-in panel online at 62 and its auto-brightness state unknown
- **THEN** stdout is `{"displays":[{"id":"<UUID>","index":1,"name":"Built-in Display","kind":"builtin","brightness":62,"auto_brightness":null}]}`, give or take whitespace

#### Scenario: No display online as JSON
- **WHEN** no display is online and the user runs `dyuti list --json`
- **THEN** stdout is `{"displays":[]}`, give or take whitespace, and the exit code is 0

### Requirement: Select a display
`dyuti set` SHALL take a display argument and check it in this order. (1) `all`, in any letter case, selects every online display; with none online, it is no match. (2) A full display id, matched case-insensitively. (3) An argument of only ASCII digits is a list index; it never falls back to a name, so an index with no display is no match. (4) Otherwise a name substring, matched case-insensitively.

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

#### Scenario: All with no display online
- **WHEN** no display is online and the user runs `dyuti set all 50`
- **THEN** nothing is set, the exit code is 3, and with `--json` the error code is `no_display`

#### Scenario: Digits never match a name
- **WHEN** the user runs `dyuti set 27 50`, no display has index 27, and a display is named `Monitor 27`
- **THEN** nothing is set and the exit code is 3

### Requirement: Display argument starting with a dash
The display argument MAY start with `-`; it is looked up like any other. `--` SHALL end the flags, so `dyuti set -- <display> <percent>` passes any display text, and a `--json` after `--` is a display name, not the flag.

#### Scenario: Dash name substring
- **WHEN** the user runs `dyuti set -in 40`
- **THEN** the built-in panel (`Built-in Display`) is set to 40

#### Scenario: Dash with no match
- **WHEN** the user runs `dyuti set -1 50`
- **THEN** nothing is set, the exit code is 3, and with `--json` the error code is `no_display`

#### Scenario: Double dash
- **WHEN** the user runs `dyuti set -- --json 50`
- **THEN** `--json` is looked up as a display name, and the output is text, not JSON

### Requirement: Empty display argument
An empty or whitespace-only display argument to `dyuti set` SHALL be a bad argument: exit 2, code `bad_arguments`, nothing set. It is checked after the percent, so a bad percent is still reported first, and before the list of online displays is read.

#### Scenario: Empty display
- **WHEN** the user runs `dyuti set "" 50 --json`
- **THEN** stdout is an error object with code `bad_arguments`, no display changes, and the exit code is 2

#### Scenario: Empty display and bad percent
- **WHEN** the user runs `dyuti set " " 150 --json`
- **THEN** stdout is an error object with code `bad_arguments` whose message is about the percent

### Requirement: Ambiguous or missing display
A name substring that matches more than one display SHALL be a bad argument: exit 2, nothing set, and stderr lists every matching name; with `--json` the error code is `ambiguous_display`. An argument that matches no display (including an all-digit index that no display has, such as `0`) SHALL exit 3 with code `no_display`, since the display may be unplugged.

#### Scenario: Ambiguous name
- **WHEN** the user runs `dyuti set display 50` and two displays have `display` in their names
- **THEN** no display changes, stderr names both displays, and the exit code is 2

#### Scenario: External monitor unplugged
- **WHEN** the user runs `dyuti set external 50` while the external monitor is unplugged
- **THEN** nothing is set and the exit code is 3

### Requirement: Set output as text
After a set, `dyuti set` SHALL print one line per selected display, in index order: `<name>: <percent>%` on stdout when the write succeeds, or `<name>: failed: <reason>` on stderr when it fails. `<percent>` is the built-in panel's value read back after the write (the requested percent if that read fails), or the requested percent for a DDC monitor, which is not read back. The JSON `brightness` field holds the same value.

#### Scenario: Set one display
- **WHEN** the user runs `dyuti set 1 40` and the write succeeds
- **THEN** stdout is the built-in's name followed by `: 40%`, stderr is empty, and the exit code is 0

#### Scenario: One write fails in text mode
- **WHEN** the user runs `dyuti set all 50` and the write to the external monitor fails
- **THEN** stdout has the built-in's name followed by `: 50%`, stderr has the external monitor's name followed by `: failed: ` and the reason, and the exit code is 3

### Requirement: Set output as JSON
`dyuti set ... --json` SHALL print one JSON object to stdout: `{"results": [...]}`. Each entry has exactly these keys: `id`, `index`, `name`, `kind`, `ok` (boolean), `brightness` (integer, or `null` when the write failed) and `error` (`null` or a message string). Entries are in index order. This `results` object is printed whenever writes were attempted: on exit 0 when all succeed, and on exit 3 when some write fails.

#### Scenario: Partial failure in JSON
- **WHEN** the user runs `dyuti set all 50 --json` and the write to the external monitor fails
- **THEN** the built-in's entry has `"ok":true,"brightness":50,"error":null`, the external monitor's entry has `"ok":false,"brightness":null` and an error string, and the exit code is 3

### Requirement: Errors as JSON
When `--json` appears anywhere in the arguments before a `--` and the command fails before any write (bad argument, ambiguous name, no match, or the list of online displays cannot be read, including for `list`), stdout SHALL be `{"error": {"code": ..., "message": ...}}` and an error message SHALL also go to stderr.

#### Scenario: Percent out of range
- **WHEN** the user runs `dyuti set 1 150 --json`
- **THEN** stdout is an error object with code `bad_arguments`, and the exit code is 2

#### Scenario: Display list cannot be read in JSON
- **WHEN** the user runs `dyuti list --json` and the list of online displays cannot be read
- **THEN** stdout is an error object with code `no_display`, an error message goes to stderr, and the exit code is 3

### Requirement: Argument parse errors as JSON
For an argument the parser rejects, the JSON error `message` SHALL be the parser's whole error text before its `Usage:` line, on one line, so it names the missing or unknown argument. An argument that is not valid UTF-8 SHALL be a bad argument: exit 2, and with `--json` a `bad_arguments` error object on stdout, never a crash.

#### Scenario: Missing percent
- **WHEN** the user runs `dyuti set 1 --json`
- **THEN** stdout is an error object with code `bad_arguments` whose message contains `<PERCENT>`, and the exit code is 2

#### Scenario: Argument not valid UTF-8
- **WHEN** the user runs `dyuti set` with a display argument holding bytes that are not valid UTF-8, a percent and `--json`
- **THEN** stdout is an error object with code `bad_arguments`, and the exit code is 2

### Requirement: JSON error codes
The `code` in a JSON error object SHALL be `ambiguous_display` when a name matches more than one display (exit 2), `no_display` when no display matches or the list of online displays cannot be read (exit 3), and `bad_arguments` for any other bad argument (exit 2).

#### Scenario: Ambiguous name in JSON
- **WHEN** the user runs `dyuti set display 50 --json` and two display names contain `display`
- **THEN** stdout is an error object with code `ambiguous_display` whose message names both displays, no display changes, and the exit code is 2

#### Scenario: No match in JSON
- **WHEN** the user runs `dyuti set 9 50 --json` and no display has index 9
- **THEN** stdout is an error object with code `no_display`, no display changes, and the exit code is 3

### Requirement: Bad percent reported first
When the percent given to `dyuti set` is not an integer from 0 to 100, the command SHALL exit 2 with code `bad_arguments`, whatever the display argument matches (nothing or several displays) and even when the list of online displays cannot be read. No display changes.

#### Scenario: Bad percent and unplugged display
- **WHEN** the external monitor is unplugged and the user runs `dyuti set external 150 --json`
- **THEN** stdout is an error object with code `bad_arguments`, no display changes, and the exit code is 2

#### Scenario: Bad percent and ambiguous name
- **WHEN** two displays have names containing `monitor` and the user runs `dyuti set monitor abc --json`
- **THEN** stdout is an error object with code `bad_arguments`, not `ambiguous_display`, and the exit code is 2

### Requirement: Exit codes
The CLI SHALL exit 0 on success, including `--help` and `--version`, which print to stdout. It SHALL exit 2 on a bad argument: an unknown subcommand or flag, a missing or extra argument, a percent that is not an integer from 0 to 100, or an ambiguous name. It SHALL exit 3 when the display argument matches nothing, when the list of online displays cannot be read, or when any selected display refuses the write or cannot be reached, including when only some displays in `all` fail.

#### Scenario: Not a number
- **WHEN** the user runs `dyuti set 1 bright`
- **THEN** the exit code is 2 and no display changes

#### Scenario: Extra argument
- **WHEN** the user runs `dyuti list foo`
- **THEN** the exit code is 2

#### Scenario: All succeed
- **WHEN** the user runs `dyuti set all 70` and every write succeeds
- **THEN** the exit code is 0

#### Scenario: Help
- **WHEN** the user runs `dyuti --help`
- **THEN** the help text goes to stdout and the exit code is 0

### Requirement: DDC pairing note
When the DDC pairing of some displays is a guess (see display-brightness), `dyuti list`, with or without `--json`, SHALL print one line to stderr: `dyuti: note: could not tell <names> apart; DDC pairing is a guess`. `dyuti set` SHALL print the same line only when a selected display is one of the guessed ones. stdout, the JSON output and the exit code SHALL NOT change.

#### Scenario: List with a guessed pairing
- **WHEN** two external monitors named `Left` and `Right` could not be told apart and the user runs `dyuti list --json`
- **THEN** stderr has `dyuti: note: could not tell Left, Right apart; DDC pairing is a guess`, stdout is the usual JSON, and the exit code is 0

#### Scenario: Set on a display that is not guessed
- **WHEN** two external monitors could not be told apart and the user runs `dyuti set 1 50` on the built-in panel
- **THEN** no note is printed

### Requirement: DDC pairing note after a cut-short walk
When a guessed pairing comes from a registry walk that was cut short (see Pairing after a cut-short walk in display-brightness), the DDC pairing note SHALL read `dyuti: note: display list changed while reading; DDC pairing of <names> may be wrong, try again` in place of the `could not tell <names> apart` line. It SHALL follow the same rules for `list` and `set`. stdout, the JSON output and the exit code SHALL NOT change.

#### Scenario: List after a cut-short walk
- **WHEN** the IORegistry keeps changing through all 3 walk passes, and the external monitor `Right` is paired by traversal order, and the user runs `dyuti list`
- **THEN** stderr has `dyuti: note: display list changed while reading; DDC pairing of Right may be wrong, try again`, stdout lists the displays as usual, and the exit code is 0

#### Scenario: Set on the built-in after a cut-short walk
- **WHEN** the walk was cut short, an external monitor is marked as guessed, and the user runs `dyuti set 1 50` on the built-in panel
- **THEN** no note is printed

### Requirement: One-shot
`dyuti list` and `dyuti set` SHALL do their work and exit. They SHALL NOT wait for input or leave a process running.

#### Scenario: Script call
- **WHEN** a script runs `dyuti set external 60`
- **THEN** the command returns after the write, without needing a terminal (TTY)
