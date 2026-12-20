# display-brightness Specification

## Purpose

Defines which displays dyuti can see, how each display is identified, and how its brightness is read and set as a 0–100 percent. Covers the built-in panel and external DDC/CI monitors on macOS.

## Requirements

### Requirement: Display discovery
The system SHALL list every display that macOS reports as online. The built-in panel has kind `builtin`. Every other display has kind `ddc`, even one with no DDC channel. A display that is unplugged SHALL NOT be listed.

#### Scenario: Built-in and external monitor connected
- **WHEN** the built-in panel and one external monitor are both online
- **THEN** the list holds two displays: one of kind `builtin` and one of kind `ddc`

#### Scenario: External monitor unplugged
- **WHEN** only the built-in panel is online
- **THEN** the list holds exactly one display, of kind `builtin`

#### Scenario: External display with no DDC channel
- **WHEN** an external display is online but has no DDC channel
- **THEN** `list` includes it, with kind `ddc`

### Requirement: Registry change during discovery
When the IORegistry changes while discovery walks the DDC channels, such as on a hot-plug, discovery SHALL start the walk again from scratch, up to 3 passes in all, and use the last pass's result. When that last pass was also cut short, discovery SHALL still use it, but SHALL mark the result as incomplete and SHALL NOT pass it off as complete (see Pairing after a cut-short walk).

#### Scenario: Monitor plugged in during discovery
- **WHEN** a second external monitor is plugged in while `dyuti list` walks the DDC channels, and the next pass is not interrupted
- **THEN** the walk runs again, and each external monitor that has a DDC channel is paired with one instead of showing as having no DDC channel

### Requirement: Pairing after a cut-short walk
When discovery's result is incomplete (see Registry change during discovery), a channel may be missing. Every external monitor not paired by location or by vendor and product SHALL then be marked as guessed, even a lone one paired by traversal order or one with no DDC channel. A monitor paired by location or by vendor and product SHALL be marked only under the usual rules. The user is told (see DDC pairing note after a cut-short walk in brightness-cli and brightness-tui).

#### Scenario: Registry keeps changing through every pass
- **WHEN** the IORegistry changes during all 3 passes, one external monitor matches its channel by vendor and product, and a second external monitor got no DDC channel
- **THEN** `list` still shows both monitors, the second is marked as guessed, and the first is not

#### Scenario: Lone monitor after a cut-short walk
- **WHEN** the IORegistry changes during all 3 passes and the only external monitor is paired by traversal order
- **THEN** that monitor is marked as guessed

### Requirement: DDC channel pairing
Each external monitor SHALL be paired with a DDC channel by these rules in order: same location, then same vendor, product and non-zero serial, then same vendor and product, then traversal order for what is left. Each rule SHALL run across all channels before the next rule starts, so a channel with a weaker match never takes a monitor that another channel matches by location or serial.

#### Scenario: Two monitors of the same model
- **WHEN** two external monitors of the same model are online, one channel reports no serial, and the other channel's serial matches the second monitor
- **THEN** the second monitor is driven through the channel with its serial, and the first monitor through the other channel

### Requirement: Guessed DDC pairing
Discovery SHALL mark a display's DDC pairing as a guess when the traversal-order rule had to choose among more than one display, or after a cut-short walk. Every external monitor not paired by location or by vendor and product is then marked. A pairing by vendor and product alone SHALL also be marked when more than one free display had that vendor and product. This mark is internal: it SHALL NOT appear as a JSON field. How it is reported is defined by brightness-cli and brightness-tui.

#### Scenario: Two monitors that cannot be told apart
- **WHEN** two external monitors report no location, vendor or product that matches their channels
- **THEN** both are marked as guessed, and `list --json` has no extra field for it

#### Scenario: Two identical monitors paired by model
- **WHEN** two external monitors of the same model report no serial and no location
- **THEN** both are marked as guessed

#### Scenario: Identical monitors told apart by serial
- **WHEN** two external monitors of the same model report different serials that match their channels
- **THEN** neither is marked as guessed

