//! Display names as System Settings shows them (`NSScreen.localizedName`).

use std::collections::HashMap;

use objc2::MainThreadMarker;
use objc2_app_kit::NSScreen;
use objc2_foundation::{NSNumber, ns_string};

use super::cg::DisplayId;

/// `localizedName` of each screen, keyed by CoreGraphics display id.
/// Empty when not called on the main thread.
pub fn screen_names() -> HashMap<DisplayId, String> {
    let mut names = HashMap::new();
    let Some(mtm) = MainThreadMarker::new() else {
        return names;
    };
    for screen in NSScreen::screens(mtm).iter() {
        let desc = screen.deviceDescription();
        let Some(number) = desc.objectForKey(ns_string!("NSScreenNumber")) else {
            continue;
        };
        let Ok(number) = number.downcast::<NSNumber>() else {
            continue;
        };
        names.insert(
            number.unsignedIntValue(),
            screen.localizedName().to_string(),
        );
    }
    names
}
