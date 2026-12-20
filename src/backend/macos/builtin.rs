//! Built-in panel brightness via the private DisplayServices framework, and the read-only
//! "Automatically adjust brightness" state via the private CoreBrightness framework.
//!
//! DisplayServices symbols and signatures follow Crisp (`Crisp/Services/BrightnessService.swift`,
//! MIT, Copyright (c) 2026 Didrik Galteland; see THIRD_PARTY_LICENSES). Both frameworks are
//! loaded with dlopen, not linked, so a missing symbol degrades to `Refused` (brightness) or
//! "unknown" (automatic brightness).

use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSNumber, ns_string};

use super::cg::DisplayId;
use crate::backend::{BackendError, Control};
use crate::model::Percent;

type CanChangeFn = unsafe extern "C" fn(DisplayId) -> bool;
type GetFn = unsafe extern "C" fn(DisplayId, *mut f32) -> i32;
type SetFn = unsafe extern "C" fn(DisplayId, f32) -> i32;

struct Symbols {
    can_change: Option<CanChangeFn>,
    get: GetFn,
    set: SetFn,
}

const PATH: &CStr = c"/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices";

fn symbols() -> Option<&'static Symbols> {
    static SYMS: OnceLock<Option<Symbols>> = OnceLock::new();
    SYMS.get_or_init(|| {
        // SAFETY: dlopen/dlsym with valid C strings; the handle is never closed, so
        // the function pointers stay valid for the life of the process. The casts
        // match the C signatures Crisp declares for these symbols.
        unsafe {
            let h = libc::dlopen(PATH.as_ptr(), libc::RTLD_LAZY);
            if h.is_null() {
                return None;
            }
            let sym = |name: &CStr| -> *mut c_void { libc::dlsym(h, name.as_ptr()) };
            let get = sym(c"DisplayServicesGetBrightness");
            let set = sym(c"DisplayServicesSetBrightness");
            if get.is_null() || set.is_null() {
                return None;
            }
            let can = sym(c"DisplayServicesCanChangeBrightness");
            Some(Symbols {
                can_change: (!can.is_null())
                    .then(|| std::mem::transmute::<*mut c_void, CanChangeFn>(can)),
                get: std::mem::transmute::<*mut c_void, GetFn>(get),
                set: std::mem::transmute::<*mut c_void, SetFn>(set),
            })
        }
    })
    .as_ref()
}

const CORE_BRIGHTNESS: &CStr =
    c"/System/Library/PrivateFrameworks/CoreBrightness.framework/CoreBrightness";

/// CoreBrightness's `BrightnessSystemClient` class, once the framework is loaded.
fn brightness_client_class() -> Option<&'static AnyClass> {
    static LOADED: OnceLock<bool> = OnceLock::new();
    let loaded = *LOADED.get_or_init(|| {
        // SAFETY: dlopen with a valid C string; the handle is never closed, so the classes
        // it registers with the Objective-C runtime stay valid for the life of the process.
        !unsafe { libc::dlopen(CORE_BRIGHTNESS.as_ptr(), libc::RTLD_LAZY) }.is_null()
    });
    if !loaded {
        return None;
    }
    AnyClass::get(c"BrightnessSystemClient")
}

/// macOS "Automatically adjust brightness" for the built-in panel, read from
/// `-[BrightnessSystemClient copyPropertyForKey:@"DisplayBrightnessAuto"]`. Read only: macOS
/// ignores `setProperty:forKey:` from processes without Apple's private entitlement.
/// A fresh client per call, so nothing is shared between threads; any failure gives `None`.
pub fn auto_brightness() -> Option<bool> {
    let class = brightness_client_class()?;
    autoreleasepool(|_| {
        // SAFETY: `new` is alloc+init on an NSObject subclass; objc2 returns it retained.
        let client: Option<Retained<AnyObject>> = unsafe { msg_send![class, new] };
        let client = client?;
        // SAFETY: `copyPropertyForKey:` takes an NSString and returns an object or nil. It
        // is in the "copy" method family, so objc2 takes the +1 reference it returns.
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*client, copyPropertyForKey: ns_string!("DisplayBrightnessAuto")] };
        let number = value?.downcast::<NSNumber>().ok()?;
        Some(number.boolValue())
    })
}

/// DisplayServices brightness (0.0–1.0) to percent, rounded.
pub fn level_to_percent(level: f32) -> Percent {
    Percent::clamped((f64::from(level) * 100.0).round() as i64)
}

pub fn percent_to_level(p: Percent) -> f32 {
    f32::from(p.get()) / 100.0
}

pub struct BuiltinControl {
    display: DisplayId,
}

impl BuiltinControl {
    pub fn new(display: DisplayId) -> BuiltinControl {
        BuiltinControl { display }
    }
}

/// The DisplayServices calls BuiltinControl needs. `Symbols` is the real one; tests use a
/// scripted fake so the refuse and read-back rules run without a panel.
trait Services {
    /// Whether macOS allows changing the display; `None` when the symbol is missing.
    fn can_change(&self, display: DisplayId) -> Option<bool>;
    /// Writes the brightness (0.0–1.0) to `level`; returns the DisplayServices status.
    fn get(&self, display: DisplayId, level: &mut f32) -> i32;
    /// Sets the brightness (0.0–1.0); returns the DisplayServices status.
    fn set(&self, display: DisplayId, level: f32) -> i32;
}

impl Services for Symbols {
    fn can_change(&self, display: DisplayId) -> Option<bool> {
        // SAFETY: plain value query on a DisplayServices symbol.
        self.can_change.map(|can| unsafe { can(display) })
    }

