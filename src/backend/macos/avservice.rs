//! DDC/CI over IOAVService on Apple Silicon: channel discovery and I2C transfers.
//!
//! Registry walk, message shape and timing are ported from Crisp
//! (`Crisp/Services/DDCService.swift` and `docs/ddc-notes.md`, MIT,
//! Copyright (c) 2026 Didrik Galteland; see THIRD_PARTY_LICENSES).

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use core_foundation::base::{CFType, CFTypeRef, TCFType, kCFAllocatorDefault};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use io_kit_sys::types::{io_iterator_t, io_object_t, io_registry_entry_t};
use io_kit_sys::{
    IOIteratorIsValid, IOIteratorNext, IOIteratorReset, IOObjectGetClass, IOObjectRelease,
    IORegistryEntryCreateCFProperty, IORegistryEntryCreateIterator, IORegistryEntryGetPath,
    IORegistryGetRootEntry, kIORegistryIterateRecursively,
};

use super::cg::DisplayId;
use crate::backend::ddc::{self, REPLY_LEN, VCP_BRIGHTNESS, VcpValue};
use crate::backend::matcher::Identity;
use crate::backend::{BackendError, Control};
use crate::model::Percent;

type IOReturn = i32;
const IO_RETURN_SUCCESS: IOReturn = 0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOAVServiceCreateWithService(allocator: CFTypeRef, service: io_object_t) -> CFTypeRef;
    fn IOAVServiceReadI2C(
        service: CFTypeRef,
        chip: u32,
        offset: u32,
        out: *mut u8,
        len: u32,
    ) -> IOReturn;
    fn IOAVServiceWriteI2C(
        service: CFTypeRef,
        chip: u32,
        data_address: u32,
        input: *mut u8,
        len: u32,
    ) -> IOReturn;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
}

/// Gap before each copy of a message.
const COPY_GAP: Duration = Duration::from_millis(10);
/// Wait between a Get VCP request and reading the reply.
const REPLY_WAIT: Duration = Duration::from_millis(50);
/// Wait between attempts.
const RETRY_GAP: Duration = Duration::from_millis(50);
const ATTEMPTS: usize = 3;
/// A failed attempt this slow means the channel gives no ack at all.
const DEAF_AFTER: Duration = Duration::from_secs(3);
/// Minimum gap between DDC writes to one display.
pub const WRITE_PACING: Duration = Duration::from_millis(50);
/// VCP max used when the monitor answers but gives no valid read.
const FALLBACK_MAX: u16 = 100;

/// An owned IOAVService (a CFType); released on drop.
pub struct AvService(CFTypeRef);

// SAFETY: CF retain/release is thread-safe, and each AvService is owned and used by
// exactly one thread at a time (it moves with its Control). A reload may briefly hold two
// AvService objects for one bus (a retired worker's and a new one's), but the TUI starts
// the new worker's I2C traffic only after every retired worker that may share its bus has
// ended, so the two never send on one bus at once. That gating is by display id, or, when
// the old or the new DDC pairing is a guess, by any retired DDC worker, as a guessed
// pairing can give one display's channel to another (Tag::may_share in the TUI).
unsafe impl Send for AvService {}

impl Drop for AvService {
    fn drop(&mut self) {
        // SAFETY: we own one reference from IOAVServiceCreateWithService.
        unsafe { CFRelease(self.0) }
    }
}

/// A DDC channel found in the registry, with the display identity seen just before it.
/// Generic over the service so discovery can be assembled from plain data in tests.
pub struct Channel<S = AvService> {
    pub service: S,
    pub identity: Option<Identity>,
    pub product_name: Option<String>,
}

fn class_name(entry: io_registry_entry_t) -> Option<String> {
    let mut buf = [0 as c_char; 128];
    // SAFETY: io_name_t is 128 bytes; IOKit NUL-terminates it.
    let rc = unsafe { IOObjectGetClass(entry, buf.as_mut_ptr()) };
    // SAFETY: NUL-terminated by IOKit on success.
    (rc == 0).then(|| {
        unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    })
}

fn registry_path(entry: io_registry_entry_t) -> Option<String> {
    let mut buf = [0 as c_char; 512];
    // SAFETY: io_string_t is 512 bytes; IOKit NUL-terminates it.
    let rc = unsafe { IORegistryEntryGetPath(entry, c"IOService".as_ptr(), buf.as_mut_ptr()) };
    // SAFETY: NUL-terminated by IOKit on success.
    (rc == 0).then(|| {
        unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    })
}

