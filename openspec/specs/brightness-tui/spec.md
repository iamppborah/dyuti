# brightness-tui Specification

## Purpose

The interactive terminal screen that `dyuti` opens with no arguments. It shows every display's brightness and lets the user change it from the keyboard without lag. Writes never pile up behind slow monitors.

## Requirements

### Requirement: Open the TUI
Running `dyuti` with no arguments SHALL open a full-screen terminal interface. When stdin or stdout is not a terminal, it SHALL print an error and exit 2 instead. When the list of displays cannot be read at start-up, it SHALL print an error and exit 3. Terminal errors are covered by Terminal errors.

#### Scenario: From a terminal
- **WHEN** the user runs `dyuti` in a terminal
- **THEN** the TUI opens and shows the displays

#### Scenario: Not a terminal
- **WHEN** `dyuti` runs with stdout piped to a file
- **THEN** it prints an error to stderr and exits 2

#### Scenario: Display list unreadable at start
- **WHEN** the user runs `dyuti` in a terminal and the list of displays cannot be read
- **THEN** it prints an error to stderr, does not open the TUI, and exits 3

### Requirement: Terminal errors
When setting up the terminal (raw mode or the alternate screen) fails, the TUI SHALL undo any part of the setup that worked, print `dyuti: terminal error: <reason>` to stderr and exit 1. When a terminal error stops the TUI while it runs, it SHALL restore the terminal, then send each display's latest value, within the same 2 s limit as quitting, then print the same message and exit 1.

#### Scenario: Setup fails
- **WHEN** the user runs `dyuti` in a terminal and the alternate screen cannot be entered
- **THEN** raw mode is turned off again, `dyuti: terminal error: ` and the reason go to stderr, and the exit code is 1

#### Scenario: Error while running
- **WHEN** the user presses `L` on the external monitor and a terminal error stops the TUI straight away
- **THEN** the new value still reaches the external monitor within 2 s, the terminal is restored, and the exit code is 1

### Requirement: Crash restores the terminal
If the TUI crashes (panics), it SHALL restore the terminal, including turning mouse reporting off, so the shell does not fill with mouse escape codes.

#### Scenario: Panic
- **WHEN** the TUI panics
- **THEN** the terminal leaves raw mode and the alternate screen, and moving the mouse in the shell prints no escape codes

### Requirement: Display cards
The TUI SHALL show one card per display, in list index order, with a blank line between cards. A card's first line holds the name and the control method, `DisplayServices` (built-in) or `DDC/CI` (external); its second line holds a horizontal brightness bar and the percent, such as `62%`. An unknown brightness shows as `?` with an empty bar. A brightness still being read shows as a spinner. The first card is selected when the TUI opens. The screen SHALL appear before slow reads finish.

#### Scenario: Slow monitor at start
- **WHEN** the TUI opens and the external monitor takes seconds to answer its read
- **THEN** the cards show at once, with a spinner in place of the external monitor's percent until its read finishes

#### Scenario: Two displays shown
- **WHEN** the TUI opens with the built-in panel at 62 and the external monitor at 30
- **THEN** two cards show: the built-in first, labelled `DisplayServices`, with a bar 62% full, then the external monitor, labelled `DDC/CI`, with a bar 30% full

### Requirement: No displays
When no display is found, the TUI SHALL still open and show `no displays found · press r to reload` where the cards would be. When the layout is too narrow for it, that line SHALL be cut with `…`. Digit keys and `Enter` SHALL do nothing and SHALL NOT open the value box. The arrow and step keys, the wheel and `m` SHALL write nothing and SHALL NOT ask for a typed value, but SHALL still clear the status-line error and any result. `r` and the automatic reload SHALL work as usual.

#### Scenario: Nothing connected
- **WHEN** the TUI opens and no display is found
- **THEN** it shows `no displays found · press r to reload`, and typing `5` then `Enter` opens no value box

#### Scenario: Match with no displays
- **WHEN** no display is found and the user presses `m`
- **THEN** nothing is written and the status line does not ask for a typed value

#### Scenario: Step clears a reload error with no displays
- **WHEN** no display is found, the status line shows `reload failed` and the user presses `→`
- **THEN** nothing is written and the error clears

#### Scenario: No displays on a narrow layout
- **WHEN** no display is found and the layout is 20 columns wide
- **THEN** the line is cut to 20 columns and ends with `…`

### Requirement: Layout width
The TUI SHALL draw the header, cards, status line and key help in a column at most 78 cells wide, centred across the terminal. When the terminal is taller than the content, the content SHALL be centred down, with at least one blank row above it. Otherwise it SHALL start on the top row. Line fitting and cutting SHALL use this column's width, not the terminal's.

#### Scenario: Wide terminal
- **WHEN** the TUI runs 120 columns wide
- **THEN** the content is 78 columns wide, with 21 blank columns on each side

#### Scenario: Height exactly fits
- **WHEN** the terminal has exactly as many rows as the content
- **THEN** the content starts on the top row and the key help line shows on the bottom row

