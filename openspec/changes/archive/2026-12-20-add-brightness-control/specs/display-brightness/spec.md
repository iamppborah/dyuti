# Spec Delta

## Purpose

Defines which displays dyuti can see, how each display is identified, and how its brightness is read and set as a 0–100 percent. Covers the built-in panel and external DDC/CI monitors on macOS.

## ADDED Requirements

### Requirement: Display discovery
The system SHALL list every display that macOS reports as online. The built-in panel has kind `builtin`. Every other display has kind `ddc`, even one with no DDC channel. A display that is unplugged SHALL NOT be listed.

#### Scenario: Built-in and external monitor connected
- **WHEN** the built-in panel and one external monitor are both online
- **THEN** the list holds two displays: one of kind `builtin` and one of kind `ddc`

#### Scenario: External monitor unplugged
- **WHEN** only the built-in panel is online
- **THEN** the list holds exactly one display, of kind `builtin`

### Requirement: Stable display id
Each display SHALL have an id: the display's UUID as macOS reports it, as an uppercase hyphenated string. For the same monitor on the same port, the id SHALL stay the same across replugs, reboots and dyuti runs.

#### Scenario: Id survives a replug
- **WHEN** the external monitor is unplugged and plugged back into the same port
- **THEN** `list` reports the same id for it as before

### Requirement: List index
Each display SHALL have a 1-based list index. The built-in panel comes first, then the external monitors in the order macOS lists them. The index is a convenience: it MAY change when displays are added or removed.

#### Scenario: Built-in first
- **WHEN** the built-in panel and the external monitor are online
- **THEN** the built-in panel has index 1 and the external monitor has index 2

### Requirement: Display name
Each display SHALL have the name macOS shows for it in System Settings (for example `Built-in Display`, or a monitor's model name; the specs use `External Monitor` as a stand-in for an external monitor). When macOS gives no name, the name SHALL be `Display <index>`.

#### Scenario: External monitor name
- **WHEN** the external monitor is online
- **THEN** its name is the one System Settings shows for it

### Requirement: Brightness as a percent
Brightness SHALL be read and set as an integer percent from 0 to 100. On a DDC monitor, the percent maps linearly onto the monitor's reported VCP 0x10 maximum and is rounded to the nearest step. On the built-in panel, the percent is the macOS brightness slider position.

#### Scenario: DDC scale
- **WHEN** a DDC monitor reports maximum 100 and current 37
- **THEN** its brightness reads as 37

#### Scenario: DDC scale other than 100
- **WHEN** a DDC monitor reports maximum 255 and the user sets 50 percent
- **THEN** the value written is 128

#### Scenario: Built-in matches Control Center
- **WHEN** the built-in brightness is set to 40
- **THEN** the macOS Control Center brightness slider shows 40 percent

### Requirement: Unknown brightness
When a display's brightness cannot be read, the display SHALL still be listed, with its brightness reported as unknown. A failed read SHALL NOT be reported as a number. A read SHALL give up within 10 seconds, so one silent monitor cannot hang a command.

#### Scenario: DDC read fails
- **WHEN** the external monitor gives no valid reply to a brightness read
- **THEN** it is listed with unknown brightness

#### Scenario: Monitor does not answer
- **WHEN** an external monitor's DDC channel does not acknowledge at all
- **THEN** `list` still finishes within 10 seconds and shows that display with unknown brightness

### Requirement: Set without a readable scale
When a DDC monitor's maximum cannot be read but its channel answers, a set SHALL still be written, using a maximum of 100. When the channel does not answer at all, the set SHALL fail as unreachable.

#### Scenario: Reads garbled, writes work
- **WHEN** the external monitor returns invalid read replies but acknowledges writes, and the user sets 60
- **THEN** the value 60 is written and the set succeeds

### Requirement: Out-of-range percent
A percent below 0 or above 100 SHALL be rejected as a bad argument. Nothing SHALL be written to any display when this happens.

#### Scenario: Above 100
- **WHEN** a caller asks for 120
- **THEN** the request is rejected and no display changes

### Requirement: Refused or unreachable display
A set SHALL fail for a display when no brightness control channel is found for it, or when the write fails after the retries allowed. Other displays in the same request are still set.

#### Scenario: No DDC channel
- **WHEN** an external monitor has no DDC channel
- **THEN** setting its brightness fails as refused or unreachable

#### Scenario: One display of several fails
- **WHEN** all displays are set and the write to the external monitor fails
- **THEN** the built-in is still set, and the external monitor is reported as failed

### Requirement: Brightness persists without dyuti running
A brightness set by dyuti SHALL stay in effect after dyuti exits. dyuti SHALL NOT run a daemon or background process, and SHALL NOT store brightness state of its own.

#### Scenario: CLI exits
- **WHEN** `dyuti set` sets the external monitor to 30 and exits
- **THEN** the external monitor stays at 30 and no dyuti process is left running

### Requirement: No privacy permissions
Reading and setting brightness SHALL NOT need any macOS privacy (TCC) permission, such as Accessibility, Input Monitoring or Screen Recording.

#### Scenario: Fresh install
- **WHEN** dyuti runs for the first time from a terminal
- **THEN** no macOS permission prompt appears and brightness can be read and set
