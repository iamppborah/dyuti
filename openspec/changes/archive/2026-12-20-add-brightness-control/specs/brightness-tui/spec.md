# Spec Delta

## Purpose

The interactive terminal screen that `dyuti` opens with no arguments. It shows every display's brightness and lets the user change it from the keyboard without lag. Writes never pile up behind slow monitors.

## ADDED Requirements

### Requirement: Open the TUI
Running `dyuti` with no arguments SHALL open a full-screen terminal interface. When stdin or stdout is not a terminal, it SHALL print an error and exit 2 instead.

#### Scenario: From a terminal
- **WHEN** the user runs `dyuti` in a terminal
- **THEN** the TUI opens and shows the displays

#### Scenario: Not a terminal
- **WHEN** `dyuti` runs with stdout piped to a file
- **THEN** it prints an error to stderr and exits 2

### Requirement: Display rows
The TUI SHALL show one card per display, in list index order, with a blank line between cards. A card's first line holds the name and the kind; its second line holds a horizontal brightness bar and the percent, such as `62%`. An unknown brightness shows as `?` with an empty bar. A brightness still being read shows as a spinner. The first card is selected when the TUI opens. The screen SHALL appear before slow reads finish.

#### Scenario: Slow monitor at start
- **WHEN** the TUI opens and the external monitor takes seconds to answer its read
- **THEN** the rows show at once, with a spinner in place of the external monitor's percent until its read finishes

#### Scenario: Two displays shown
- **WHEN** the TUI opens with the built-in panel at 62 and the external monitor at 30
- **THEN** two rows show: the built-in first with a bar 62% full, then the external monitor with a bar 30% full

### Requirement: Narrow card heading
When a card's first line does not fit the terminal, the TUI SHALL drop the kind first, then shorten other labels, then cut the name with `…`, so no label is cut mid-word. Widths SHALL be counted in terminal cells, so double-width characters line up.

#### Scenario: 50-column terminal
- **WHEN** the TUI runs 50 columns wide with automatic brightness on
- **THEN** the built-in's first line shows its name and `auto-brightness on`, without the kind

### Requirement: Selection highlight
The selected card SHALL be marked with an accent bar at its left edge and a bold name. The highlight SHALL NOT use reverse video, so a bar reads the same whether its card is selected or not.

#### Scenario: Moving the selection
- **WHEN** the user presses `j` on the first card
- **THEN** the accent bar moves to the second card, and both bars keep their filled part on the left

### Requirement: Status line
The TUI SHALL show a status line. It holds a badge while all mode is on, then either the most recent error, shown alone and in bold, or the all-mode text and any tip, joined with ` · `. The line SHALL be cut to the screen width with `…`. An error SHALL clear when the selection moves to another display or all mode is toggled.

#### Scenario: All mode shown
- **WHEN** the user presses `a`
- **THEN** the status line shows that all displays move together

#### Scenario: Error replaces a tip
- **WHEN** a tip is showing and the user types `150` then `Enter`
- **THEN** the status line shows only the out-of-range error, in bold, and it clears when the user moves to another display

### Requirement: Key help
The TUI SHALL show a key help line listing only the common keys, including `?`, wrapped between entries when the terminal is too narrow. `?` SHALL show or hide the full key list, mouse actions included; `Esc` SHALL hide it when it is open.

#### Scenario: Full key list
- **WHEN** the user presses `?`
- **THEN** the keys not on the help line (such as `t`, `H` and `Shift+→`) and the mouse actions are listed below it, and `Esc` hides them again

### Requirement: Select a display
`↑` and `k` SHALL move the selection up one row. `↓` and `j` SHALL move it down one row. The selection SHALL stop at the first and last rows, with no wrap. Moving the selection SHALL close the value box and drop any number typed, so it never lands on another display.

#### Scenario: Move down
- **WHEN** the first row is selected and the user presses `j`
- **THEN** the second row is selected

#### Scenario: Stop at the bottom
- **WHEN** the last row is selected and the user presses `↓`
- **THEN** the last row stays selected

### Requirement: Step brightness
`→` and `l` SHALL raise the selected display's brightness by 1. `←` and `h` SHALL lower it by 1. `Shift+→` and `L` SHALL raise it by 10, and `Shift+←` and `H` lower it by 10. Results SHALL be clamped to 0–100. The row SHALL show the new value at once, before the write completes.

#### Scenario: Step up by 10
- **WHEN** the selected display is at 62 and the user presses `L`
- **THEN** the row shows 72 at once, and 72 is sent to the display

#### Scenario: Clamp at 100
- **WHEN** the selected display is at 95 and the user presses `Shift+→`
- **THEN** it is set to 100

#### Scenario: Unknown brightness
- **WHEN** the selected display's brightness is unknown and the user presses `→`
- **THEN** nothing is written, and the status line says to type a value first