### Requirement: Text width
The TUI SHALL measure and cut text by grapheme cluster, in terminal cells. A double-width character, or an emoji with a variation selector, SHALL count as 2 cells and SHALL never be split. Card names, the status line, the auto-brightness tip and error lines SHALL never run past the layout width, and `auto` SHALL never be cut mid-word.

#### Scenario: Emoji in a display name
- **WHEN** a display's name holds an emoji with a variation selector and its card heading must be cut
- **THEN** the emoji counts as 2 cells, is shown whole or left out with the rest of the cut, and the line does not run past the layout width

### Requirement: Keep the selected card in view
When the content is taller than the terminal, the TUI SHALL scroll it by the fewest lines that keep the whole selected card in view: its name, bar, error and auto tip lines. When the card is taller than the terminal, its name line SHALL be on the top row. When everything fits, nothing SHALL scroll. Mouse clicks SHALL map to what is drawn, the scroll included.

#### Scenario: Last card selected on a short terminal
- **WHEN** the content is taller than the terminal and the user selects the last card
- **THEN** the content scrolls up just far enough that the whole last card shows, and a click on its bar sets that display

#### Scenario: First card selected
- **WHEN** the content is taller than the terminal and the first card is selected near the top
- **THEN** nothing is scrolled

### Requirement: Narrow card bar row
On a card's bar row, the value (such as `100%`), the marker and the spinner or `!` after it SHALL never be cut. As the width shrinks, the TUI SHALL shrink the bar to one cell, then drop the value column's padding (down to 4 cells, or 9 while the value box is open), then shrink the gap to 1, then drop the bar and its round caps. Without Nerd Font, the bar keeps one cell down to 10 columns and goes at 9 or fewer.

#### Scenario: 8-column terminal
- **WHEN** the layout is 8 columns wide without Nerd Font and the selected display is at 62
- **THEN** its bar row is `▌  62%`, with no bar

#### Scenario: Failed write on a narrow terminal
- **WHEN** the layout is 10 columns wide, the selected display is at 100 and its last write failed
- **THEN** its bar row ends with `100% !`

### Requirement: Narrow card heading
When a card's first line does not fit the layout width, the TUI SHALL drop the control method first, then shorten `auto-brightness on` to `auto`, then cut the name with `…`. When not even `…` of the name fits beside `auto`, `auto` SHALL be dropped and the name cut with `…` to the full width. The control method and the auto-brightness label SHALL never be cut mid-word. Widths SHALL be counted in terminal cells, so double-width characters line up.

#### Scenario: 50-column terminal
- **WHEN** the TUI runs 50 columns wide with automatic brightness on
- **THEN** the built-in's first line shows its name and `auto-brightness on`, without the control method

#### Scenario: 40-column terminal with a long name
- **WHEN** the TUI runs 40 columns wide with automatic brightness on and the built-in is named `Built-in Liquid Retina XDR Display`
- **THEN** the built-in's first line ends with `… auto`, its name is cut, and neither the control method nor `auto-brightness on` shows

#### Scenario: No room for auto
- **WHEN** the layout is 7 columns wide with automatic brightness on
- **THEN** the built-in's first line is `▌ Buil…`, with no part of `auto`

### Requirement: Selection highlight
The selected card SHALL be marked with an accent marker `▌` at its left edge, a bold name and an undimmed brightness bar; other cards SHALL show their brightness bar dimmed. While all mode is on, every other card whose brightness is known SHALL show a dimmed marker, and a card whose brightness is unknown or still being read SHALL show none. The highlight SHALL NOT use reverse video, so every brightness bar keeps its filled part on the left.

#### Scenario: Moving the selection
- **WHEN** the user presses `j` on the first card
- **THEN** the marker moves to the second card, and both brightness bars keep their filled part on the left; the second card's bar is undimmed and the first's is dimmed

#### Scenario: All mode marks the cards that move
- **WHEN** all mode is on, the built-in is selected, the external monitor's brightness is known and a third display's brightness is unknown
- **THEN** the built-in shows the marker and a bold name, the external monitor shows a dimmed marker, and the third display shows no marker

### Requirement: Status line
The TUI SHALL show a status line: a badge while all mode is on, then either the latest error, alone and in bold, or the all-mode text and the result of `u` or `m`, joined with ` · `. The line SHALL be cut to the layout width with `…`. A step, typed value, bar click, `u` or `m` SHALL clear the error and any earlier result, even if no value changes. The result SHALL also clear after about 3 s; the error SHALL also clear when the selection moves, all mode is toggled or the displays are reloaded.

#### Scenario: All mode shown
- **WHEN** the user presses `a`
- **THEN** the status line shows that all displays move together

#### Scenario: Result of m shown
- **WHEN** the user presses `m`
- **THEN** the status line shows what `m` did, and it is gone about 3 s later

