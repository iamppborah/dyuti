# Design

## Context

The repo is a fresh `cargo new` (edition 2024, no dependencies) with a Nix flake. `nix build` uses `rustPlatform.buildRustPackage` and runs `cargo test` in its check phase, inside the build sandbox. See proposal.md for the motivation and scope. The specs in `specs/` hold the observable behaviour.

The macOS paths below follow Crisp (`Crisp/Services/DDCService.swift`, `Crisp/Models/DDCServiceMatcher.swift`, `Crisp/Services/BrightnessService.swift`, `docs/ddc-notes.md`, MIT, © 2026 Didrik Galteland). Crisp's own sources are MonitorControl, AppleSiliconDDC and m1ddc. Code ported from Crisp keeps a header comment naming the source file. `THIRD_PARTY_LICENSES` carries Crisp's copyright line and MIT text.

All private API use is on Apple Silicon. Intel Macs are not a target: the Intel IOFramebuffer I2C path is not ported.

## Goals / Non-Goals

**Goals:**
- All hardware access sits behind one trait, so unit tests and `nix build`'s check phase never touch a real display.
- Keep the DDC traffic shape that Crisp measured as safe: doubled sends, 10 ms gaps, a 50 ms reply wait, 11-byte reads, and checksum validation.
- The TUI never blocks on I/O. A slow or deaf monitor costs only its own row.

**Non-Goals:**
- Caching DDC channel pairing or brightness across runs. Each process discovers from scratch.
- Watching for display hot-plug in the TUI. `r` is the only refresh.
- Software (gamma) dimming as a fallback when DDC fails.
- Read quarantine, HDR-mode detection, or the 3-failure latch from Crisp. Those exist for a long-running app; a CLI call or short TUI session does not need them.

## Decisions

### 1. Module layout and the hardware trait

```
src/
  main.rs            clap parse; no args -> tui::run, else cli::run
  model.rs           DisplayInfo { id, index, name, kind }, Kind, Percent (u8 0..=100)
  backend/mod.rs     traits + BackendError
  backend/fake.rs    in-memory backend (tests; scriptable delay/failure)
  backend/macos/     mod.rs (discovery), cg.rs (CoreGraphics/ColorSync FFI),
                     names.rs (NSScreen), builtin.rs (DisplayServices),
                     avservice.rs (IOKit walk + I2C)
  backend/ddc.rs     pure packet encode/decode (all platforms)
  backend/matcher.rs pure channel<->display pairing (all platforms)
  select.rs          pure: resolve "all" / id / index / substring -> Vec<index> or error
  cli.rs, output.rs  list/set, text + serde JSON structs, exit codes
  tui/app.rs         pure state machine: (state, key) -> (state, Vec<WriteRequest>)
  tui/writer.rs      per-display latest-value worker
  tui/ui.rs          ratatui rendering
```

```rust
pub trait Backend {
    /// Online displays in index order, each with its own control handle.
    fn discover(&self) -> Result<Vec<(DisplayInfo, Box<dyn Control>)>, BackendError>;
}
pub trait Control: Send {
    fn read(&mut self) -> Result<Percent, BackendError>;          // Unreadable / Unreachable
    fn write(&mut self, p: Percent) -> Result<(), BackendError>;  // Refused / Unreachable
}
```

Each display owns its own `Control`, so the TUI can move each one into its own writer thread. Display state is not shared, so no locks are needed around FFI handles. The alternative was one backend object keyed by display id. It would need a mutex around IOAVService handles and would make a slow DDC call block the built-in. `cli` and `tui` take `&dyn Backend`. `main` passes the macOS backend; tests pass `FakeBackend`. The `macos` module is `#[cfg(target_os = "macos")]`. The fake and all pure modules compile on any platform.

### 2. Display discovery, id, name

- `CGGetOnlineDisplayList` gives the display list. `CGDisplayIsBuiltin` decides the kind. The built-in is sorted first, and the others keep CoreGraphics order. The index is position + 1.
- id: `CGDisplayCreateUUIDFromDisplayID` (ColorSync), then `CFUUIDCreateString`, then uppercased. `CGDirectDisplayID` is never shown, because it changes across reconnects.
- name: `NSScreen.screens`, matched on `deviceDescription["NSScreenNumber"]`, then `localizedName`. That is the name System Settings shows ("Built-in Display", "External Monitor"). This uses `objc2-app-kit`. NSScreen is main-thread-only, and discovery always runs on the main thread in both the CLI and the TUI. Fallback when no NSScreen matches: `ProductName` from the IORegistry `DisplayAttributes`/`ProductAttributes` seen during the DDC walk, then `Display <index>`.