fn property(entry: io_registry_entry_t, key: &str) -> Option<CFType> {
    let key = CFString::new(key);
    // SAFETY: valid entry and key; the result follows the Create rule.
    let raw = unsafe {
        IORegistryEntryCreateCFProperty(entry, key.as_concrete_TypeRef(), kCFAllocatorDefault, 0)
    };
    // SAFETY: non-null result is an owned CF object.
    (!raw.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(raw) })
}

fn dict_get(dict: &CFDictionary<CFType, CFType>, key: &str) -> Option<CFType> {
    dict.find(CFString::new(key).as_CFType()).map(|v| v.clone())
}

fn as_dict(v: &CFType) -> Option<CFDictionary<CFType, CFType>> {
    if !v.instance_of::<CFDictionary>() {
        return None;
    }
    // SAFETY: type checked above; get rule, so retain.
    Some(unsafe { CFDictionary::wrap_under_get_rule(v.as_CFTypeRef() as CFDictionaryRef) })
}

/// Some monitors report ids as negative Int bit patterns: keep the low 32 bits.
fn as_u32(v: Option<CFType>) -> Option<u32> {
    v?.downcast::<CFNumber>()?.to_i64().map(|n| n as u32)
}

/// `(identity, product name)` from an entry's `DisplayAttributes.ProductAttributes`.
fn entry_identity(entry: io_registry_entry_t) -> Option<(Identity, Option<String>)> {
    let attrs = as_dict(&property(entry, "DisplayAttributes")?)?;
    let product = as_dict(&dict_get(&attrs, "ProductAttributes")?)?;
    let identity = Identity {
        vendor: as_u32(dict_get(&product, "LegacyManufacturerID"))?,
        product: as_u32(dict_get(&product, "ProductID"))?,
        serial: as_u32(dict_get(&product, "SerialNumber")).unwrap_or(0),
        location: registry_path(entry),
    };
    let name = dict_get(&product, "ProductName")
        .and_then(|v| v.downcast::<CFString>())
        .map(|s| s.to_string());
    Some((identity, name))
}

/// Times the registry walk restarts when a registry change invalidates the iterator.
const WALK_TRIES: usize = 3;

/// A registry iterator, so the restart rule can be tested without IOKit.
trait RegistryIter {
    type Entry;
    fn next(&mut self) -> Option<Self::Entry>;
    /// False when the registry changed during the walk, so `next` may have ended early.
    fn is_valid(&self) -> bool;
    fn reset(&mut self);
}

/// Runs `visit` over every entry into a fresh `init()`. If the registry changed during the
/// walk, the iterator is reset and the walk starts over, at most `WALK_TRIES` times in all;
/// after that the last walk's result is kept, even if it may be incomplete. Also returns
/// whether the kept walk was complete, so a cut-short one is never passed off as whole.
fn walk_entries<I: RegistryIter, A>(
    iter: &mut I,
    init: impl Fn() -> A,
    mut visit: impl FnMut(&mut A, I::Entry),
) -> (A, bool) {
    let mut tries = 0;
    loop {
        let mut acc = init();
        while let Some(entry) = iter.next() {
            visit(&mut acc, entry);
        }
        tries += 1;
        let complete = iter.is_valid();
        if complete || tries >= WALK_TRIES {
            return (acc, complete);
        }
        iter.reset();
    }
}

/// A registry entry owned by the walk; released on drop.
struct Entry(io_registry_entry_t);

impl Drop for Entry {
    fn drop(&mut self) {
        // SAFETY: we own the reference IOIteratorNext returned.
        unsafe { IOObjectRelease(self.0) };
    }
}

/// An owned IOKit iterator; released on drop.
struct IoIter(io_iterator_t);

impl Drop for IoIter {
    fn drop(&mut self) {
        // SAFETY: we own the iterator IORegistryEntryCreateIterator returned.
        unsafe { IOObjectRelease(self.0) };
    }
}

impl RegistryIter for IoIter {
    type Entry = Entry;

    fn next(&mut self) -> Option<Entry> {
        // SAFETY: valid iterator; a non-zero result is an owned entry.
        let entry = unsafe { IOIteratorNext(self.0) };
        (entry != 0).then_some(Entry(entry))
    }

    fn is_valid(&self) -> bool {
        // SAFETY: valid iterator.
        unsafe { IOIteratorIsValid(self.0) != 0 }
    }

    fn reset(&mut self) {
        // SAFETY: valid iterator.
        unsafe { IOIteratorReset(self.0) }
    }
}