#### Scenario: Error replaces a result
- **WHEN** the result of `m` is showing and the user types `150` then `Enter`
- **THEN** the status line shows only the out-of-range error, in bold, and it clears when the user moves to another display; the result of `m` does not come back

#### Scenario: Step clears an error with no change
- **WHEN** an error shows, the selected display is at 100 and the user presses `→`
- **THEN** the error clears, and the display stays at 100

### Requirement: Key help
The TUI SHALL show a key help line listing only `↑↓`, `←→`, `Enter`, `a`, `m`, `u`, `?` and `q`, wrapped between entries when the terminal is too narrow. While the value box is open, the line SHALL list only the typing keys instead: digits, `Enter`, `Backspace` and `Esc`. `?` SHALL show or hide the full key list, mouse actions included; an entry too wide for a line SHALL end with `…`. The list SHALL be hidden only while the value box is open. `Esc` hides it (see Escape and quit).

#### Scenario: Full key list
- **WHEN** the user presses `?`
- **THEN** the keys not on the help line (such as `t`, `H` and `Shift+→`) and the mouse actions are listed below it, and `Esc` hides them again

#### Scenario: Mouse help
- **WHEN** the user presses `?` on a layout wide enough for one line
- **THEN** the mouse actions show as three entries, `mouse click card  click/drag bar  scroll ±1`, with two spaces between them like the other entries

#### Scenario: Mouse help on a narrow layout
- **WHEN** the layout is 40 columns wide and the user presses `?`
- **THEN** the mouse help wraps between entries: `mouse click card  click/drag bar` on one line and `scroll ±1` on the next, and no mouse action is cut off

#### Scenario: Help line while typing
- **WHEN** the user presses `5`
- **THEN** the help line lists only digits, `Enter`, `Backspace` and `Esc`, and after `Esc` it lists `↑↓`, `←→`, `Enter`, `a`, `m`, `u`, `?` and `q` again

### Requirement: Select a display
`↑` and `k` SHALL select the card above. `↓` and `j` SHALL select the card below. The selection SHALL stop at the first and last cards, with no wrap. Moving the selection SHALL close the value box and drop any number typed, so it never lands on another display.

#### Scenario: Move down
- **WHEN** the first card is selected and the user presses `j`
- **THEN** the second card is selected

#### Scenario: Stop at the bottom
- **WHEN** the last card is selected and the user presses `↓`
- **THEN** the last card stays selected

### Requirement: Modifier keys
`Ctrl+C` SHALL quit at any time. Any other key held with `Ctrl` or `Alt`, such as `Ctrl+L`, `Ctrl+U`, `Ctrl+R` or `Alt+l`, SHALL do nothing and SHALL NOT count as input for the re-read pause in Live values. Only the bare keys are bound.

#### Scenario: Ctrl+L does nothing
- **WHEN** the selected display is at 60 and the user presses `Ctrl+L`
- **THEN** the display stays at 60 and nothing else changes

#### Scenario: Alt with a letter does nothing
- **WHEN** the user presses `Alt+r`
- **THEN** the displays are not reloaded

### Requirement: Step brightness
`→` and `l` SHALL raise the selected display's brightness by 1. `←` and `h` SHALL lower it by 1. `Shift+→` and `L` SHALL raise it by 10, and `Shift+←` and `H` lower it by 10. Results SHALL be clamped to 0–100. The card SHALL show the new value at once, before the write completes.

#### Scenario: Step up by 10
- **WHEN** the selected display is at 62 and the user presses `L`
- **THEN** the card shows 72 at once, and 72 is sent to the display

#### Scenario: Clamp at 100
- **WHEN** the selected display is at 95 and the user presses `Shift+→`
- **THEN** it is set to 100

#### Scenario: Unknown brightness
- **WHEN** the selected display's brightness is unknown and the user presses `→`
- **THEN** nothing is written, and the status line says to type a value first

#### Scenario: Type a value on an unknown display
- **WHEN** the selected display's brightness is unknown and the user types `50` and presses `Enter`
- **THEN** 50 is written, and the card shows 50 from then on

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

### Requirement: Other changes close the value box
A step (arrow keys, `h`, `l`, `H`, `L`), a mouse-wheel step, or a click or drag on a bar SHALL close the value box and drop any number typed, so a later `Enter` cannot replace the value just set.

#### Scenario: Step while typing
- **WHEN** the selected display is at 60, the user types `4` and then presses `→`
- **THEN** the display goes to 61, the value box closes, and a following `Enter` does not set 4

#### Scenario: Bar click while typing
- **WHEN** the user types `4` and then clicks the middle of the external monitor's bar
- **THEN** the external monitor is set to about 50, the value box closes, and the typed `4` is dropped

### Requirement: Escape and quit
`Esc` SHALL close the value box and clear the typed number when the box is open; otherwise it SHALL hide the full key list when that is open; otherwise it SHALL quit. `q` and `Ctrl+C` SHALL quit at any time. On quit, the TUI SHALL first drop any input not yet handled and restore the terminal, then wait at most 2 seconds for each display's latest value to be written, including writes started before a reload.