### Requirement: Guessed pairing with a shared serial
When two or more free external displays share the same vendor, product and non-zero serial, and a channel is paired to one of them by serial, discovery SHALL mark every display in that group as guessed, the same mark as in Guessed DDC pairing. A display whose serial no other free display shares SHALL NOT be marked for its serial pairing.

#### Scenario: Identical monitors sharing a serial
- **WHEN** two external monitors of the same model report the same non-zero serial, no location matches, and a channel reports that serial
- **THEN** both are marked as guessed, and `dyuti list` prints the `could not tell <names> apart` note

#### Scenario: Unique serial beside a shared one
- **WHEN** two external monitors share a serial and a third monitor of the same model has its own serial that matches its channel
- **THEN** the two that share the serial are marked as guessed, and the third is not

### Requirement: Stable display id
Each display SHALL have an id: the display's UUID as macOS reports it, as an uppercase hyphenated string. For the same monitor on the same port, the id SHALL stay the same across replugs, reboots and dyuti runs. When macOS gives no UUID for a display, its id SHALL be `CGDISPLAY-<n>`, where `<n>` is the display's decimal CGDirectDisplayID. This fallback id is not covered by the stability rule: it MAY change across replugs and reboots.

#### Scenario: Id survives a replug
- **WHEN** the external monitor is unplugged and plugged back into the same port
- **THEN** `list` reports the same id for it as before

#### Scenario: No UUID from macOS
- **WHEN** macOS gives no UUID for a display whose CGDirectDisplayID is 5
- **THEN** its id is `CGDISPLAY-5`

### Requirement: List index
Each display SHALL have a 1-based list index. The built-in panel comes first, then the external monitors in the order macOS lists them. The index is a convenience: it MAY change when displays are added or removed.

#### Scenario: Built-in first
- **WHEN** the built-in panel and the external monitor are online
- **THEN** the built-in panel has index 1 and the external monitor has index 2