### 3. Built-in panel: DisplayServices

The library is loaded at runtime with `dlopen("/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices", RTLD_LAZY)`, and symbols are resolved with `dlsym`. It is not linked. A missing symbol on a future macOS then makes the built-in `Refused` instead of failing to launch. The symbols used:

| Symbol | C signature | Use |
| --- | --- | --- |
| `DisplayServicesCanChangeBrightness` | `bool (CGDirectDisplayID)` | checked once at discovery; `false` means every write returns `Refused` |
| `DisplayServicesGetBrightness` | `int32 (CGDirectDisplayID, float *out)` | read: 0 is ok; `out` is in 0.0–1.0; percent = `round(out*100)` |
| `DisplayServicesSetBrightness` | `int32 (CGDirectDisplayID, float)` | write `p/100.0`; non-zero is `Refused` |

The non-linear `Get/SetBrightness` pair is used, not `*LinearBrightness`. It is the value Control Center's slider shows, which is what the spec promises. These calls are IPC to the display daemon and return in milliseconds, so no pacing is needed. After a CLI `set`, the built-in is read back, and the read value is reported. macOS keeps the value across dyuti exits and reboots. macOS auto-brightness, when on, may still move it later; dyuti leaves that setting alone.

### 4. External monitors: DDC/CI over IOAVService

**FFI.** `IOAVServiceCreateWithService(CFAllocatorRef, io_service_t) -> IOAVServiceRef` (a retained `CFTypeRef`), `IOAVServiceReadI2C(svc, u32 chip, u32 offset, *mut u8, u32 len) -> IOReturn`, and `IOAVServiceWriteI2C(svc, u32 chip, u32 dataAddr, *const u8, u32 len) -> IOReturn`. They are exported by IOKit.framework, which is linked anyway, so they are declared in an `extern "C"` block. IOKit registry calls come from `io-kit-sys`, and CF types from `core-foundation`. The `IOAVServiceRef` is wrapped in a type that `CFRelease`s on drop, with `unsafe impl Send`. Each handle is used from exactly one thread at a time (decision 1), and CF retain/release is thread-safe.

**Finding the channel for each display (once per discovery).** On Apple Silicon the DDC channel is a `DCPAVServiceProxy` node. The display's identity (`DisplayAttributes` → `ProductAttributes`) sits in a sibling subtree under the same `dispextN` node, never in an ancestor. The steps:
1. Walk the whole `kIOServicePlane` depth-first: `IORegistryEntryCreateIterator(root, kIOServicePlane, kIORegistryIterateRecursively)`.
2. When an entry has `DisplayAttributes.ProductAttributes`, remember it as the "last identity": `LegacyManufacturerID`, `ProductID`, `SerialNumber` (some monitors give these as negative Int bit-patterns, so parse as i64 and truncate to u32), plus `ProductName` and the entry's registry path as the location.
3. When an entry's class is `DCPAVServiceProxy` and its `Location` property is `"External"` or missing, create an `IOAVService` from it. Pair it with the last identity seen. Nothing is sent over I2C during the walk: probing a dead channel can block for seconds.
4. `backend::matcher::pair(channels, displays)` is a pure function, ported from `DDCServiceMatcher`. Each external monitor's identity comes from `CGDisplayVendorNumber`/`CGDisplayModelNumber`/`CGDisplaySerialNumber`, and its location from `CoreDisplay_DisplayCreateInfoDictionary(id)[kIODisplayLocationKey]` (resolved via dlsym; it is optional). Match order:
   1. same location;
   2. same vendor, product and serial, with serial ≠ 0;
   3. same vendor and product;
   4. leftovers in traversal order.
5. An external monitor with no channel gets a `Control` whose read and write return `Unreachable`.

With one external monitor, rule 1 or 3 decides. The matcher is still ported whole because it is pure and cheap to test.

