//! One worker thread per display. At most one write is in flight; values asked for
//! meanwhile overwrite each other, so only the latest goes out next.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::backend::Control;
use crate::model::Percent;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A read finished: the brightness, and the OS automatic-brightness state read with it.
    Read {
        result: Result<Percent, String>,
        auto: Option<bool>,
    },
    /// A write finished: the value it was for, the id it was asked for with, and its result.
    Wrote {
        requested: Percent,
        id: u64,
        result: Result<Percent, String>,
    },
}

/// A result from a worker, tagged so stale results (from before a reload) can be dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub generation: u64,
    pub row: usize,
    pub outcome: Outcome,
}

#[derive(Default)]
struct Slot {
    /// The value to write next and its write id.
    pending: Option<(Percent, u64)>,
    read_requested: bool,
    shutdown: bool,
}

type Shared = Arc<(Mutex<Slot>, Condvar)>;

/// Set once a worker's thread has ended, so a newer worker that may share its channel can wait
/// for it.
#[derive(Clone, Default)]
pub struct Done(Arc<AtomicBool>);

impl Done {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    fn set(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Sets `Done` when the worker's thread ends, even by a panic.
struct SetOnDrop(Done);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.set();
    }
}

/// How often a worker waiting for older workers checks whether they have ended.
const AFTER_POLL: Duration = Duration::from_millis(10);

pub struct Writer {
    shared: Shared,
    handle: JoinHandle<()>,
    done: Done,
    /// The older workers this one waits for before it touches the display.
    after: Vec<Done>,
}