### Requirement: Display name
Each display SHALL have the name macOS shows for it in System Settings (for example `Built-in Display`, or a monitor's model name; the specs use `External Monitor` as the name of an example external monitor). When macOS gives no name, an external monitor with a DDC channel SHALL use the model name the monitor itself reports. When neither gives a name, or the name chosen is blank, the name SHALL be `Display <index>`.

#### Scenario: External monitor name
- **WHEN** the external monitor is online
- **THEN** its name is the one System Settings shows for it

#### Scenario: Monitor-reported name
- **WHEN** macOS gives no name for an external monitor with a DDC channel, and the monitor reports the model name `External Monitor`
- **THEN** its name is `External Monitor`

#### Scenario: No name available
- **WHEN** neither macOS nor the monitor gives a name for the display at index 2
- **THEN** its name is `Display 2`

#### Scenario: No name and no DDC channel
- **WHEN** macOS gives no name for the external monitor at index 2, and it has no DDC channel
- **THEN** its name is `Display 2`

#### Scenario: Blank macOS name
- **WHEN** macOS gives a blank name for the external monitor at index 2, and the monitor reports the model name `External Monitor`
- **THEN** its name is `Display 2`, as the blank macOS name is the name chosen

#### Scenario: Blank name
- **WHEN** macOS gives a blank name for the display at index 3
- **THEN** its name is `Display 3`

### Requirement: Brightness as a percent
Brightness SHALL be read and set as an integer percent from 0 to 100. On a DDC monitor with VCP 0x10 maximum `max`, a read gives round(current × 100 / max) and a set writes round(percent × max / 100), with halves rounding up. A current value above `max` reads as 100. On the built-in panel, the percent is the macOS brightness slider position, rounded to the nearest whole percent.

#### Scenario: DDC scale
- **WHEN** a DDC monitor reports maximum 100 and current 37
- **THEN** its brightness reads as 37

#### Scenario: DDC scale other than 100
- **WHEN** a DDC monitor reports maximum 255 and the user sets 50 percent
- **THEN** the value written is 128

#### Scenario: DDC current above maximum
- **WHEN** a DDC monitor reports maximum 255 and current 300
- **THEN** its brightness reads as 100

#### Scenario: Built-in matches Control Center
- **WHEN** the built-in brightness is set to 40
- **THEN** the macOS Control Center brightness slider shows 40 percent

#### Scenario: Built-in rounding
- **WHEN** the macOS brightness slider for the built-in panel is at 62.5% of its range
- **THEN** its brightness reads as 63

### Requirement: Unknown brightness
When a display's brightness cannot be read, the display SHALL still be listed, with its brightness reported as unknown. A failed read SHALL NOT be reported as a number. A read SHALL give up within 10 seconds, so one silent monitor cannot hang a command.

#### Scenario: DDC read fails
- **WHEN** the external monitor gives no valid reply to a brightness read
- **THEN** it is listed with unknown brightness

#### Scenario: Monitor does not answer
- **WHEN** an external monitor's DDC channel does not acknowledge at all
- **THEN** `list` still finishes within 10 seconds and shows that display with unknown brightness

### Requirement: Unreadable versus unreachable
A DDC read whose request is acknowledged but whose reply cannot be read SHALL fail as unreadable, not unreachable, and its message SHALL start with `unreadable:`. A read whose request is not acknowledged at all SHALL fail as unreachable. Either way the display is listed with unknown brightness.

#### Scenario: Reply I2C error
- **WHEN** the external monitor acknowledges the read request but reading the reply returns an I2C error
- **THEN** the read fails with a message starting `unreadable: reply I2C error`, and the display is listed with unknown brightness

### Requirement: Set without a readable scale
When a DDC monitor's maximum cannot be read but its channel answers, a set SHALL still be written, using a maximum of 100. The channel answers when the monitor acknowledges the Get VCP request, even if every reply read then fails. When the channel acknowledges no request at all, the set SHALL fail as unreachable and nothing is written.

#### Scenario: Reads garbled, writes work
- **WHEN** the external monitor returns invalid read replies but acknowledges writes, and the user sets 60
- **THEN** the value 60 is written and the set succeeds

#### Scenario: Request acknowledged, reply unreadable
- **WHEN** the external monitor acknowledges the read request but every reply read fails, and the user sets 60
- **THEN** the value 60 is written and the set succeeds

### Requirement: Fallback scale reused
Once a set has been written to a DDC monitor using the fallback maximum of 100, later sets SHALL reuse that maximum without reading the monitor first, until a successful read gives the real maximum.

#### Scenario: Fallback scale reused
- **WHEN** a set of 60 was written to the external monitor using the maximum of 100, and the user then sets 70
- **THEN** 70 is written without reading the monitor first

#### Scenario: Channel does not answer
- **WHEN** the external monitor's DDC channel acknowledges nothing, and the user sets 60
- **THEN** no value is written and the set fails as unreachable

### Requirement: Out-of-range percent
A percent below 0 or above 100 SHALL be rejected before anything is written to any display. How the rejection is reported is defined by brightness-cli (exit 2) and brightness-tui (status line).

#### Scenario: Above 100
- **WHEN** a caller asks for 120
- **THEN** the request is rejected and no display changes

### Requirement: Refused or unreachable display
A set SHALL fail as unreachable when an external monitor has no DDC channel, or when its write is not acknowledged after up to 3 attempts. A set SHALL fail as refused when macOS does not allow the built-in panel's brightness to change, or rejects the change. Other displays in the same request are still set.

#### Scenario: No DDC channel
- **WHEN** an external monitor has no DDC channel
- **THEN** setting its brightness fails as unreachable, with the reason "no DDC channel"

#### Scenario: Write not acknowledged
- **WHEN** the external monitor does not acknowledge 3 write attempts in a row
- **THEN** setting its brightness fails as unreachable

#### Scenario: Built-in change not allowed
- **WHEN** macOS reports the built-in panel's brightness cannot be changed
- **THEN** setting it fails as refused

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