    fn get(&self, display: DisplayId, level: &mut f32) -> i32 {
        // SAFETY: `get` comes from DisplayServices and writes one float to `level`.
        unsafe { (self.get)(display, level) }
    }

    fn set(&self, display: DisplayId, level: f32) -> i32 {
        // SAFETY: plain call into DisplayServices with a value in 0.0–1.0.
        unsafe { (self.set)(display, level) }
    }
}

fn read_with(syms: Option<&impl Services>, display: DisplayId) -> Result<Percent, BackendError> {
    let syms =
        syms.ok_or_else(|| BackendError::Unreadable("DisplayServices not available".into()))?;
    let mut level = 0f32;
    let rc = syms.get(display, &mut level);
    if rc != 0 {
        return Err(BackendError::Unreadable(format!(
            "DisplayServicesGetBrightness returned {rc}"
        )));
    }
    Ok(level_to_percent(level))
}

/// Refused when macOS does not allow or rejects the change; otherwise the value read
/// back, or the requested percent when that read fails.
fn write_with(
    syms: Option<&impl Services>,
    display: DisplayId,
    percent: Percent,
) -> Result<Percent, BackendError> {
    let syms = syms.ok_or_else(|| BackendError::Refused("DisplayServices not available".into()))?;
    if syms.can_change(display) == Some(false) {
        return Err(BackendError::Refused(
            "macOS does not allow changing this display".into(),
        ));
    }
    let rc = syms.set(display, percent_to_level(percent));
    if rc != 0 {
        return Err(BackendError::Refused(format!(
            "DisplayServicesSetBrightness returned {rc}"
        )));
    }
    Ok(read_with(Some(syms), display).unwrap_or(percent))
}

impl Control for BuiltinControl {
    fn read(&mut self) -> Result<Percent, BackendError> {
        read_with(symbols(), self.display)
    }

    fn write(&mut self, percent: Percent) -> Result<Percent, BackendError> {
        write_with(symbols(), self.display, percent)
    }

    fn auto_brightness(&mut self) -> Option<bool> {
        auto_brightness()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn level_rounding() {
        assert_eq!(level_to_percent(0.625).get(), 63);
        assert_eq!(level_to_percent(0.0).get(), 0);
        assert_eq!(level_to_percent(1.0).get(), 100);
        assert_eq!(level_to_percent(1.2).get(), 100);
        let p = Percent::new(40).unwrap();
        assert_eq!(level_to_percent(percent_to_level(p)), p);
    }

    /// Scripted DisplayServices: records every set, and answers gets with `level`.
    struct FakeServices {
        can_change: Option<bool>,
        set_rc: i32,
        get_rc: i32,
        /// What a get reads back after a successful set.
        level: Cell<f32>,
        sets: RefCell<Vec<f32>>,
    }

    impl FakeServices {
        fn new() -> FakeServices {
            FakeServices {
                can_change: Some(true),
                set_rc: 0,
                get_rc: 0,
                level: Cell::new(0.5),
                sets: RefCell::new(Vec::new()),
            }
        }
    }

    impl Services for FakeServices {
        fn can_change(&self, _: DisplayId) -> Option<bool> {
            self.can_change
        }

        fn get(&self, _: DisplayId, level: &mut f32) -> i32 {
            *level = self.level.get();
            self.get_rc
        }

        fn set(&self, _: DisplayId, level: f32) -> i32 {
            self.sets.borrow_mut().push(level);
            if self.set_rc == 0 {
                // The panel settles one step above what was asked.
                self.level.set(level + 0.01);
            }
            self.set_rc
        }
    }

    fn pct(n: i64) -> Percent {
        Percent::new(n).unwrap()
    }

    #[test]
    fn write_refused_when_macos_does_not_allow_it() {
        let fake = FakeServices {
            can_change: Some(false),
            ..FakeServices::new()
        };
        let got = write_with(Some(&fake), 1, pct(40));
        assert!(matches!(got, Err(BackendError::Refused(_))), "{got:?}");
        assert!(fake.sets.borrow().is_empty());
    }

    #[test]
    fn write_refused_when_set_fails() {
        let fake = FakeServices {
            set_rc: -1,
            ..FakeServices::new()
        };
        let got = write_with(Some(&fake), 1, pct(40));
        assert!(matches!(got, Err(BackendError::Refused(_))), "{got:?}");
    }

    #[test]
    fn write_refused_without_display_services() {
        let got = write_with(None::<&FakeServices>, 1, pct(40));
        assert!(matches!(got, Err(BackendError::Refused(_))), "{got:?}");
        let got = read_with(None::<&FakeServices>, 1);
        assert!(matches!(got, Err(BackendError::Unreadable(_))), "{got:?}");
    }

    #[test]
    fn write_returns_the_value_read_back() {
        let fake = FakeServices::new();
        assert_eq!(write_with(Some(&fake), 1, pct(40)), Ok(pct(41)));
        assert_eq!(*fake.sets.borrow(), [0.4]);
        // No can-change symbol: the write still goes ahead.
        let fake = FakeServices {
            can_change: None,
            ..FakeServices::new()
        };
        assert_eq!(write_with(Some(&fake), 1, pct(40)), Ok(pct(41)));
    }

    #[test]
    fn write_falls_back_to_requested_percent_when_read_back_fails() {
        let fake = FakeServices {
            get_rc: -1,
            ..FakeServices::new()
        };
        assert_eq!(write_with(Some(&fake), 1, pct(40)), Ok(pct(40)));
        let got = read_with(Some(&fake), 1);
        assert!(matches!(got, Err(BackendError::Unreadable(_))), "{got:?}");
    }
}