**Packets** (`ddc.rs`, pure, fully unit-tested). The I2C chip address is `0x37`, and the data address/offset is `0x51`. A request's checksum seed is `0x6E ^ 0x51 = 0x3F`, XORed with each payload byte. (Crisp's comment says `0x50`, but its code computes `0x3F`.) A reply's checksum uses the host address `0x50` as its seed.
- Set VCP: `[0x84, 0x03, 0x10, hi, lo, chk]`.
- Get VCP request: `[0x82, 0x01, 0x10, chk]`.
- Get VCP reply, read 11 bytes: `[0x6E, 0x88, 0x02, result, vcp, type, maxHi, maxLo, curHi, curLo, chk]`. The reply is valid only when all of these hold: byte0 = `0x6E`, byte2 = `0x02`, byte3 = `0x00`, byte4 = `0x10`, `0x50 ^ bytes[0..=9]` = byte10, and max > 0. Anything else counts as garbage: a null frame `6E 80 BE`, stale EDID bytes or an echo.

**Timing** (Crisp's measured shape; m1ddc and MonitorControl use the same):
- *send*: sleep 10 ms, `WriteI2C`, sleep 10 ms, `WriteI2C` again. Some monitors act only on the second copy. If the first copy fails, stop and return the error.
- *read attempt*: send the request, sleep 50 ms, `ReadI2C` 11 bytes, validate. About 75 ms when it works.
- *write attempt*: send the Set VCP. About 25 ms.
- *retries*: up to 3 attempts, 50 ms apart. An attempt that fails after ≥ 3 s means a deaf channel (a dead I2C ack takes about 6 s). It ends the retries at once with `Unreachable`. That bounds a read at about 6–7 s, under the spec's 10 s limit.
- *pacing*: at least 50 ms from the end of one DDC write to the start of the next on the same display.

**Value mapping.** read: `percent = round(cur * 100 / max)`, clamped to 100. write: `raw = round(p * max / 100)`. `max` comes from a successful read. In the TUI it is cached for the session. In the CLI, `set` reads first. If that read gives only garbage (the channel answers), `max` = 100 and the write goes ahead; 100 is the usual VCP 0x10 max (it was 100 on the monitor tested). If the read is deaf, the set fails `Unreachable` without writing. A DDC write is reported with the requested percent. It is not read back: some monitors ack writes but never give a valid read.

### 5. CLI

`clap` (derive) parses arguments. Its parse errors already exit 2, which matches the spec. With `--json`, a parse error must still print the JSON error object, so `--json` is checked in the raw `args` first, and clap's error is mapped by hand. Percent is parsed as an integer, and a value outside 0–100 is `bad_arguments`. `list` reads every display in parallel, using one scoped thread per `Control`. Each read is bounded (decision 4), so a deaf monitor costs about 6 s and never stacks on top of other reads. `set` resolves the targets with `select.rs`, then writes in parallel the same way, and exits 3 if any target failed. JSON goes through `serde` structs in `output.rs`, whose field order and names match the spec; a golden-string test pins them. Text goes to stdout and errors to stderr.

### 6. TUI

- **Thread model.** The main thread runs the event loop: `crossterm::event::poll(50 ms)`, then handle the key, drain the results channel, and draw. Each display has one writer thread that owns its `Control`. The UI talks to it through `Arc<(Mutex<Slot>, Condvar)>`, where `Slot { pending: Option<Percent>, read_requested: bool, shutdown: bool }`. The worker loop:
  1. wait until something is pending;
  2. take `pending` (latest wins), leaving `None`;
  3. call `write`;
  4. send `Done{index, result}` over an `mpsc` channel to the UI;
  5. for DDC, sleep out the 50 ms pacing floor.

  Values set while a write is in progress overwrite `pending`, which gives the spec's "one in flight, then only the latest". Initial reads and `r` reloads go through the same worker (`read_requested`), so a deaf monitor never blocks the event loop. Its row shows `…` until the read result arrives.
- **Pure state machine** (`app.rs`): `App { rows: Vec<Row{info, brightness: Loading|Known(p)|Unknown, error}>, selected, typed: String, all_mode, status }`. `fn on_key(&mut self, key) -> Effect` returns `Effect::{None, Write(Vec<(index, Percent)>), Reload, Quit}`. The step, typed-value, all-mode and clamping rules live here and are tested here, without a terminal.
  - In all mode, a typed value N on a selected row at value v gives a delta of `N - v`. Every Known row gets `clamp(value + delta)`. If the selected row is Unknown, only it is set.
  - The UI changes its own value before the write lands (optimistic). On a failed write it keeps the optimistic value, marks the row with `!` and shows the error.
- **Reload.** Shut down the old workers without waiting for them: drop the slots and set `shutdown`. Run discovery on the main thread (NSScreen). Spawn new workers, each told to read first. Keep the selection by id.
- **Quit.** Set `shutdown` on every slot. A worker exits once its slot has nothing pending, so the last value still goes out. The main thread joins the workers until a deadline 2 s away, then restores the terminal and exits. Workers that have not finished are abandoned, because the process exits anyway. `ratatui::init()`/`ratatui::restore()` (0.30) install a panic hook that restores the terminal.
- **Keys.** crossterm reports `Shift+→` as `Right` with `SHIFT`, and `L`/`H` as `Char('L')`/`Char('H')`, which may carry `SHIFT` as well. Both forms are matched. Only `KeyEventKind::Press` and `Repeat` are handled, so key-release events (kitty protocol) do not count twice.
- **No TTY.** `std::io::IsTerminal` is checked on stdin and stdout before `ratatui::init()`. When either is not a terminal, dyuti prints an error to stderr and exits 2.

### 7. Dependencies and build

`ratatui = "0.30"` (default crossterm backend), `clap` 4 (derive), `serde` + `serde_json`, `libc` (dlopen/dlsym), `core-foundation`, `io-kit-sys`, `objc2`, `objc2-foundation`, `objc2-app-kit` (`NSScreen` feature). The platform crates go under `[target.'cfg(target_os = "macos")'.dependencies]`. `#[link(name = "ColorSync", kind = "framework")]` and `CoreGraphics` are linked through `extern` blocks. Current nixpkgs-unstable Darwin stdenv ships the Apple SDK by default, so the flake needs no extra `buildInputs`. This is verified by `nix build`. The check phase runs `cargo test`, which uses only the fake and the pure modules.

## Risks / Trade-offs

- [Private APIs (DisplayServices, IOAVService, CoreDisplay) can change in a macOS update] → Every private symbol except IOAVService is resolved with dlsym, and a missing one degrades to `Refused`. IOAVService is linked from IOKit: if it disappears, the binary fails to load. That is accepted, since Crisp, MonitorControl and m1ddc all depend on it too.
- [The monitor tested supports HDR; Crisp found DisplayHDR monitors in HDR mode silently drop DDC brightness writes while still acking them] → Not detected. dyuti reports success. Documented in the README: with macOS HDR on for the external monitor, use the monitor's own controls. Checked by hand in task 8.
- [Doubled Set VCP writes can wedge some monitors' DDC (Alienware, per Crisp's notes); holding a key sends many writes] → Latest-value coalescing plus the 50 ms floor caps the rate at about 13 writes/s. Recovery steps (open the OSD menu, replug, power-cycle) go in the README.
- [A deaf DDC channel holds the DCP I2C engine for about 6 s per attempt, and can stall WindowServer display reconfiguration] → One attempt over 3 s ends the retries. dyuti never toggles displays, so it cannot cause the reconfigure-behind-I2C freeze, though it can make one happen to land later.
- [Identical twin monitors may get crossed channels] → Location matching first. Not relevant with a single external monitor; the traversal-order fallback is ported unchanged.
- [NSScreen may give a stale list in a process with no AppKit run loop after a hot-plug, before `r`] → Names fall back to the IORegistry `ProductName`. The list itself always comes from CoreGraphics. Checked by hand: plug in the external monitor with the TUI open, then press `r`.
- [Optimistic UI values can drift from the hardware when a write silently fails] → `r` re-reads everything. Errors are shown per row.
- [`unsafe` FFI] → Confined to `backend/macos/*`, each block with a `// SAFETY:` note. Pure logic (packets, matcher, selection, app state) stays safe Rust and is unit-tested.

## Migration Plan

Not applicable: this is a new tool, and the user switches from Crisp by hand. There is nothing to roll back beyond not using dyuti. Brightness stays where it was last set.