/// Walks the whole IOService plane depth-first. Each `DCPAVServiceProxy` whose
/// `Location` is `External` (or missing) becomes a channel, paired with the most
/// recent display identity seen. Sends nothing over I2C. A registry change during the
/// walk (a monitor being plugged in) restarts it, so no channel is silently dropped.
/// The flag is false when the registry still changed during the last pass, so the
/// channel list may be missing some.
pub fn walk() -> (Vec<Channel>, bool) {
    let mut raw: io_iterator_t = 0;
    // SAFETY: registry iteration with owned objects released after use.
    let rc = unsafe {
        let root = IORegistryGetRootEntry(0);
        let rc = IORegistryEntryCreateIterator(
            root,
            c"IOService".as_ptr(),
            kIORegistryIterateRecursively,
            &mut raw,
        );
        IOObjectRelease(root);
        rc
    };
    if rc != 0 {
        return (Vec::new(), true);
    }
    let mut iter = IoIter(raw);
    type State = (Vec<Channel>, Option<(Identity, Option<String>)>);
    let ((channels, _), complete) = walk_entries(
        &mut iter,
        || -> State { (Vec::new(), None) },
        |(channels, last), owned| {
            // `owned` releases the entry when this call returns.
            let entry = owned.0;
            if let Some(found) = entry_identity(entry) {
                *last = Some(found);
            }
            if class_name(entry).as_deref() == Some("DCPAVServiceProxy") {
                let location = property(entry, "Location")
                    .and_then(|v| v.downcast::<CFString>())
                    .map(|s| s.to_string());
                if location.as_deref().is_none_or(|l| l == "External") {
                    // SAFETY: valid entry; the result follows the Create rule.
                    let svc = unsafe {
                        IOAVServiceCreateWithService(kCFAllocatorDefault as CFTypeRef, entry)
                    };
                    if !svc.is_null() {
                        channels.push(Channel {
                            service: AvService(svc),
                            identity: last.as_ref().map(|(i, _)| i.clone()),
                            product_name: last.as_ref().and_then(|(_, n)| n.clone()),
                        });
                    }
                }
            }
        },
    );
    (channels, complete)
}

type CoreDisplayInfoFn = unsafe extern "C" fn(DisplayId) -> CFDictionaryRef;

