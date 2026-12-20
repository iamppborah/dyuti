# Proposal

## Why

When macOS's "Automatically adjust brightness" is on, the built-in panel's brightness keeps moving by itself. During hardware testing it drifted from 42 to 89 to 34 between dyuti runs, and a value set by dyuti can be undone a moment later. Nothing in dyuti tells the user why. A probe showed that macOS reports this setting to an ordinary process without root or privacy permissions, so dyuti can show it.

## What Changes

- dyuti reads whether macOS automatic brightness is on for the built-in panel. It only reads: a probe showed that macOS accepts a request to change the setting from dyuti but ignores it, so turning it off stays in System Settings.
- `dyuti list` shows the state for the built-in panel. `dyuti list --json` gains an `auto_brightness` field on every display: `true` or `false` for the built-in panel, `null` for external monitors or when the state cannot be read. Existing fields do not change.
- The TUI shows "auto-brightness on" on the built-in panel's card while the setting is on, and follows changes made in System Settings while it is open.
- External monitors are not covered: DDC/CI has no standard control for a monitor's own automatic brightness, and macOS's setting does not apply to them.

## Capabilities

### New Capabilities
- `auto-brightness-status`: reading macOS's automatic-brightness setting for the built-in panel and showing it in the CLI (text and JSON) and the TUI.

### Modified Capabilities
<!-- None in openspec/specs yet. The `list` JSON shape and the TUI card come from the in-flight change `add-brightness-control`; this change adds to them without changing their existing behaviour. -->

## Impact

- Code: the built-in display backend (a new read of the setting through macOS's private CoreBrightness framework), the backend's control trait (an optional "auto brightness" read with a default of "not supported"), `list` output and its JSON struct, and the TUI card and refresh path. The fake backend gains a scripted value for tests.
- API: `dyuti list --json` gets one new field, `auto_brightness`. This is additive; scripts that ignore unknown fields keep working.
- Dependencies: none new. CoreBrightness is loaded at run time like DisplayServices, so a missing or changed framework only makes the state unknown.
- Depends on `add-brightness-control`, which should be archived first so its specs exist under `openspec/specs/`.