#### Scenario: Mouse moved while quitting
- **WHEN** a write to the external monitor is slow, the user presses `q` and moves the mouse over the terminal during the wait
- **THEN** mouse reporting is already off, and no mouse escape codes reach the shell after dyuti exits

#### Scenario: Esc clears first
- **WHEN** the user has typed `4` and presses `Esc`
- **THEN** the typed number clears and the TUI stays open

#### Scenario: Esc quits
- **WHEN** neither the value box nor the full key list is open and the user presses `Esc`
- **THEN** the TUI quits and the terminal is restored

#### Scenario: Esc order with the full key list open
- **WHEN** the full key list is open and the user types `4` then presses `Esc`
- **THEN** the typed number clears and the full key list shows again; a second `Esc` hides it, and a third `Esc` quits

#### Scenario: Ctrl+C quits
- **WHEN** the value box is open and the user presses `Ctrl+C`
- **THEN** the TUI quits and the terminal is restored

#### Scenario: Quit right after a change
- **WHEN** the user presses `L` and then `q` straight away
- **THEN** the new value still reaches the display before dyuti exits

#### Scenario: Quit right after a change and a reload
- **WHEN** the user presses `L` on the external monitor, then `r`, then `q` straight away
- **THEN** the new value still reaches the external monitor before dyuti exits

### Requirement: All displays together
`a` SHALL toggle all mode ("all displays together"). When it is on, each change to the selected display SHALL apply the same change to every display whose brightness is known. Each display is clamped to 0–100 on its own. A typed exact value sets the selected display to that value. It moves every other known display by the same difference. When the selected display's brightness is unknown or still being read, a typed value or a click on its bar sets it alone.

#### Scenario: Step keeps the offset
- **WHEN** all mode is on, the built-in is at 60, the external monitor at 40, and the user presses `l` on the built-in
- **THEN** the built-in goes to 61 and the external monitor to 41

#### Scenario: Typed value keeps the offset
- **WHEN** all mode is on, the built-in is at 60, the external monitor at 40, and the user types `70` and presses `Enter` on the built-in
- **THEN** the built-in goes to 70 and the external monitor to 50

#### Scenario: Typed value on an unknown display in all mode
- **WHEN** all mode is on, the selected display's brightness is unknown, another display is at 40, and the user types `70` and presses `Enter`
- **THEN** the selected display goes to 70 and the other display stays at 40

#### Scenario: Clamp per display
- **WHEN** all mode is on, the built-in is at 95, the external monitor at 40, and the user presses `L`
- **THEN** the built-in goes to 100 and the external monitor to 50

#### Scenario: Toggle off
- **WHEN** all mode is on and the user presses `a`
- **THEN** all mode turns off, and later changes apply to the selected display only

### Requirement: Colour themes
The TUI SHALL offer these colour themes, in this order: `starship` (the default; the terminal's 16 ANSI colours), `cyan`, `amber`, `violet` and `plain` (the terminal's own text colour only). `t` SHALL switch to the next theme, wrapping from `plain` to `starship`, and the header SHALL show `theme: <name>` for about 2 seconds. When `theme: <name>` does not fit beside the title, it SHALL be left out whole, never cut. dyuti stores no setting of its own.

#### Scenario: Cycle themes
- **WHEN** the user presses `t`
- **THEN** the TUI redraws in the next theme, and the header shows its name for about 2 seconds

#### Scenario: Theme name on a narrow layout
- **WHEN** the layout is too narrow for `theme: <name>` beside the title and the user presses `t`
- **THEN** the TUI redraws in the next theme, the header shows the title only, and no part of `theme: <name>` shows

### Requirement: Starting theme
The TUI SHALL start in the theme named by the `DYUTI_THEME` environment variable (case and surrounding spaces ignored). When `DYUTI_THEME` is unset, blank or not a known theme name, it SHALL start in `plain`, the theme with no colours, if `NO_COLOR` is set to a non-empty value, else in the default (`starship`). An unknown name SHALL be reported in the status line in both cases.

#### Scenario: NO_COLOR
- **WHEN** dyuti starts with `NO_COLOR=1` and no `DYUTI_THEME`
- **THEN** it opens in the `plain` theme, with no colours

#### Scenario: Theme named
- **WHEN** dyuti starts with `DYUTI_THEME=violet` and `NO_COLOR=1`
- **THEN** it opens in the `violet` theme

#### Scenario: Unknown theme name
- **WHEN** dyuti starts with `DYUTI_THEME=neon`
- **THEN** it opens in the `starship` theme, and the status line says `DYUTI_THEME` was not understood and lists the theme names

#### Scenario: Unknown theme name with NO_COLOR
- **WHEN** dyuti starts with `DYUTI_THEME=neon` and `NO_COLOR=1`
- **THEN** it opens in the `plain` theme, and the status line says `DYUTI_THEME` was not understood and lists the theme names