#### Scenario: Type a value on an unknown display
- **WHEN** the selected display's brightness is unknown and the user types `50` and presses `Enter`
- **THEN** 50 is written, and the row shows 50 from then on

### Requirement: Type an exact value
The selected card's value box SHALL open for typing when the user presses `Enter` or a digit key; the box is shown only while it is open. While it is open, it shows the number being typed with a cursor. Digit keys SHALL build up a number of up to 3 digits. `Backspace` removes the last digit. `Enter` sets the selected display to that number, clears it and closes the box. A number above 100 SHALL be rejected with a status message, and nothing is written. `Enter` on an open, empty box closes it.

#### Scenario: Type 45
- **WHEN** the user types `4`, `5` and presses `Enter`
- **THEN** the selected display is set to 45 and the typed number clears

#### Scenario: Enter opens the value box
- **WHEN** no number is typed and the user presses `Enter`
- **THEN** the selected card's value box opens with a cursor, and typing `70` then `Enter` sets 70

#### Scenario: Type 300
- **WHEN** the user types `3`, `0`, `0` and presses `Enter`
- **THEN** nothing is written, the status line reports the value is out of range, and the typed number clears

### Requirement: Escape and quit
`Esc` SHALL close the value box and clear the typed number when the box is open. When neither the box nor the full key list is open, `Esc` SHALL quit. `q` SHALL quit at any time. Before quitting, the TUI SHALL wait for each display's latest value to be written, for at most 2 seconds. It SHALL then restore the terminal.

#### Scenario: Esc clears first
- **WHEN** the user has typed `4` and presses `Esc`
- **THEN** the typed number clears and the TUI stays open

#### Scenario: Esc quits
- **WHEN** no number is typed and the user presses `Esc`
- **THEN** the TUI quits and the terminal is restored

#### Scenario: Quit right after a change
- **WHEN** the user presses `L` and then `q` straight away
- **THEN** the new value still reaches the display before dyuti exits

### Requirement: All displays together
`a` SHALL toggle "all displays together". When it is on, each change to the selected display SHALL apply the same change to every display whose brightness is known. Each display is clamped to 0–100 on its own. A typed exact value sets the selected display to that value. It moves every other known display by the same difference.

#### Scenario: Step keeps the offset
- **WHEN** all mode is on, the built-in is at 60, the external monitor at 40, and the user presses `l` on the built-in
- **THEN** the built-in goes to 61 and the external monitor to 41

#### Scenario: Typed value keeps the offset
- **WHEN** all mode is on, the built-in is at 60, the external monitor at 40, and the user types `70` and presses `Enter` on the built-in
- **THEN** the built-in goes to 70 and the external monitor to 50

#### Scenario: Clamp per display
- **WHEN** all mode is on, the built-in is at 95, the external monitor at 40, and the user presses `L`
- **THEN** the built-in goes to 100 and the external monitor to 50

#### Scenario: Toggle off
- **WHEN** all mode is on and the user presses `a`
- **THEN** all mode turns off, and later changes apply to the selected display only

### Requirement: Colour themes
The TUI SHALL offer several colour themes, including one that uses only the terminal's own colours. `t` SHALL switch to the next theme, wrapping around, and the header SHALL show the new theme's name for about 2 seconds. dyuti stores no setting of its own.

#### Scenario: Cycle themes
- **WHEN** the user presses `t`
- **THEN** the TUI redraws in the next theme, and the header shows its name for about 2 seconds

### Requirement: Starting theme
The TUI SHALL start in the theme named by the `DYUTI_THEME` environment variable (case ignored), else the default. An unknown name SHALL fall back to the default and say so in the status line. When `DYUTI_THEME` is unset and `NO_COLOR` is set to a non-empty value, the TUI SHALL start in the theme with no colours.

#### Scenario: NO_COLOR
- **WHEN** dyuti starts with `NO_COLOR=1` and no `DYUTI_THEME`
- **THEN** it opens in the `plain` theme, with no colours

#### Scenario: Theme named
- **WHEN** dyuti starts with `DYUTI_THEME=violet` and `NO_COLOR=1`
- **THEN** it opens in the `violet` theme

### Requirement: Nerd Font glyphs
When `DYUTI_NERD_FONT` is `1`, `true`, `yes` or `on`, the TUI SHALL draw Nerd Font icons for each display's kind and round ends on the bars, except in a theme whose fill and track are the same colour (plain), where bars keep square ends and a shaded track so the level still shows. Otherwise it SHALL use only characters found in standard monospace fonts. The layout width SHALL be the same either way.

#### Scenario: Nerd Font on
- **WHEN** dyuti starts with `DYUTI_NERD_FONT=1`
- **THEN** each card shows a laptop or desktop icon before the name and its bar has round ends

#### Scenario: Unknown theme name
- **WHEN** dyuti starts with `DYUTI_THEME=neon`
- **THEN** it opens in the default theme and the status line lists the theme names

