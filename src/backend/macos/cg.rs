//! CoreGraphics and ColorSync FFI: online displays, built-in flag, UUID, EDID identity.

use core_foundation::base::{CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::string::{CFString, CFStringRef};

pub type DisplayId = u32;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(max: u32, displays: *mut DisplayId, count: *mut u32) -> i32;
    fn CGDisplayIsBuiltin(display: DisplayId) -> u32;
    fn CGDisplayVendorNumber(display: DisplayId) -> u32;
    fn CGDisplayModelNumber(display: DisplayId) -> u32;
    fn CGDisplaySerialNumber(display: DisplayId) -> u32;
}

#[link(name = "ColorSync", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCreateUUIDFromDisplayID(display: DisplayId) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFUUIDCreateString(alloc: CFTypeRef, uuid: CFTypeRef) -> CFStringRef;
    fn CFRelease(cf: CFTypeRef);
}

/// Online displays in CoreGraphics order.
pub fn online_displays() -> Result<Vec<DisplayId>, i32> {
    let mut ids = [0 as DisplayId; 32];
    let mut count = 0u32;
    // SAFETY: the buffer holds `ids.len()` entries and CG writes at most that many.
    let err = unsafe { CGGetOnlineDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    if err != 0 {
        return Err(err);
    }
    Ok(ids[..count as usize].to_vec())
}

pub fn is_builtin(display: DisplayId) -> bool {
    // SAFETY: plain value query; unknown ids return 0.
    unsafe { CGDisplayIsBuiltin(display) != 0 }
}

/// Vendor, model and serial number from the display's EDID.
pub fn edid_identity(display: DisplayId) -> (u32, u32, u32) {
    // SAFETY: plain value queries; unknown ids return 0.
    unsafe {
        (
            CGDisplayVendorNumber(display),
            CGDisplayModelNumber(display),
            CGDisplaySerialNumber(display),
        )
    }
}

/// Uppercase hyphenated UUID for the display, stable across replugs.
pub fn uuid(display: DisplayId) -> Option<String> {
    // SAFETY: Create rule: we own the returned CFUUID and release it below.
    let uuid = unsafe { CGDisplayCreateUUIDFromDisplayID(display) };
    if uuid.is_null() {
        return None;
    }
    // SAFETY: `uuid` is a valid CFUUID; the string follows the Create rule and is
    // wrapped so it is released on drop.
    let s = unsafe {
        let s = CFUUIDCreateString(kCFAllocatorDefault as CFTypeRef, uuid);
        CFRelease(uuid);
        if s.is_null() {
            return None;
        }
        CFString::wrap_under_create_rule(s)
    };
    Some(s.to_string().to_uppercase())
}