### Requirement: Nerd Font glyphs
When `DYUTI_NERD_FONT` is `1`, `true`, `yes` or `on`, the TUI SHALL draw a Nerd Font laptop or desktop icon for each display and round ends on the bars, except in a theme whose fill and track are the same colour (plain), where bars keep square ends and a shaded track so the level still shows. Otherwise it SHALL use only characters found in standard monospace fonts. The layout width SHALL be the same either way.

#### Scenario: Nerd Font on
- **WHEN** dyuti starts with `DYUTI_NERD_FONT=1`
- **THEN** each card shows a laptop or desktop icon before the name and its bar has round ends

### Requirement: Bar fill edge
The cell where a bar's fill ends SHALL show a partial block for the part of that cell that is filled. With a shaded track (without Nerd Font, or in the plain theme), the rest of that cell SHALL be left on the terminal background, like the shaded track cells. With the Nerd Font solid track, the rest of that cell SHALL be the track colour.

#### Scenario: Shaded track
- **WHEN** dyuti runs without Nerd Font and a bar's fill ends partway through a cell
- **THEN** that cell shows a partial block with no track colour behind it, so no solid chunk shows beside the `░` cells

#### Scenario: Nerd Font solid track
- **WHEN** dyuti runs with `DYUTI_NERD_FONT=1` in the `starship` theme and a bar's fill ends partway through a cell
- **THEN** the rest of that cell is the track colour, so the track runs on without a gap

### Requirement: Live values
The TUI SHALL re-read each display to follow changes made outside dyuti: the built-in about every 1 second, a DDC monitor about every 10 seconds. It SHALL NOT re-read a display while a value is on its way to it, nor within 1 second of the user's last press of a key dyuti acts on, or mouse click, drag or wheel step (other keys, pointer moves and releases do not count). A changed DDC value SHALL be shown only once a confirming read agrees. A failed re-read SHALL keep the value shown.

#### Scenario: Changed on the monitor
- **WHEN** the TUI is open and the user changes the external monitor's brightness with the monitor's own buttons
- **THEN** the external monitor's card shows the new value within about 10 seconds

#### Scenario: Changes pause re-reads
- **WHEN** the user presses `l` on the built-in every 0.5 seconds for 5 seconds
- **THEN** no display is re-read during those presses, and re-reads resume 1 second after the last press

#### Scenario: No re-read while a value is on its way
- **WHEN** a write to the external monitor is still in progress
- **THEN** the external monitor is not re-read until that write finishes

#### Scenario: One odd DDC reply
- **WHEN** the external monitor's card shows 40, one re-read returns 80 and the next returns 40
- **THEN** the card shows 40 throughout

#### Scenario: Failed re-read
- **WHEN** the external monitor's card shows 40 and a re-read of it fails
- **THEN** the card still shows 40 and no read error is shown for it

### Requirement: Held DDC reads
A DDC re-read that differs from the value shown SHALL be held back, and the display re-read about 300 ms later. The held value SHALL show only if that read agrees. If it fails or gives yet another value, the held value SHALL be dropped, that other value SHALL NOT be held either, and re-reads go back to about every 10 seconds. A held value gets one quick confirming read only. When the user sets a new value for that display, any held read SHALL be dropped.

#### Scenario: Change confirmed
- **WHEN** the external monitor's card shows 40, a re-read returns 80 and the re-read about 300 ms later also returns 80
- **THEN** the card shows 80 after that second read, not about 10 seconds later

#### Scenario: Confirming read gives another value
- **WHEN** the external monitor's card shows 40, a re-read returns 80 and the confirming read returns 60
- **THEN** the card keeps 40, neither 80 nor 60 is held, and the next re-read comes about 10 seconds later

#### Scenario: Confirming read fails
- **WHEN** the external monitor's card shows 40, a re-read returns 80 and the confirming read fails
- **THEN** the card keeps 40, 80 is dropped, no read error is shown, and the next re-read comes about 10 seconds later

#### Scenario: User change drops a held read
- **WHEN** the external monitor's card shows 40, a re-read returns 80, the user sets 50 and the next re-read returns 80
- **THEN** the card shows 50 until a further re-read also returns 80

### Requirement: Match
`m` SHALL set every display whose value is known or unknown to the selected display's value; a display still being read is left alone. When the selected display's value is not known, `m` SHALL write nothing and say why in the status line.

#### Scenario: Match two displays
- **WHEN** the built-in panel is selected at 60, the external monitor is at 40, and the user presses `m`
- **THEN** the external monitor is set to 60, and the status line says `every display set to 60%`

### Requirement: Result of m
The status line SHALL show the result of `m` for about 3 seconds. When no display is still being read, it is `every display set to N%`, or `already the same` when nothing was written. Otherwise it names the displays still being read, joined by `, `: `set to N%; still reading <names>` when something was written, else `nothing set yet; still reading <names>`.

