//! Display identity and brightness value types.

use serde::Serialize;

/// How a display's brightness is controlled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The built-in panel, through DisplayServices.
    Builtin,
    /// Any other display, through DDC/CI.
    Ddc,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Builtin => "builtin",
            Kind::Ddc => "ddc",
        }
    }
}

/// A brightness percent, always within 0..=100.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Percent(u8);

impl Percent {
    #[cfg(test)]
    pub const MIN: Percent = Percent(0);
    #[cfg(test)]
    pub const MAX: Percent = Percent(100);

    /// `None` when `value` is outside 0..=100.
    pub fn new(value: i64) -> Option<Percent> {
        (0..=100).contains(&value).then_some(Percent(value as u8))
    }

    /// Clamps any value into 0..=100.
    pub fn clamped(value: i64) -> Percent {
        Percent(value.clamp(0, 100) as u8)
    }

    pub fn get(self) -> u8 {
        self.0
    }

    /// `self + delta`, clamped to 0..=100.
    pub fn offset(self, delta: i64) -> Percent {
        Percent::clamped(i64::from(self.0) + delta)
    }
}

impl std::fmt::Display for Percent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}%", self.0)
    }
}

/// What the user sees of a display: everything except its brightness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayInfo {
    /// Uppercase hyphenated display UUID, stable across replugs.
    pub id: String,
    /// 1-based list index: built-in first, then CoreGraphics order.
    pub index: usize,
    pub name: String,
    pub kind: Kind,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_bounds() {
        assert_eq!(Percent::new(0).map(Percent::get), Some(0));
        assert_eq!(Percent::new(100).map(Percent::get), Some(100));
        assert_eq!(Percent::new(-1), None);
        assert_eq!(Percent::new(101), None);
        assert_eq!(Percent::clamped(150), Percent::MAX);
        assert_eq!(Percent::clamped(-5), Percent::MIN);
    }

    #[test]
    fn percent_offset_clamps() {
        let p = Percent::new(95).unwrap();
        assert_eq!(p.offset(10).get(), 100);
        assert_eq!(p.offset(-100).get(), 0);
        assert_eq!(p.offset(-5).get(), 90);
    }

    #[test]
    fn kind_serialises_lowercase() {
        assert_eq!(
            serde_json::to_string(&Kind::Builtin).unwrap(),
            "\"builtin\""
        );
        assert_eq!(serde_json::to_string(&Kind::Ddc).unwrap(), "\"ddc\"");
        assert_eq!(
            serde_json::to_string(&Percent::new(42).unwrap()).unwrap(),
            "42"
        );
    }
}
