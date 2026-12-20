//! In-memory backend for tests. Never touches real hardware.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{Backend, BackendError, Control, Discovered};
use crate::model::{DisplayInfo, Kind, Percent};

/// Shared, observable state of one fake display.
#[derive(Debug, Default)]
pub struct FakeState {
    /// `None` means reads fail as unreadable.
    pub brightness: Option<u8>,
    /// Every value written, in order.
    pub writes: Vec<u8>,
    /// When each write in `writes` was recorded (after any `write_delay`).
    pub write_times: Vec<Instant>,
    /// What `auto_brightness` reports.
    pub auto_brightness: Option<bool>,
}

#[derive(Clone)]
pub struct FakeDisplay {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub read_error: Option<BackendError>,
    pub write_error: Option<BackendError>,
    pub write_delay: Duration,
    /// What a write settles at instead of the requested percent, like a panel that
    /// quantises its levels. `None`: the requested percent.
    pub settles_at: Option<u8>,
    pub pacing: Duration,
    /// What discovery reports as `pairing_guessed`.
    pub pairing_guessed: bool,
    pub state: Arc<Mutex<FakeState>>,
}

impl FakeDisplay {
    pub fn new(id: &str, name: &str, kind: Kind, brightness: Option<u8>) -> FakeDisplay {
        FakeDisplay {
            id: id.to_owned(),
            name: name.to_owned(),
            kind,
            read_error: None,
            write_error: None,
            write_delay: Duration::ZERO,
            settles_at: None,
            pacing: Duration::ZERO,
            pairing_guessed: false,
            state: Arc::new(Mutex::new(FakeState {
                brightness,
                writes: Vec::new(),
                write_times: Vec::new(),
                auto_brightness: None,
            })),
        }
    }

    pub fn builtin(brightness: u8) -> FakeDisplay {
        FakeDisplay::new(
            "11111111-1111-1111-1111-111111111111",
            "Built-in Display",
            Kind::Builtin,
            Some(brightness),
        )
    }

    pub fn external(brightness: Option<u8>) -> FakeDisplay {
        FakeDisplay::new(
            "22222222-2222-2222-2222-222222222222",
            "External Monitor",
            Kind::Ddc,
            brightness,
        )
    }

    pub fn failing_writes(mut self, err: BackendError) -> FakeDisplay {
        self.write_error = Some(err);
        self
    }

    pub fn failing_reads(mut self, err: BackendError) -> FakeDisplay {
        self.read_error = Some(err);
        self
    }

    /// Makes every write settle at `value` and return it as the percent in effect.
    pub fn settling_at(mut self, value: u8) -> FakeDisplay {
        self.settles_at = Some(value);
        self
    }

    pub fn slow_writes(mut self, delay: Duration) -> FakeDisplay {
        self.write_delay = delay;
        self
    }

    /// Makes `write_pacing` report `gap`, like a DDC monitor that needs rest between writes.
    pub fn paced(mut self, gap: Duration) -> FakeDisplay {
        self.pacing = gap;
        self
    }

    /// Makes discovery report that this display's DDC pairing is a guess.
    pub fn guessed_pairing(mut self) -> FakeDisplay {
        self.pairing_guessed = true;
        self
    }

    /// When each write was recorded, in order.
    pub fn write_times(&self) -> Vec<Instant> {
        self.state.lock().unwrap().write_times.clone()
    }

    /// Sets what `auto_brightness` reports; also usable while a test runs.
    pub fn set_auto_brightness(&self, auto: Option<bool>) {
        self.state.lock().unwrap().auto_brightness = auto;
    }

    pub fn with_auto_brightness(self, auto: Option<bool>) -> FakeDisplay {
        self.set_auto_brightness(auto);
        self
    }

    pub fn writes(&self) -> Vec<u8> {
        self.state.lock().unwrap().writes.clone()
    }

    pub fn brightness(&self) -> Option<u8> {
        self.state.lock().unwrap().brightness
    }
}

/// A scripted set of displays, in index order.
#[derive(Clone, Default)]
pub struct FakeBackend {
    pub displays: Vec<FakeDisplay>,
    /// When set, discovery fails with this error (the display list cannot be read).
    pub discover_error: Option<BackendError>,
}

impl FakeBackend {
    pub fn new(displays: Vec<FakeDisplay>) -> FakeBackend {
        FakeBackend {
            displays,
            discover_error: None,
        }
    }

    /// Makes `discover` and `online_ids` fail with `err`.
    pub fn failing_discover(mut self, err: BackendError) -> FakeBackend {
        self.discover_error = Some(err);
        self
    }
}