#### Scenario: Already the same
- **WHEN** the built-in panel is selected at 60, the external monitor is at 60, and the user presses `m`
- **THEN** nothing is written and the status line says `already the same`

#### Scenario: Match while a display is still being read
- **WHEN** the built-in panel is selected at 60, a third display is at 40, the external monitor's first read is still running, and the user presses `m`
- **THEN** the third display is set to 60, and the status line says `set to 60%; still reading External Monitor`

#### Scenario: Nothing to set while a display is still being read
- **WHEN** the built-in panel is selected at 60, the external monitor's first read is still running, and the user presses `m`
- **THEN** nothing is written, and the status line says `nothing set yet; still reading External Monitor`

### Requirement: Undo
`u` SHALL set every display back to the first value read for it since the TUI opened, kept across reloads by display id. A DDC re-read that comes back while a value is on its way SHALL NOT count, as it is unconfirmed; the first read after start or a reload, and built-in reads, still count. Displays whose value was never read are left alone. The status line SHALL say whether anything was restored, for about 3 seconds.

#### Scenario: Undo after changes
- **WHEN** the TUI opened with the built-in at 50 and the external monitor at 45, and the user changed both
- **THEN** pressing `u` sets the built-in to 50 and the external monitor to 45

#### Scenario: Re-read during a write is not the start value
- **WHEN** the external monitor's first read failed, the user sets 50, and a re-read returning 30 comes back while 50 is on its way
- **THEN** 30 is not kept as the external monitor's start value for `u`

### Requirement: Reload
`r` SHALL find the displays again and read their brightness. The TUI SHALL also reload by itself as set out in Automatic reload. The same display SHALL stay selected when it is still present (matched by id). Otherwise the first card is selected. A reload closes the value box. When finding the displays fails, the TUI SHALL show no cards and say `reload failed` with the reason in the status line.

#### Scenario: External monitor plugged in while open
- **WHEN** the TUI shows only the built-in, the user plugs in the external monitor and presses `r`
- **THEN** both displays are shown and the built-in stays selected

#### Scenario: Reload fails
- **WHEN** the user presses `r` and finding the displays fails
- **THEN** no cards are shown and the status line says `reload failed` followed by the reason

### Requirement: Automatic reload
The TUI SHALL check the list of online displays about every 2 seconds and reload, as if `r` was pressed, when it changes. The check SHALL run even while input keeps arriving, such as mouse motion or a held key, so a display plugged in or out is picked up within about 2 seconds whatever the user is doing.

#### Scenario: External monitor plugged in, no key pressed
- **WHEN** the TUI shows only the built-in and the user plugs in the external monitor
- **THEN** within about 2 seconds of the monitor coming online the TUI reloads by itself, and both displays are shown without pressing `r`

#### Scenario: External monitor plugged in while a key is held
- **WHEN** the user holds `l` on the built-in and plugs in the external monitor
- **THEN** within about 2 seconds of the monitor coming online both displays are shown

### Requirement: Reload waits for writes
Before finding the displays again, on `r` or an automatic reload, the TUI SHALL wait up to 2 seconds for values already on their way to be written. Any status-line error or result of `u` or `m` SHALL clear when the reload starts, and `reloading…` SHALL show during the wait. Only then SHALL the new reads start. A write still running after the wait, or a value held behind it, SHALL NOT hold up this or any later reload (see Write stuck past a reload and Value held behind a stuck write).

#### Scenario: Reload right after a change
- **WHEN** the user presses `L` on the external monitor and then `r` while that write is in progress
- **THEN** the external monitor is read again only after the write finishes, and the card shows the new value

#### Scenario: Stuck write
- **WHEN** a write to the external monitor does not finish and the user presses `r`
- **THEN** the reload goes ahead about 2 seconds later

#### Scenario: Stuck write and a second reload
- **WHEN** a write to the external monitor stays stuck past one reload's wait and the user presses `r` again
- **THEN** the second reload does not wait for that stuck write

#### Scenario: Error showing at reload
- **WHEN** the status line shows an error, a write is on its way and the user presses `r`
- **THEN** the error clears and `reloading…` shows during the wait

#### Scenario: Result of m showing at reload
- **WHEN** the status line shows the result of `m`, a write is on its way and the user presses `r`
- **THEN** the result clears and `reloading…` shows during the wait

### Requirement: Value held behind a stuck write
A reload SHALL NOT wait for a value that waits behind a write stuck since an earlier reload, as that would mean waiting for the stuck write. The value SHALL NOT be dropped: it SHALL be sent once the stuck write ends, before the display's next first read, so the card then shows it.

#### Scenario: Value held behind a stuck write at a second reload
- **WHEN** a write to the external monitor stays stuck past one reload's wait, the user types `40` and presses `Enter` on it, and then presses `r` again
- **THEN** the second reload goes ahead at once; once the stuck write ends, 40 is written and then the external monitor is read, and the card shows 40