/// The display's framebuffer registry path from CoreDisplay, when available.
pub fn display_location(display: DisplayId) -> Option<String> {
    static FN: OnceLock<Option<CoreDisplayInfoFn>> = OnceLock::new();
    let f = *FN.get_or_init(|| {
        // SAFETY: dlopen/dlsym with valid C strings; never closed. Signature per Crisp.
        unsafe {
            let h = libc::dlopen(
                c"/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay".as_ptr(),
                libc::RTLD_LAZY,
            );
            if h.is_null() {
                return None;
            }
            let s: *mut c_void =
                libc::dlsym(h, c"CoreDisplay_DisplayCreateInfoDictionary".as_ptr());
            (!s.is_null()).then(|| std::mem::transmute::<*mut c_void, CoreDisplayInfoFn>(s))
        }
    });
    let f = f?;
    // SAFETY: Create rule: wrapped and released on drop.
    let raw = unsafe { f(display) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: non-null owned dictionary.
    let dict: CFDictionary<CFType, CFType> = unsafe { CFDictionary::wrap_under_create_rule(raw) };
    dict_get(&dict, "IODisplayLocation")
        .and_then(|v| v.downcast::<CFString>())
        .map(|s| s.to_string())
}

/// How a read of VCP 0x10 failed.
#[derive(Debug, PartialEq, Eq)]
enum ReadFail {
    /// The channel answered with garbage (null frame, stale bytes, bad checksum).
    Garbage(String),
    /// The request was acknowledged, but reading the reply failed: the channel answers.
    NoReply(String),
    /// The request was not acknowledged: nothing answers.
    NoAnswer(String),
}

/// The raw I2C transfers and waits DdcControl needs. AvService is the real one; tests
/// use a scripted fake so the retry and fallback rules run without hardware.
pub trait Bus {
    /// Writes `data` to the DDC/CI endpoint.
    fn write_i2c(&mut self, data: &mut [u8]) -> IOReturn;
    /// Reads `out.len()` bytes from the DDC/CI endpoint.
    fn read_i2c(&mut self, out: &mut [u8]) -> IOReturn;
    fn sleep(&mut self, d: Duration) {
        thread::sleep(d);
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
}

impl Bus for AvService {
    fn write_i2c(&mut self, data: &mut [u8]) -> IOReturn {
        // SAFETY: valid service; `data` is `len` bytes and lives across the call.
        unsafe {
            IOAVServiceWriteI2C(
                self.0,
                ddc::CHIP_ADDRESS,
                ddc::DATA_ADDRESS,
                data.as_mut_ptr(),
                data.len() as u32,
            )
        }
    }

    fn read_i2c(&mut self, out: &mut [u8]) -> IOReturn {
        // SAFETY: valid service; `out` is `len` bytes and lives across the call.
        unsafe {
            IOAVServiceReadI2C(
                self.0,
                ddc::CHIP_ADDRESS,
                ddc::DATA_ADDRESS,
                out.as_mut_ptr(),
                out.len() as u32,
            )
        }
    }
}

/// One DDC channel's brightness control.
pub struct DdcControl<B = AvService> {
    service: Option<B>,
    max: Option<u16>,
    /// The registry walk that found this channel (or found none for it) was cut short.
    pairing_incomplete: bool,
}

impl<B: Bus> DdcControl<B> {
    pub fn new(service: Option<B>) -> DdcControl<B> {
        DdcControl {
            service,
            max: None,
            pairing_incomplete: false,
        }
    }

    /// Marks whether this display was paired from a registry walk that was cut short.
    pub fn walk_complete(mut self, complete: bool) -> DdcControl<B> {
        self.pairing_incomplete = !complete;
        self
    }

    /// Sends a message twice, 10 ms before each copy; some monitors act only on the second.
    fn send(svc: &mut B, msg: &[u8]) -> IOReturn {
        let mut buf = msg.to_vec();
        let mut rc = IO_RETURN_SUCCESS;
        for _ in 0..2 {
            svc.sleep(COPY_GAP);
            rc = svc.write_i2c(&mut buf);
            if rc != IO_RETURN_SUCCESS {
                break;
            }
        }
        rc
    }

    fn read_once(svc: &mut B) -> Result<VcpValue, ReadFail> {
        let rc = Self::send(svc, &ddc::get_vcp_request(VCP_BRIGHTNESS));
        if rc != IO_RETURN_SUCCESS {
            return Err(ReadFail::NoAnswer(format!("request I2C error {rc:#010X}")));
        }
        svc.sleep(REPLY_WAIT);
        let mut reply = [0u8; REPLY_LEN];
        let rc = svc.read_i2c(&mut reply);
        if rc != IO_RETURN_SUCCESS {
            return Err(ReadFail::NoReply(format!("reply I2C error {rc:#010X}")));
        }
        ddc::parse_get_vcp_reply(VCP_BRIGHTNESS, &reply)
            .map_err(|e| ReadFail::Garbage(e.to_string()))
    }

    /// Up to 3 attempts, 50 ms apart; one attempt slower than 3 s ends them (deaf channel).
    /// When attempts fail in different ways, the result is the one that shows the most
    /// life: garbage, then an unreadable reply, then no answer.
    fn read_vcp(&mut self) -> Result<VcpValue, ReadFail> {
        let Some(svc) = &mut self.service else {
            return Err(ReadFail::NoAnswer("no DDC channel".into()));
        };
        let mut best: Option<ReadFail> = None;
        for attempt in 0..ATTEMPTS {
            let start = svc.now();
            let fail = match Self::read_once(svc) {
                Ok(v) => return Ok(v),
                Err(f) => f,
            };
            let deaf = svc.now().duration_since(start) >= DEAF_AFTER;
            let rank = |f: &ReadFail| match f {
                ReadFail::Garbage(_) => 2,
                ReadFail::NoReply(_) => 1,
                ReadFail::NoAnswer(_) => 0,
            };
            if best.as_ref().is_none_or(|b| rank(&fail) >= rank(b)) {
                best = Some(fail);
            }
            if deaf {
                break;
            }
            if attempt + 1 < ATTEMPTS {
                svc.sleep(RETRY_GAP);
            }
        }
        Err(best.unwrap_or_else(|| ReadFail::NoAnswer(String::new())))
    }

    fn write_raw(&mut self, value: u16) -> Result<(), BackendError> {
        let Some(svc) = &mut self.service else {
            return Err(BackendError::Unreachable("no DDC channel".into()));
        };
        let msg = ddc::set_vcp(VCP_BRIGHTNESS, value);
        let mut last = IO_RETURN_SUCCESS;
        for attempt in 0..ATTEMPTS {
            let start = svc.now();
            last = Self::send(svc, &msg);
            if last == IO_RETURN_SUCCESS {
                return Ok(());
            }
            if svc.now().duration_since(start) >= DEAF_AFTER {
                break;
            }
            if attempt + 1 < ATTEMPTS {
                svc.sleep(RETRY_GAP);
            }
        }
        Err(BackendError::Unreachable(format!(
            "DDC write failed: I2C error {last:#010X}"
        )))
    }
}

impl<B: Bus + Send> Control for DdcControl<B> {
    fn read(&mut self) -> Result<Percent, BackendError> {
        match self.read_vcp() {
            Ok(v) => {
                self.max = Some(v.max);
                Ok(ddc::raw_to_percent(v.current, v.max))
            }
            Err(ReadFail::Garbage(m) | ReadFail::NoReply(m)) => Err(BackendError::Unreadable(m)),
            Err(ReadFail::NoAnswer(m)) => Err(BackendError::Unreachable(m)),
        }
    }

    fn write(&mut self, percent: Percent) -> Result<Percent, BackendError> {
        let max = match self.max {
            Some(m) => m,
            None => match self.read_vcp() {
                Ok(v) => {
                    self.max = Some(v.max);
                    v.max
                }
                // The channel answers, so writes may still work: assume the common scale.
                Err(ReadFail::Garbage(_) | ReadFail::NoReply(_)) => FALLBACK_MAX,
                Err(ReadFail::NoAnswer(m)) => return Err(BackendError::Unreachable(m)),
            },
        };
        self.write_raw(ddc::percent_to_raw(percent, max))?;
        // Keep the scale once a write lands, so later writes skip the failing reads.
        // A later successful read() replaces a fallback with the real max.
        self.max = Some(max);
        Ok(percent)
    }

    fn write_pacing(&self) -> Duration {
        WRITE_PACING
    }

    fn pairing_incomplete(&self) -> bool {
        self.pairing_incomplete
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// kIOReturnError, as IOAVService returns for a NAK.
    const NAK: IOReturn = 0xE000_02BC_u32 as i32;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Event {
        Sleep(Duration),
        Write(Vec<u8>),
        Read,
    }

    /// A scripted I2C channel with a virtual clock: sleeps advance the clock instantly.
    struct FakeBus {
        start: Instant,
        elapsed: Duration,
        /// Result of each write, in order; `write_default` once empty.
        writes: VecDeque<IOReturn>,
        write_default: IOReturn,
        /// Time each write takes.
        write_cost: Duration,
        /// Time each read takes.
        read_cost: Duration,
        /// Result of each read, in order; `read_default` once empty.
        reads: VecDeque<Result<[u8; REPLY_LEN], IOReturn>>,
        read_default: Result<[u8; REPLY_LEN], IOReturn>,
        events: Vec<Event>,
    }

    impl FakeBus {
        fn new() -> FakeBus {
            FakeBus {
                start: Instant::now(),
                elapsed: Duration::ZERO,
                writes: VecDeque::new(),
                write_default: IO_RETURN_SUCCESS,
                write_cost: Duration::ZERO,
                read_cost: Duration::ZERO,
                reads: VecDeque::new(),
                read_default: Err(NAK),
                events: Vec::new(),
            }
        }
    }

    impl Bus for FakeBus {
        fn write_i2c(&mut self, data: &mut [u8]) -> IOReturn {
            self.events.push(Event::Write(data.to_vec()));
            self.elapsed += self.write_cost;
            self.writes.pop_front().unwrap_or(self.write_default)
        }

        fn read_i2c(&mut self, out: &mut [u8]) -> IOReturn {
            self.events.push(Event::Read);
            self.elapsed += self.read_cost;
            match self.reads.pop_front().unwrap_or(self.read_default) {
                Ok(r) => {
                    out.copy_from_slice(&r);
                    IO_RETURN_SUCCESS
                }
                Err(rc) => rc,
            }
        }

        fn sleep(&mut self, d: Duration) {
            self.events.push(Event::Sleep(d));
            self.elapsed += d;
        }

        fn now(&self) -> Instant {
            self.start + self.elapsed
        }
    }

    fn reply(max: u16, cur: u16) -> [u8; REPLY_LEN] {
        let [mh, ml] = max.to_be_bytes();
        let [ch, cl] = cur.to_be_bytes();
        let mut r = [
            0x6E,
            0x88,
            0x02,
            0x00,
            VCP_BRIGHTNESS,
            0x00,
            mh,
            ml,
            ch,
            cl,
            0,
        ];
        r[10] = r[..10].iter().fold(0x50, |a, b| a ^ b);
        r
    }

    /// A null frame: the channel answers, but with nothing useful.
    const NULL_FRAME: [u8; REPLY_LEN] = [0; REPLY_LEN];

    fn control(bus: FakeBus) -> DdcControl<FakeBus> {
        DdcControl::new(Some(bus))
    }

    fn events(c: &DdcControl<FakeBus>) -> &[Event] {
        &c.service.as_ref().unwrap().events
    }

    fn set_packets(c: &DdcControl<FakeBus>) -> Vec<Vec<u8>> {
        events(c)
            .iter()
            .filter_map(|e| match e {
                Event::Write(d) if d[0] == 0x84 => Some(d.clone()),
                _ => None,
            })
            .collect()
    }

    fn requests(c: &DdcControl<FakeBus>) -> usize {
        let req = ddc::get_vcp_request(VCP_BRIGHTNESS).to_vec();
        events(c)
            .iter()
            .filter(|e| **e == Event::Write(req.clone()))
            .count()
    }

    fn pct(n: i64) -> Percent {
        Percent::new(n).unwrap()
    }

    #[test]
    fn no_channel_is_unreachable() {
        let mut c = DdcControl::<FakeBus>::new(None);
        let want = Err(BackendError::Unreachable("no DDC channel".into()));
        assert_eq!(c.read(), want);
        assert_eq!(c.write(pct(60)), want);
    }

    #[test]
    fn read_then_write_uses_monitor_scale() {
        let mut bus = FakeBus::new();
        bus.reads.push_back(Ok(reply(200, 100)));
        let mut c = control(bus);
        assert_eq!(c.read(), Ok(pct(50)));
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        // Sent twice, 10 ms before each copy, at raw 120 of 200.
        let set = ddc::set_vcp(VCP_BRIGHTNESS, 120).to_vec();
        assert_eq!(set_packets(&c), vec![set.clone(), set]);
        assert_eq!(requests(&c), 2);
    }

    #[test]
    fn read_retries_after_garbage() {
        let mut bus = FakeBus::new();
        bus.reads.push_back(Ok(NULL_FRAME));
        bus.reads.push_back(Ok(reply(100, 30)));
        let mut c = control(bus);
        assert_eq!(c.read(), Ok(pct(30)));
        assert_eq!(requests(&c), 4);
    }

    #[test]
    fn garbled_reads_write_with_max_100_and_probe_once() {
        let mut bus = FakeBus::new();
        bus.read_default = Ok(NULL_FRAME);
        let mut c = control(bus);
        assert!(matches!(c.read(), Err(BackendError::Unreadable(_))));
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        assert_eq!(c.write(pct(70)), Ok(pct(70)));
        let set = |v| ddc::set_vcp(VCP_BRIGHTNESS, v).to_vec();
        assert_eq!(set_packets(&c), vec![set(60), set(60), set(70), set(70)]);
        // 3 attempts for read(), 3 for the first write's probe, none for the second write.
        assert_eq!(requests(&c), 2 * 3 * 2);
    }

    #[test]
    fn successful_read_replaces_fallback_max() {
        let mut bus = FakeBus::new();
        bus.read_default = Ok(NULL_FRAME);
        let mut c = control(bus);
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        // The monitor now answers with its real scale, 0-255.
        let bus = c.service.as_mut().unwrap();
        bus.reads.push_back(Ok(reply(255, 51)));
        assert_eq!(c.read(), Ok(pct(20)));
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        let set = |v| ddc::set_vcp(VCP_BRIGHTNESS, v).to_vec();
        // 60 of 100 with the fallback, then 60% of 255 = 153.
        assert_eq!(set_packets(&c), vec![set(60), set(60), set(153), set(153)]);
    }

    #[test]
    fn acked_request_with_failed_reply_still_writes() {
        // The request is acknowledged, but every reply read fails.
        let mut bus = FakeBus::new();
        bus.read_default = Err(NAK);
        let mut c = control(bus);
        let err = c.read().unwrap_err();
        assert!(matches!(err, BackendError::Unreadable(_)));
        // The message the spec gives for this case.
        assert!(
            err.to_string().starts_with("unreadable: reply I2C error"),
            "{err}"
        );
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        let set = ddc::set_vcp(VCP_BRIGHTNESS, 60).to_vec();
        assert_eq!(set_packets(&c), vec![set.clone(), set]);
    }

    #[test]
    fn reply_failure_outranks_unacked_request() {
        // First attempt: request not acked. Later attempts: acked, reply read fails.
        let mut bus = FakeBus::new();
        bus.writes.push_back(NAK);
        let mut c = control(bus);
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        assert_eq!(set_packets(&c).len(), 2);
    }

    #[test]
    fn garbage_outranks_unreadable_reply() {
        // First attempt: a reply with a bad checksum. Later attempts: reply read fails.
        let mut bad = reply(100, 50);
        bad[10] ^= 0xFF;
        let mut bus = FakeBus::new();
        bus.reads.push_back(Ok(bad));
        bus.read_default = Err(NAK);
        let mut c = control(bus);
        let err = c.read().unwrap_err();
        assert_eq!(err.to_string(), "unreadable: bad reply checksum");
        assert_eq!(requests(&c), 3 * 2);
    }

    #[test]
    fn silent_channel_writes_nothing() {
        let mut bus = FakeBus::new();
        bus.write_default = NAK;
        let mut c = control(bus);
        assert!(matches!(c.read(), Err(BackendError::Unreachable(_))));
        assert!(matches!(
            c.write(pct(60)),
            Err(BackendError::Unreachable(_))
        ));
        assert!(set_packets(&c).is_empty());
        assert!(!events(&c).contains(&Event::Read));
    }

    #[test]
    fn write_gives_up_after_3_unacked_attempts_50ms_apart() {
        let mut bus = FakeBus::new();
        bus.reads.push_back(Ok(reply(100, 10)));
        let mut c = control(bus);
        c.read().unwrap();
        let bus = c.service.as_mut().unwrap();
        bus.events.clear();
        bus.write_default = NAK;
        assert!(matches!(
            c.write(pct(60)),
            Err(BackendError::Unreachable(_))
        ));
        let set = Event::Write(ddc::set_vcp(VCP_BRIGHTNESS, 60).to_vec());
        let gap = Event::Sleep(COPY_GAP);
        let retry = Event::Sleep(RETRY_GAP);
        assert_eq!(
            events(&c),
            [
                gap.clone(),
                set.clone(),
                retry.clone(),
                gap.clone(),
                set.clone(),
                retry,
                gap,
                set,
            ]
        );
    }

    #[test]
    fn write_stops_at_first_acked_attempt() {
        let mut bus = FakeBus::new();
        bus.reads.push_back(Ok(reply(100, 10)));
        let mut c = control(bus);
        c.read().unwrap();
        let bus = c.service.as_mut().unwrap();
        bus.events.clear();
        bus.writes.extend([NAK, IO_RETURN_SUCCESS]);
        assert_eq!(c.write(pct(60)), Ok(pct(60)));
        // First attempt fails on its first copy; the second sends both copies.
        assert_eq!(set_packets(&c).len(), 3);
        let retries = events(&c)
            .iter()
            .filter(|e| **e == Event::Sleep(RETRY_GAP))
            .count();
        assert_eq!(retries, 1);
    }

    #[test]
    fn deaf_channel_stops_after_one_slow_attempt() {
        let mut bus = FakeBus::new();
        bus.write_default = NAK;
        bus.write_cost = DEAF_AFTER;
        let mut c = control(bus);
        assert!(matches!(c.read(), Err(BackendError::Unreachable(_))));
        assert_eq!(requests(&c), 1);
        let bus = c.service.as_ref().unwrap();
        assert!(bus.elapsed < Duration::from_secs(10));
    }

    /// The spec's bound on one read.
    const READ_LIMIT: Duration = Duration::from_secs(10);
    const MS: Duration = Duration::from_millis(1);

    fn elapsed(c: &DdcControl<FakeBus>) -> Duration {
        c.service.as_ref().unwrap().elapsed
    }

    #[test]
    fn three_slow_unacked_attempts_stay_under_10s() {
        // Each attempt NAKs its first copy just under the deaf limit, so all 3 run.
        let mut bus = FakeBus::new();
        bus.write_default = NAK;
        bus.write_cost = DEAF_AFTER - COPY_GAP - MS;
        let mut c = control(bus);
        assert!(matches!(c.read(), Err(BackendError::Unreachable(_))));
        assert_eq!(requests(&c), ATTEMPTS);
        assert!(elapsed(&c) < READ_LIMIT, "{:?}", elapsed(&c));
    }

    #[test]
    fn slow_writes_and_slow_failed_replies_stay_under_10s() {
        // Both copies are acked slowly and the reply read fails slowly, each attempt
        // just under the deaf limit.
        let mut bus = FakeBus::new();
        bus.write_cost = Duration::from_secs(1);
        bus.read_cost = DEAF_AFTER - 2 * (COPY_GAP + bus.write_cost) - REPLY_WAIT - MS;
        bus.read_default = Err(NAK);
        let mut c = control(bus);
        assert!(matches!(c.read(), Err(BackendError::Unreadable(_))));
        assert_eq!(requests(&c), 2 * ATTEMPTS);
        assert!(elapsed(&c) < READ_LIMIT, "{:?}", elapsed(&c));
    }

    #[test]
    fn slow_garbled_replies_stay_under_10s() {
        let mut bus = FakeBus::new();
        bus.read_cost = DEAF_AFTER - 2 * COPY_GAP - REPLY_WAIT - MS;
        bus.read_default = Ok(NULL_FRAME);
        let mut c = control(bus);
        assert!(matches!(c.read(), Err(BackendError::Unreadable(_))));
        assert_eq!(requests(&c), 2 * ATTEMPTS);
        assert!(elapsed(&c) < READ_LIMIT, "{:?}", elapsed(&c));
    }

    #[test]
    fn deaf_channel_write_stops_after_one_slow_attempt() {
        // The max is known from an earlier read; then the monitor goes deaf and NAKs
        // each copy only after the deaf limit.
        let mut bus = FakeBus::new();
        bus.reads.push_back(Ok(reply(100, 10)));
        let mut c = control(bus);
        c.read().unwrap();
        let bus = c.service.as_mut().unwrap();
        bus.events.clear();
        bus.write_default = NAK;
        bus.write_cost = DEAF_AFTER;
        let before = bus.elapsed;
        assert!(matches!(
            c.write(pct(60)),
            Err(BackendError::Unreachable(_))
        ));
        assert_eq!(set_packets(&c).len(), 1);
        let took = elapsed(&c) - before;
        assert!(took < DEAF_AFTER + 100 * MS, "{took:?}");
    }

    /// A scripted registry iterator: each walk yields the next list of entries, and
    /// is valid or not as scripted.
    struct FakeIter {
        /// Entries and validity for each walk, in order; the last one repeats.
        walks: Vec<(Vec<u32>, bool)>,
        walk: usize,
        pos: usize,
        resets: usize,
    }

    impl FakeIter {
        fn new(walks: Vec<(Vec<u32>, bool)>) -> FakeIter {
            FakeIter {
                walks,
                walk: 0,
                pos: 0,
                resets: 0,
            }
        }

        fn current(&self) -> &(Vec<u32>, bool) {
            &self.walks[self.walk.min(self.walks.len() - 1)]
        }
    }

    impl RegistryIter for FakeIter {
        type Entry = u32;

        fn next(&mut self) -> Option<u32> {
            let e = self.current().0.get(self.pos).copied();
            self.pos += 1;
            e
        }

        fn is_valid(&self) -> bool {
            self.current().1
        }

        fn reset(&mut self) {
            self.resets += 1;
            self.walk += 1;
            self.pos = 0;
        }
    }

    fn collect(iter: &mut FakeIter) -> (Vec<u32>, bool) {
        walk_entries(iter, Vec::new, |acc, e| acc.push(e))
    }

    #[test]
    fn complete_walk_is_not_repeated() {
        let mut it = FakeIter::new(vec![(vec![1, 2, 3], true)]);
        assert_eq!(collect(&mut it), (vec![1, 2, 3], true));
        assert_eq!(it.resets, 0);
    }

    #[test]
    fn invalidated_walk_restarts_from_scratch() {
        // A hot-plug cuts the first walk short; the second walk sees everything.
        let mut it = FakeIter::new(vec![(vec![1], false), (vec![1, 2, 3], true)]);
        assert_eq!(collect(&mut it), (vec![1, 2, 3], true));
        assert_eq!(it.resets, 1);
    }

    #[test]
    fn walk_restarts_at_most_twice() {
        // The registry keeps changing: 3 walks in all, and the last one is kept, but
        // reported as cut short rather than passed off as complete.
        let mut it = FakeIter::new(vec![
            (vec![1], false),
            (vec![1, 2], false),
            (vec![1, 2, 3], false),
            (vec![1, 2, 3, 4], true),
        ]);
        assert_eq!(collect(&mut it), (vec![1, 2, 3], false));
        assert_eq!(it.resets, WALK_TRIES - 1);
    }

    #[test]
    fn third_walk_that_completes_is_complete() {
        let mut it = FakeIter::new(vec![
            (vec![1], false),
            (vec![1, 2], false),
            (vec![1, 2, 3], true),
        ]);
        assert_eq!(collect(&mut it), (vec![1, 2, 3], true));
        assert_eq!(it.resets, WALK_TRIES - 1);
    }

    #[test]
    fn control_reports_whether_its_walk_was_complete() {
        assert!(!DdcControl::<FakeBus>::new(None).pairing_incomplete());
        assert!(
            !DdcControl::<FakeBus>::new(None)
                .walk_complete(true)
                .pairing_incomplete()
        );
        assert!(
            DdcControl::<FakeBus>::new(None)
                .walk_complete(false)
                .pairing_incomplete()
        );
    }
}
