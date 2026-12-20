# Design

## Context

See proposal.md for the motivation. The built-in panel is driven through DisplayServices, loaded with `dlopen` in `backend/macos/builtin.rs`. The TUI reads displays through one worker thread per display (`tui/writer.rs`), which already re-reads the built-in about every second to follow outside changes. `dyuti list` reads each display on its own scoped thread (`cli.rs`).

A read-only probe (Python ctypes against the Objective-C runtime) found:

- `/System/Library/PrivateFrameworks/CoreBrightness.framework` loads, and has the class `BrightnessSystemClient`.
- `[[BrightnessSystemClient alloc] init]` then `copyPropertyForKey:@"DisplayBrightnessAuto"` returns an `NSNumber` that matches `system_profiler`'s "Automatically Adjust Brightness" (it read `1` while that said Yes). No root, no permission prompt.
- `setProperty:forKey:` returns YES but the value does not change, so writing is not possible for an ordinary process. This is why the change is read-only.

## Goals / Non-Goals

**Goals:**
- Read the setting cheaply enough to re-read about every second in the TUI.
- Never let a missing or changed private API break listing or setting brightness.

**Non-Goals:**
- Changing the setting, by any route (including editing CoreBrightness preferences as root).
- Any automatic-brightness state for external monitors.

## Decisions

### 1. An optional read on `Control`, with a default
Add `fn auto_brightness(&mut self) -> Option<bool> { None }` to the `Control` trait. Only the built-in control overrides it. The DDC control, and any future control, report unknown without code.
*Alternative:* a separate `Backend` method. Rejected: the TUI reads on per-display worker threads that own their `Control`, so the read belongs on the control.

### 2. CoreBrightness through objc2, a fresh client per read
The built-in control `dlopen`s CoreBrightness once (like DisplayServices) and looks up `BrightnessSystemClient` with `objc2`'s class lookup. Each read creates a client with `new`, calls `copyPropertyForKey:`, and drops both inside an autorelease pool. A fresh client keeps every object on the thread that made it, so the control stays `Send` without an unsafe claim that the class is thread-safe. `copyPropertyForKey:` follows the Cocoa "copy" rule, so `objc2` takes the retained result and releases it. Any `nil` — missing framework, missing class, missing key, a non-number value — gives `None`.
*Alternatives:* caching one client in the control (rejected for now: it would need `unsafe impl Send` on an object with unknown thread rules; revisit if task 4.1 shows a read is slow); the `defaults` command or CoreBrightness's preferences file (rejected: the file is under `/var/root` and needs root).

### 3. TUI: piggy-back on the brightness re-read
The worker's read job also calls `auto_brightness` and sends it with the result (`Outcome::Read` gains the value). The app stores it on the row, and the card shows `auto-brightness on` in the header line, before the control label, in the theme's badge colour. The built-in is re-read about every second, so the indicator follows System Settings at the same pace with no new timer.

### 4. CLI: one extra field, read alongside brightness
`list` calls `auto_brightness` on the same scoped thread as `read`. `ListEntry` gains `auto_brightness: Option<bool>`, serialised as `true`/`false`/`null`, placed after `brightness`. The text form appends `  auto-brightness on|off` after the id, so the existing columns keep their positions.

### 5. Fake backend
`FakeDisplay` gains `auto_brightness: Option<bool>` (default `None`; the built-in helper can set it), so CLI and TUI tests cover on, off and unknown without hardware.

## Risks / Trade-offs

- [Private API changes in a macOS update] → Every failure path gives "unknown"; brightness features do not depend on it. The hardware check in tasks.md is repeated after macOS updates.
- [The value is per display on some Macs, and the plain key may stop matching the built-in panel] → The probe matched `system_profiler`; if it stops matching, switch to `copyPropertyForKey:andDisplay:`, which the class also offers. No spec change needed.
- [Reading it every second costs an XPC round trip to `corebrightnessd`] → It is one small call per second on the built-in's worker thread only; the UI thread never waits on it.

## Open Questions

- Does `copyPropertyForKey:` stay cheap enough on older Macs? Measure during the hardware task; if it is slow, read it every few seconds instead.