### Requirement: Write stuck past a reload
When a write is still running after a reload's 2 s wait, the reload SHALL go ahead, but new reads and writes for that display (same id) SHALL wait until the old write ends. Until then that display's card SHALL show as still being read: a step or the wheel says `still reading <name>…`, and a typed value or bar click is kept and sent once the old write ends, right after the first read. Quitting SHALL still wait at most 2 s in total for all writes, old and new.

#### Scenario: Step while the old write is stuck
- **WHEN** a write to the external monitor stays stuck past a reload's wait and the user presses `→` on it
- **THEN** the card shows a spinner, the status line says `still reading External Monitor…`, and nothing is written

#### Scenario: Typed value while the old write is stuck
- **WHEN** a write to the external monitor stays stuck past a reload's wait and the user types `40` and presses `Enter` on it
- **THEN** nothing is sent while the old write runs; once it ends, the external monitor is read first and then set to 40

#### Scenario: Quit while the old write is stuck
- **WHEN** a write to the external monitor stays stuck, a typed `40` waits behind it, and the user presses `q`
- **THEN** dyuti exits within about 2 s, and 40 is not sent if the old write is still stuck then

### Requirement: Stuck write under a guessed pairing
When the DDC pairing in the old or the new display list is a guess (see Guessed DDC pairing in display-brightness), a reload can give one monitor's DDC channel to another. New reads and writes for every DDC display SHALL then wait for any old DDC write still running, as set out in Write stuck past a reload, not only those with the same id. The built-in SHALL never wait for a DDC write. When no pairing is a guess, only the same display waits.

#### Scenario: Stuck write under a guessed pairing
- **WHEN** two external monitors `Left` and `Right` could not be told apart, a write to `Left` stays stuck past a reload's wait, and the user sets `Right` to 70
- **THEN** the built-in is read at once, but neither monitor is read or written while the old write runs, and both cards show as still being read; once it ends, both are read and `Right` is set to 70

#### Scenario: Stuck write with no guessed pairing
- **WHEN** no DDC pairing is a guess, a write to `Left` stays stuck past a reload's wait, and the user sets `Right` to 70
- **THEN** `Right` is read and set to 70 at once, while `Left` waits for its old write

### Requirement: First read comes first
The first read of a display after start or a reload SHALL go out before any value set for it while that read was pending, so it reads the display's own value. That value SHALL be the display's start value for `u` when it is the first value read since the TUI opened. A value set while the read was pending SHALL be written after the read and SHALL NOT be replaced by it.

#### Scenario: Typed value before the first read
- **WHEN** the external monitor is at 30, its first read is pending, and the user types `40` and presses `Enter`
- **THEN** the read returns 30, then 40 is written, the card shows 40, and `u` later sets it back to 30

### Requirement: Latest-value writes
Each display SHALL have at most one write in progress. Of the values asked for during that write, only the latest SHALL be sent next. The others are dropped. A slow write on one display SHALL NOT delay writes to another display or keep the screen from responding to keys.

#### Scenario: Key held down
- **WHEN** the user holds `l` on the external monitor and 30 steps arrive while one DDC write is in progress
- **THEN** after that write, the external monitor gets one write: the value from the last step

#### Scenario: Slow monitor does not block the built-in
- **WHEN** a write to the external monitor is in progress and the user changes the built-in
- **THEN** the built-in changes without waiting for the write to the external monitor

### Requirement: Read failure shown
When a display's first read fails, its card SHALL show the reason in bold on a line under it until a later read succeeds or a new value is set; a write error is shown in its place when there is one. Stepping a display whose first read is still running, with keys or the wheel, or pressing `m` on it, SHALL say that it is still being read, and write nothing. A typed value or a click on its bar SHALL still be written.

#### Scenario: External monitor does not answer
- **WHEN** the external monitor's first read fails
- **THEN** its card shows `?` and a line saying why the read failed

#### Scenario: Still reading
- **WHEN** the user presses `→` on the external monitor while its first read is still running
- **THEN** the status line says the external monitor is still being read, and nothing is written

#### Scenario: Typed value while still reading
- **WHEN** the user types `40` and presses `Enter` on the external monitor while its first read is still running
- **THEN** the external monitor is set to 40% and the late read does not replace it

### Requirement: Write failure shown
When a write fails, the TUI SHALL show `write failed: <reason>` in bold on a line under that display's card and mark its value with `!`, until a new value is set for that display. It SHALL keep running. Any change aimed at that display (step, typed value, bar click or drag, wheel, `m`, `u`, all mode) SHALL write it again, even when the target equals the value shown. While a value is on its way to a display, a spinner SHALL show next to its value until the write of the latest value finishes.

#### Scenario: External monitor unplugged while open
- **WHEN** the external monitor is unplugged and the user changes its brightness
- **THEN** the external monitor's card shows that the write failed, and the TUI stays open

#### Scenario: Match after a failed write
- **WHEN** the built-in is selected at 60, the external monitor shows 60 with `!`, and the user presses `m`
- **THEN** 60 is written to the external monitor again, and the status line says `every display set to 60%`, not `already the same`