impl Writer {
    /// Starts the worker. It touches the display only once every worker in `after` has
    /// ended (older workers that may share its channel still finishing a write: the same display, or any DDC display while the pairing is a guess), so their traffic
    /// never overlaps; values and reads asked for meanwhile wait. With `read_first`, it then
    /// reads the brightness before anything else, even a value already asked for.
    pub fn spawn(
        row: usize,
        generation: u64,
        control: Box<dyn Control>,
        tx: Sender<Event>,
        read_first: bool,
        after: &[Done],
    ) -> Writer {
        let shared: Shared = Arc::new((Mutex::new(Slot::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        let done = Done::default();
        let guard = SetOnDrop(done.clone());
        let after = after.to_vec();
        let waits_for = after.clone();
        let handle = thread::spawn(move || {
            let _guard = guard;
            work(&worker, control, &tx, row, generation, read_first, &after);
        });
        Writer {
            shared,
            handle,
            done,
            after: waits_for,
        }
    }

    /// The signal set once this worker's thread has ended.
    pub fn done(&self) -> Done {
        self.done.clone()
    }

    fn update(&self, f: impl FnOnce(&mut Slot)) {
        let (lock, cv) = &*self.shared;
        f(&mut lock.lock().unwrap_or_else(|e| e.into_inner()));
        cv.notify_one();
    }

    /// Queues `p` with its write id, replacing any value not yet sent. The id comes back
    /// with the result, so a result can be told apart from that of an older write of the
    /// same value.
    pub fn set(&self, p: Percent, id: u64) {
        self.update(|s| s.pending = Some((p, id)));
    }

    /// Asks for a fresh read once nothing is pending, to follow changes made outside dyuti.
    pub fn request_read(&self) {
        self.update(|s| s.read_requested = true);
    }

    /// Asks the worker to send what is pending, then exit.
    pub fn shutdown(&self) {
        self.update(|s| s.shutdown = true);
    }

    pub fn is_finished(&self) -> bool {
        self.handle.is_finished()
    }

    /// Whether this worker has a value to send but is still waiting for an older worker
    /// for its display to end, so it has not touched the display yet. Waiting for it would
    /// mean waiting for that older worker's write too.
    pub fn is_held(&self) -> bool {
        let (lock, _) = &*self.shared;
        let pending = lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .is_some();
        pending && !self.after.iter().all(Done::is_set)
    }
}

enum Job {
    Write(Percent, u64),
    Read,
    Exit,
}

fn read(control: &mut dyn Control) -> Outcome {
    Outcome::Read {
        result: control.read().map_err(|e| e.to_string()),
        auto: control.auto_brightness(),
    }
}

fn work(
    shared: &Shared,
    mut control: Box<dyn Control>,
    tx: &Sender<Event>,
    row: usize,
    generation: u64,
    read_first: bool,
    after: &[Done],
) {
    let (lock, cv) = &**shared;
    // Older workers that may share this channel first finish what they have. Shut down meanwhile with
    // nothing to send, this one has nothing left to do.
    while !after.iter().all(Done::is_set) {
        let s = lock.lock().unwrap_or_else(|e| e.into_inner());
        if s.shutdown && s.pending.is_none() {
            return;
        }
        drop(
            cv.wait_timeout(s, AFTER_POLL)
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
    // The first read goes before a value already asked for, so it sees the display's own
    // value. Skipped when already shut down: only the pending value still matters then.
    let shut = lock.lock().unwrap_or_else(|e| e.into_inner()).shutdown;
    if read_first && !shut {
        let outcome = read(control.as_mut());
        let _ = tx.send(Event {
            generation,
            row,
            outcome,
        });
    }
    loop {
        let job = {
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some((p, id)) = s.pending.take() {
                    break Job::Write(p, id);
                }
                if s.shutdown {
                    break Job::Exit;
                }
                if s.read_requested {
                    s.read_requested = false;
                    break Job::Read;
                }
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        let outcome = match job {
            Job::Exit => return,
            Job::Read => read(control.as_mut()),
            Job::Write(p, id) => {
                let r = control.write(p).map_err(|e| e.to_string());
                let pacing = control.write_pacing();
                let _ = tx.send(Event {
                    generation,
                    row,
                    outcome: Outcome::Wrote {
                        requested: p,
                        id,
                        result: r,
                    },
                });
                if !pacing.is_zero() {
                    thread::sleep(pacing);
                }
                continue;
            }
        };
        let _ = tx.send(Event {
            generation,
            row,
            outcome,
        });
    }
}

/// Test helper: a control that reports when a write starts and holds it until released,
/// so tests can wait on events instead of guessing with sleeps.
#[cfg(test)]
pub(crate) mod gate {
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::Duration;

    use crate::backend::{BackendError, Control};
    use crate::model::Percent;

    pub(crate) struct Gated {
        inner: Box<dyn Control>,
        started: Sender<u8>,
        release: Receiver<()>,
    }

    /// Wraps `inner`. Each write sends its value on the returned receiver as it starts,
    /// then waits for one `()` on the returned sender. Dropping the sender releases every
    /// write from then on.
    pub(crate) fn gated(inner: Box<dyn Control>) -> (Box<dyn Control>, Receiver<u8>, Sender<()>) {
        let (started, started_rx) = mpsc::channel();
        let (release_tx, release) = mpsc::channel();
        let c = Gated {
            inner,
            started,
            release,
        };
        (Box::new(c), started_rx, release_tx)
    }

    impl Control for Gated {
        fn read(&mut self) -> Result<Percent, BackendError> {
            self.inner.read()
        }

        fn write(&mut self, percent: Percent) -> Result<Percent, BackendError> {
            let _ = self.started.send(percent.get());
            // An error means the test dropped the sender: let this write through.
            let _ = self.release.recv();
            self.inner.write(percent)
        }

        fn write_pacing(&self) -> Duration {
            self.inner.write_pacing()
        }

        fn auto_brightness(&mut self) -> Option<bool> {
            self.inner.auto_brightness()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::fake::{FakeBackend, FakeDisplay};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn p(v: u8) -> Percent {
        Percent::new(v.into()).unwrap()
    }

    fn control(d: &FakeDisplay) -> Box<dyn Control> {
        FakeBackend::new(vec![d.clone()])
            .discover()
            .unwrap()
            .remove(0)
            .control
    }

    fn wait_until(deadline: Duration, f: impl Fn() -> bool) -> bool {
        let end = Instant::now() + deadline;
        while Instant::now() < end {
            if f() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        f()
    }

    #[test]
    fn reads_first() {
        let d = FakeDisplay::external(Some(30)).with_auto_brightness(Some(false));
        let (tx, rx) = mpsc::channel();
        let w = Writer::spawn(1, 7, control(&d), tx, true, &[]);
        let ev = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(
            ev,
            Event {
                generation: 7,
                row: 1,
                outcome: Outcome::Read {
                    result: Ok(p(30)),
                    auto: Some(false)
                }
            }
        );
        // A requested re-read carries the automatic-brightness state as it is now.
        d.set_auto_brightness(Some(true));
        w.request_read();
        let ev = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(matches!(
            ev.outcome,
            Outcome::Read {
                auto: Some(true),
                ..
            }
        ));
        w.shutdown();
    }

    /// A worker started after an older one that may share its channel waits for it: nothing goes
    /// to the display while the old write runs. Then the first read goes out before a value
    /// asked for right after the start, so it sees the display's own value.
    #[test]
    fn waits_for_older_workers_then_reads_before_a_queued_write() {
        let d = FakeDisplay::external(Some(30));
        let (c, started, release) = gate::gated(control(&d));
        let (old_tx, _old_rx) = mpsc::channel();
        let old = Writer::spawn(0, 0, c, old_tx, false, &[]);
        old.set(p(50), 1);
        // The old worker is held inside its write of 50.
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        let (tx, rx) = mpsc::channel();
        let w = Writer::spawn(0, 1, control(&d), tx, true, &[old.done()]);
        w.set(p(70), 2);
        // Neither the first read nor 70 goes out while the old write runs.
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        assert!(d.writes().is_empty());
        assert!(!old.done().is_set());
        old.shutdown();
        drop(release);
        let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            ev.outcome,
            Outcome::Read {
                result: Ok(p(50)),
                auto: None
            }
        );
        assert_eq!(wrote(&rx), Some(70));
        assert!(old.done().is_set());
        assert_eq!(d.writes(), vec![50, 70]);
        w.shutdown();
        assert!(wait_until(Duration::from_secs(5), || w.is_finished()));
    }

    /// A worker still waiting for an older one, with nothing to send, ends at once when shut
    /// down, so it does not hold up a later reload behind the old stuck write.
    #[test]
    fn a_waiting_worker_with_nothing_to_send_ends_at_once() {
        let d = FakeDisplay::external(Some(30));
        let (c, started, release) = gate::gated(control(&d));
        let (tx, rx) = mpsc::channel();
        let old = Writer::spawn(0, 0, c, tx.clone(), false, &[]);
        old.set(p(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        let w = Writer::spawn(0, 1, control(&d), tx, true, &[old.done()]);
        w.shutdown();
        assert!(wait_until(Duration::from_secs(1), || w.is_finished()));
        assert!(w.done().is_set());
        // It never touched the display.
        assert!(rx.try_recv().is_err());
        drop(release);
        old.shutdown();
        assert!(wait_until(Duration::from_secs(5), || old.is_finished()));
        assert_eq!(d.writes(), vec![50]);
    }

    /// A worker is held only while it has a value to send and an older worker still runs.
    #[test]
    fn held_while_a_value_waits_for_an_older_worker() {
        let d = FakeDisplay::external(Some(30));
        let (c, started, release) = gate::gated(control(&d));
        let (tx, _rx) = mpsc::channel();
        let old = Writer::spawn(0, 0, c, tx.clone(), false, &[]);
        old.set(p(50), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(50));
        let w = Writer::spawn(0, 1, control(&d), tx, true, &[old.done()]);
        assert!(!w.is_held(), "nothing to send");
        w.set(p(40), 2);
        assert!(w.is_held());
        assert!(!old.is_held(), "the old one waits for nothing");
        drop(release);
        old.shutdown();
        assert!(wait_until(Duration::from_secs(5), || old.is_finished()));
        assert!(wait_until(Duration::from_secs(5), || !w.is_held()));
        w.shutdown();
        assert!(wait_until(Duration::from_secs(5), || w.is_finished()));
        assert_eq!(d.writes(), vec![50, 40]);
    }

    #[test]
    fn held_key_sends_first_then_latest() {
        let d = FakeDisplay::external(Some(30));
        let (c, started, release) = gate::gated(control(&d));
        let (tx, _rx) = mpsc::channel();
        let w = Writer::spawn(0, 0, c, tx, false, &[]);
        w.set(p(1), 1);
        // The worker has taken 1 and is held inside its write.
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(1));
        for v in 2..=31 {
            w.set(p(v), u64::from(v));
        }
        drop(release);
        w.shutdown();
        assert!(wait_until(Duration::from_secs(5), || w.is_finished()));
        assert_eq!(d.writes(), vec![1, 31]);
        assert_eq!(started.try_iter().collect::<Vec<_>>(), vec![31]);
    }

    #[test]
    fn slow_display_does_not_block_another() {
        let ext = FakeDisplay::external(Some(30));
        let (c, started, release) = gate::gated(control(&ext));
        let builtin = FakeDisplay::builtin(50);
        let (tx, _rx) = mpsc::channel();
        let wl = Writer::spawn(1, 0, c, tx.clone(), false, &[]);
        let wb = Writer::spawn(0, 0, control(&builtin), tx, false, &[]);
        wl.set(p(10), 10);
        // The external write is in progress and stays so until released.
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(10));
        wb.set(p(60), 60);
        assert!(wait_until(Duration::from_secs(5), || builtin.writes() == vec![60]));
        assert!(ext.writes().is_empty(), "external write must still be held");
        drop(release);
        wl.shutdown();
        wb.shutdown();
        assert!(wait_until(Duration::from_secs(5), || wl.is_finished()));
        assert_eq!(ext.writes(), vec![10]);
    }

    fn wrote(rx: &mpsc::Receiver<Event>) -> Option<u8> {
        match rx.recv_timeout(Duration::from_secs(5)).ok()?.outcome {
            Outcome::Wrote { requested, .. } => Some(requested.get()),
            Outcome::Read { .. } => None,
        }
    }

    /// Each result carries the id its value was asked for with, so two writes of the same
    /// value (A-B-A) can be told apart.
    #[test]
    fn write_result_carries_its_id() {
        let d = FakeDisplay::external(Some(30));
        let (c, started, release) = gate::gated(control(&d));
        let (tx, rx) = mpsc::channel();
        let w = Writer::spawn(0, 0, c, tx, false, &[]);
        w.set(p(61), 1);
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(61));
        // 62 is replaced by 61 again before it goes out.
        w.set(p(62), 2);
        w.set(p(61), 3);
        drop(release);
        let ids: Vec<_> = (0..2)
            .map(
                |_| match rx.recv_timeout(Duration::from_secs(5)).unwrap().outcome {
                    Outcome::Wrote { requested, id, .. } => (requested.get(), id),
                    Outcome::Read { .. } => panic!("no read was asked for"),
                },
            )
            .collect();
        assert_eq!(ids, vec![(61, 1), (61, 3)]);
        w.shutdown();
        assert!(wait_until(Duration::from_secs(5), || w.is_finished()));
        assert_eq!(d.writes(), vec![61, 61]);
    }

    #[test]
    fn pacing_gap_is_kept_and_the_latest_value_goes_after_it() {
        let gap = Duration::from_millis(150);
        let d = FakeDisplay::external(Some(30)).paced(gap);
        let (c, started, release) = gate::gated(control(&d));
        let (tx, rx) = mpsc::channel();
        let w = Writer::spawn(0, 0, c, tx, false, &[]);
        w.set(p(1), 1);
        // 1 is held inside its write, so 2..=9 all queue up behind it.
        assert_eq!(started.recv_timeout(Duration::from_secs(5)), Ok(1));
        for v in 2..=9 {
            w.set(p(v), u64::from(v));
        }
        // Quitting before the gap still sends the latest value once the gap is over.
        w.shutdown();
        drop(release);
        assert_eq!(wrote(&rx), Some(1));
        assert_eq!(wrote(&rx), Some(9));
        assert!(wait_until(Duration::from_secs(5), || w.is_finished()));
        assert_eq!(d.writes(), vec![1, 9]);
        let t = d.write_times();
        assert!(
            t[1].duration_since(t[0]) >= gap,
            "gap was {:?}",
            t[1] - t[0]
        );
    }

    #[test]
    fn write_result_is_sent_before_the_pacing_gap() {
        // A gap far longer than the receive timeout: the result must not wait for it.
        let d = FakeDisplay::external(Some(30)).paced(Duration::from_secs(600));
        let (tx, rx) = mpsc::channel();
        let w = Writer::spawn(0, 0, control(&d), tx, false, &[]);
        w.set(p(42), 42);
        assert_eq!(wrote(&rx), Some(42));
        // Nothing else goes out while the gap lasts. The worker thread is left resting; it
        // ends with the test process.
        w.set(p(43), 43);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(d.writes(), vec![42]);
    }

    #[test]
    fn shutdown_flushes_latest_value() {
        let d = FakeDisplay::external(Some(30)).slow_writes(Duration::from_millis(100));
        let (tx, _rx) = mpsc::channel();
        let w = Writer::spawn(0, 0, control(&d), tx, true, &[]);
        w.set(p(40), 40);
        w.set(p(72), 72);
        w.shutdown();
        assert!(wait_until(Duration::from_secs(2), || w.is_finished()));
        assert_eq!(d.writes().last(), Some(&72));
    }
}