### Requirement: Live values
While the user is not changing values, the TUI SHALL re-read each display to follow changes made outside dyuti: the built-in about every second, a DDC monitor about every 10 seconds. It SHALL NOT re-read a display while a value is on its way to it, nor within a second of the user's last key press or mouse click, drag or wheel step (pointer moves and button releases do not count). A changed DDC value SHALL be shown only once a second read agrees. A failed re-read SHALL keep the value shown.

#### Scenario: Changed on the monitor
- **WHEN** the TUI is open and the user changes the external monitor's brightness with the monitor's own buttons
- **THEN** the external monitor's card shows the new value within about 10 seconds

### Requirement: Match
`m` SHALL set every display whose value is known or unknown to the selected display's value; a display still being read is left alone. The status line SHALL say what was set, or that the values are already the same, for about 3 seconds. When the selected display's value is not known, `m` SHALL write nothing and say why in the status line.

#### Scenario: Match two displays
- **WHEN** the built-in panel is selected at 60, the external monitor is at 40, and the user presses `m`
- **THEN** the external monitor is set to 60, and the status line says every display was set to 60%

### Requirement: Undo
`u` SHALL set every display back to the first value read for it since the TUI opened, kept across reloads by display id. Displays whose value was never read are left alone. The status line SHALL say whether anything was restored.

#### Scenario: Undo after changes
- **WHEN** the TUI opened with the built-in at 50 and the external monitor at 45, and the user changed both
- **THEN** pressing `u` sets the built-in to 50 and the external monitor to 45

### Requirement: Reload
`r` SHALL find the displays again and read their brightness. The TUI SHALL also check the list of online displays about every 2 seconds and reload by itself when it changes. The same display SHALL stay selected when it is still present (matched by id). Otherwise the first row is selected.

#### Scenario: External monitor plugged in while open
- **WHEN** the TUI shows only the built-in, the user plugs in the external monitor and presses `r`
- **THEN** both displays are shown and the built-in stays selected

#### Scenario: External monitor plugged in, no key pressed
- **WHEN** the TUI shows only the built-in and the user plugs in the external monitor
- **THEN** within a few seconds both displays are shown, without pressing `r`

### Requirement: Latest-value writes
Each display SHALL have at most one write in progress. Of the values asked for during that write, only the latest SHALL be sent next. The others are dropped. A slow write on one display SHALL NOT delay writes to another display or keep the screen from responding to keys.

#### Scenario: Key held down
- **WHEN** the user holds `l` on the external monitor and 30 steps arrive while one DDC write is in progress
- **THEN** after that write, the external monitor gets one write: the value from the last step

#### Scenario: Slow monitor does not block the built-in
- **WHEN** a write to the external monitor is in progress and the user changes the built-in
- **THEN** the built-in changes without waiting for the write to the external monitor

### Requirement: Read failure shown
When a display's first read fails, its card SHALL show the reason on a line under it until a later read succeeds; a write error is shown in its place when there is one. Changing a display whose first read is still running SHALL say that it is still being read, and write nothing.

#### Scenario: External monitor does not answer
- **WHEN** the external monitor's first read fails
- **THEN** its card shows `?` and a line saying why the read failed

#### Scenario: Still reading
- **WHEN** the user presses `→` on the external monitor while its first read is still running
- **THEN** the status line says the external monitor is still being read, and nothing is written

### Requirement: Write failure shown
When a write fails, the TUI SHALL show the error in bold on a line under that display's card and mark its value with `!`. It SHALL keep running. While a value is on its way to a display, a spinner SHALL show next to its value until the write of the latest value finishes.

#### Scenario: External monitor unplugged while open
- **WHEN** the external monitor is unplugged and the user changes its brightness
- **THEN** the external monitor's card shows that the write failed, and the TUI stays open

#### Scenario: Slow DDC write
- **WHEN** the user changes the external monitor's brightness and the DDC write takes a moment
- **THEN** a spinner shows next to the external monitor's value until the write finishes

### Requirement: Mouse
The TUI SHALL accept the mouse when the terminal reports it. A left click on a card SHALL select it. A left click on a bar SHALL select that display and set it to the value under the pointer, from 0 at the bar's first cell to 100 at its last. The wheel SHALL step the display under the pointer by 1, else the selected one. All mode applies as it does for keys.

#### Scenario: Click on a bar
- **WHEN** the user clicks the middle of the external monitor's bar
- **THEN** the external monitor is selected and set to about 50

#### Scenario: Wheel
- **WHEN** the pointer is over the built-in's card and the user scrolls up
- **THEN** the built-in is selected and goes up by 1

### Requirement: Mouse drag
A drag that starts on a bar SHALL keep setting that display from the pointer's column, whatever line the pointer is on: left of the bar is 0, right of it 100. A drag that does not start on a bar SHALL do nothing.

#### Scenario: Fast drag to the end
- **WHEN** the user presses on the external monitor's bar and drags quickly past its right end
- **THEN** the external monitor is set to 100