#### Scenario: Slow DDC write
- **WHEN** the user changes the external monitor's brightness and the DDC write takes a moment
- **THEN** a spinner shows next to the external monitor's value until the write finishes

### Requirement: Only the latest write failure shown
Only a failure of the latest value asked for on a display SHALL be shown. When an older write fails after a newer value was asked for, its failure SHALL NOT be shown; the newer write's result decides what the card shows.

#### Scenario: Older write fails, newer one succeeds
- **WHEN** a write of 40 to the external monitor is in progress, the user sets 50, the write of 40 fails and the write of 50 succeeds
- **THEN** the external monitor's card shows 50 with no write failure

### Requirement: Mouse
The TUI SHALL accept the mouse when the terminal reports it. A left click on a card SHALL select it. A left click on a bar SHALL select that display and set it to the value under the pointer, from 0 at the bar's first cell to 100 at its last. The wheel SHALL select the display under the pointer and step it by 1: up raises it, down lowers it. Outside any card the wheel SHALL step the selected display the same way. All mode applies as it does for keys.

#### Scenario: Click on a bar
- **WHEN** the user clicks the middle of the external monitor's bar
- **THEN** the external monitor is selected and set to about 50

#### Scenario: Wheel
- **WHEN** the pointer is over the built-in's card and the user scrolls up
- **THEN** the built-in is selected and goes up by 1

#### Scenario: Wheel down
- **WHEN** the pointer is over the external monitor's card and the user scrolls down
- **THEN** the external monitor is selected and goes down by 1

### Requirement: Mouse drag
A drag that starts on a bar SHALL keep setting that display from the pointer's column, whatever line the pointer is on: left of the bar is 0, right of it 100. A drag that does not start on a bar SHALL do nothing. When the terminal is so narrow that the bar is one cell wide, a click on that cell, or a drag on it or right of it, SHALL set 100, and on the marker or cap left of it 0. With no bar (see Narrow card bar row), a click on that row SHALL only select the card.

#### Scenario: Fast drag to the end
- **WHEN** the user presses on the external monitor's bar and drags quickly past its right end
- **THEN** the external monitor is set to 100

#### Scenario: One-cell bar
- **WHEN** the TUI runs 17 columns wide and the user clicks the bar's only cell
- **THEN** the display is set to 100

### Requirement: DDC pairing note
When the DDC pairing of some displays is a guess (see display-brightness), the status line SHALL show `could not tell <names> apart; DDC pairing is a guess`, at start and after a reload. It SHALL use the colour of the result of `u` or `m`, not the error style, and stay until the next change or reload. An error, such as the unknown `DYUTI_THEME` warning, SHALL show over it (see DDC pairing note after an error). The result of `u` or `m` SHALL replace it for good, as `u` and `m` count as a change.

#### Scenario: Two monitors of the same model
- **WHEN** the TUI opens and two external monitors named `Left` and `Right` could not be told apart
- **THEN** the status line shows `could not tell Left, Right apart; DDC pairing is a guess`, not in bold

#### Scenario: Note replaced by the result of m
- **WHEN** the pairing note shows and the user presses `m`
- **THEN** the result of `m` shows, and the note does not come back when that result clears

### Requirement: DDC pairing note after a cut-short walk
When a guessed pairing comes from a registry walk that was cut short (see Pairing after a cut-short walk in display-brightness), the DDC pairing note SHALL read `display list changed while reading; DDC pairing of <names> may be wrong, try again` in place of `could not tell <names> apart; DDC pairing is a guess`. It SHALL follow the same rules as the DDC pairing note, at start and after a reload.

#### Scenario: Reload during a hot-plug
- **WHEN** the IORegistry keeps changing through all 3 walk passes of a reload, and the external monitor `Right` is paired by traversal order
- **THEN** the status line shows `display list changed while reading; DDC pairing of Right may be wrong, try again`, not in bold

### Requirement: DDC pairing note after an error
An error from an action that changes nothing SHALL hide the DDC pairing note only while the error shows, and the note SHALL come back once the error clears. Such actions are: an out-of-range typed value, a step or `m` on a display whose value is unknown or still being read, and the wheel on such a display. Any other step, typed value, bar click, wheel step, `u` or `m` SHALL clear the note, even if no value changes, and it SHALL NOT come back before the next reload.

#### Scenario: Out-of-range value over the note
- **WHEN** the pairing note shows and the user types `150` then `Enter`
- **THEN** the out-of-range error shows in place of the note, and the note comes back once the error clears

#### Scenario: Step on a display still being read
- **WHEN** the pairing note shows and the user presses `→` on a display whose first read is still running
- **THEN** `still reading <name>…` shows, and the note comes back once that clears

#### Scenario: Real change clears the note
- **WHEN** the pairing note shows and the user presses `→` on a display at 40
- **THEN** the display goes to 41 and the note does not come back
