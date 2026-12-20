//! Hardware access behind a trait, so tests never touch real displays.

pub mod ddc;
#[cfg(test)]
pub mod fake;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod matcher;

use std::time::Duration;

use crate::model::{DisplayInfo, Percent};

/// Why a display could not be read or set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendError {
    /// The display answered but will not take the change (or has no control for it).
    Refused(String),
    /// No working channel to the display: unplugged, deaf, or no DDC channel.
    Unreachable(String),
    /// The display answered, but with no valid brightness value.
    Unreadable(String),
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackendError::Refused(m) => write!(f, "refused: {m}"),
            BackendError::Unreachable(m) => write!(f, "unreachable: {m}"),
            BackendError::Unreadable(m) => write!(f, "unreadable: {m}"),
        }
    }
}

/// A display found by discovery, with its own control handle.
pub struct Discovered {
    pub info: DisplayInfo,
    pub control: Box<dyn Control>,
    /// True when this display could not be told apart from another one, so the DDC channel
    /// it got (or did not get) is a guess. Never part of the JSON output.
    pub pairing_guessed: bool,
}

/// One line naming the displays whose DDC pairing is a guess, or `None` when there are none.
/// When the guess comes from a registry walk that was cut short, the line says so instead.
pub fn pairing_note(found: &[Discovered]) -> Option<String> {
    let guessed: Vec<&Discovered> = found.iter().filter(|d| d.pairing_guessed).collect();
    if guessed.is_empty() {
        return None;
    }
    let names: Vec<&str> = guessed.iter().map(|d| d.info.name.as_str()).collect();
    let names = names.join(", ");
    Some(if guessed.iter().any(|d| d.control.pairing_incomplete()) {
        format!(
            "display list changed while reading; DDC pairing of {names} may be wrong, try again"
        )
    } else {
        format!("could not tell {names} apart; DDC pairing is a guess")
    })
}

/// Finds the online displays.
pub trait Backend {
    /// Online displays in index order. Runs on the main thread.
    fn discover(&self) -> Result<Vec<Discovered>, BackendError>;

    /// Ids of the online displays in index order, without opening any control channel.
    /// Cheap enough to poll, so the TUI can notice displays coming and going.
    fn online_ids(&self) -> Result<Vec<String>, BackendError> {
        Ok(self.discover()?.into_iter().map(|d| d.info.id).collect())
    }
}

/// Reads and sets one display's brightness. Owned by one thread at a time.
pub trait Control: Send {
    fn read(&mut self) -> Result<Percent, BackendError>;

    /// Sets the brightness and returns the percent now in effect.
    fn write(&mut self, percent: Percent) -> Result<Percent, BackendError>;

    /// Minimum gap between the end of one write and the start of the next.
    fn write_pacing(&self) -> Duration {
        Duration::ZERO
    }

    /// Whether the OS adjusts this display's brightness by itself (macOS "Automatically
    /// adjust brightness"). Read only. `None`: not supported for this display, or unknown.
    fn auto_brightness(&mut self) -> Option<bool> {
        None
    }

    /// True when discovery paired this display from a registry walk that was cut short,
    /// so its DDC channel (or the lack of one) may be wrong. Never part of the JSON output.
    fn pairing_incomplete(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    /// A control that only reports whether its walk was cut short.
    struct Walked(bool);

    impl Control for Walked {
        fn read(&mut self) -> Result<Percent, BackendError> {
            Err(BackendError::Unreachable(String::new()))
        }

        fn write(&mut self, _: Percent) -> Result<Percent, BackendError> {
            Err(BackendError::Unreachable(String::new()))
        }

        fn pairing_incomplete(&self) -> bool {
            self.0
        }
    }

    fn found(name: &str, guessed: bool, incomplete: bool) -> Discovered {
        Discovered {
            info: DisplayInfo {
                id: name.into(),
                index: 1,
                name: name.into(),
                kind: Kind::Ddc,
            },
            control: Box::new(Walked(incomplete)),
            pairing_guessed: guessed,
        }
    }

    #[test]
    fn pairing_note_names_the_guessed_displays() {
        assert_eq!(pairing_note(&[found("A", false, false)]), None);
        let all = [
            found("A", true, false),
            found("B", false, false),
            found("C", true, false),
        ];
        assert_eq!(
            pairing_note(&all).as_deref(),
            Some("could not tell A, C apart; DDC pairing is a guess")
        );
    }

    #[test]
    fn pairing_note_says_when_the_walk_was_cut_short() {
        let all = [
            found("A", false, true),
            found("B", true, true),
            found("C", true, true),
        ];
        assert_eq!(
            pairing_note(&all).as_deref(),
            Some("display list changed while reading; DDC pairing of B, C may be wrong, try again")
        );
        // A cut-short walk that left no display guessed needs no note.
        assert_eq!(pairing_note(&[found("A", false, true)]), None);
    }
}