impl Backend for FakeBackend {
    fn discover(&self) -> Result<Vec<Discovered>, BackendError> {
        if let Some(e) = &self.discover_error {
            return Err(e.clone());
        }
        Ok(self
            .displays
            .iter()
            .enumerate()
            .map(|(i, d)| Discovered {
                info: DisplayInfo {
                    id: d.id.clone(),
                    index: i + 1,
                    name: d.name.clone(),
                    kind: d.kind,
                },
                control: Box::new(FakeControl(d.clone())) as Box<dyn Control>,
                pairing_guessed: d.pairing_guessed,
            })
            .collect())
    }
}

struct FakeControl(FakeDisplay);

impl Control for FakeControl {
    fn read(&mut self) -> Result<Percent, BackendError> {
        if let Some(e) = &self.0.read_error {
            return Err(e.clone());
        }
        match self.0.state.lock().unwrap().brightness {
            Some(b) => Ok(Percent::clamped(b.into())),
            None => Err(BackendError::Unreadable("no valid reply".into())),
        }
    }

    fn write(&mut self, percent: Percent) -> Result<Percent, BackendError> {
        if !self.0.write_delay.is_zero() {
            thread::sleep(self.0.write_delay);
        }
        let mut st = self.0.state.lock().unwrap();
        st.writes.push(percent.get());
        st.write_times.push(Instant::now());
        if let Some(e) = &self.0.write_error {
            return Err(e.clone());
        }
        let now = self
            .0
            .settles_at
            .map_or(percent, |v| Percent::clamped(v.into()));
        st.brightness = Some(now.get());
        Ok(now)
    }

    fn write_pacing(&self) -> Duration {
        self.0.pacing
    }

    fn auto_brightness(&mut self) -> Option<bool> {
        self.0.state.lock().unwrap().auto_brightness
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_writes_and_scripted_errors() {
        let ok = FakeDisplay::builtin(50);
        let bad = FakeDisplay::external(Some(30))
            .failing_writes(BackendError::Unreachable("gone".into()));
        let backend = FakeBackend::new(vec![ok.clone(), bad.clone()]);
        let mut found = backend.discover().unwrap();
        assert_eq!(found[0].info.index, 1);
        assert_eq!(found[1].info.kind, Kind::Ddc);

        let p = Percent::new(40).unwrap();
        assert_eq!(found[0].control.write(p), Ok(p));
        assert_eq!(ok.writes(), vec![40]);
        assert_eq!(found[0].control.read(), Ok(p));

        assert!(matches!(
            found[1].control.write(p),
            Err(BackendError::Unreachable(_))
        ));
        assert_eq!(bad.writes(), vec![40]);
        assert_eq!(bad.brightness(), Some(30));
    }

    #[test]
    fn auto_brightness_on_off_unknown() {
        let b = FakeDisplay::builtin(50).with_auto_brightness(Some(true));
        let mut found = FakeBackend::new(vec![b.clone(), FakeDisplay::external(Some(30))])
            .discover()
            .unwrap();
        assert_eq!(found[0].control.auto_brightness(), Some(true));
        b.set_auto_brightness(Some(false));
        assert_eq!(found[0].control.auto_brightness(), Some(false));
        assert_eq!(found[1].control.auto_brightness(), None);
    }

    #[test]
    fn unreadable_display() {
        let d = FakeDisplay::external(None);
        let mut found = FakeBackend::new(vec![d]).discover().unwrap();
        assert!(matches!(
            found[0].control.read(),
            Err(BackendError::Unreadable(_))
        ));
    }

    #[test]
    fn write_reports_settled_value() {
        let d = FakeDisplay::builtin(50).settling_at(41);
        let mut found = FakeBackend::new(vec![d.clone()]).discover().unwrap();
        let got = found[0].control.write(Percent::new(40).unwrap());
        assert_eq!(got, Ok(Percent::new(41).unwrap()));
        assert_eq!(d.writes(), vec![40]);
        assert_eq!(d.brightness(), Some(41));
        assert_eq!(found[0].control.read(), Ok(Percent::new(41).unwrap()));
    }

    #[test]
    fn discovery_can_fail() {
        let err = BackendError::Unreachable("display list unavailable".into());
        let backend =
            FakeBackend::new(vec![FakeDisplay::builtin(50)]).failing_discover(err.clone());
        assert!(matches!(backend.discover(), Err(e) if e == err));
        assert_eq!(backend.online_ids(), Err(err));
        assert_eq!(
            FakeBackend::new(vec![FakeDisplay::builtin(50)]).online_ids(),
            Ok(vec![FakeDisplay::builtin(50).id])
        );
    }
}
