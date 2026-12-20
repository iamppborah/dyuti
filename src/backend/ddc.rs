//! DDC/CI packet encoding and reply validation. Pure: no I/O, builds on every platform.
//!
//! Message layout, checksum seed and reply checks are ported from Crisp
//! (`Crisp/Services/DDCService.swift`, MIT, Copyright (c) 2026 Didrik Galteland;
//! see THIRD_PARTY_LICENSES).

use crate::model::Percent;

/// I2C chip address of the DDC/CI endpoint.
pub const CHIP_ADDRESS: u32 = 0x37;
/// I2C data address / sub-address used for both reads and writes.
pub const DATA_ADDRESS: u32 = 0x51;
/// VCP feature code for luminance (brightness).
pub const VCP_BRIGHTNESS: u8 = 0x10;
/// Length of a Get VCP Feature reply.
pub const REPLY_LEN: usize = 11;

/// Request checksum seed: DDC destination 0x6E XOR source/sub-address 0x51 (= 0x3F).
/// Replies use the host address 0x50 as seed instead.
const SEED: u8 = 0x6E ^ 0x51;

fn xor(seed: u8, bytes: &[u8]) -> u8 {
    bytes.iter().fold(seed, |acc, b| acc ^ b)
}

/// Set VCP Feature: `[0x84, 0x03, vcp, hi, lo, checksum]`.
pub fn set_vcp(vcp: u8, value: u16) -> [u8; 6] {
    let [hi, lo] = value.to_be_bytes();
    let payload = [0x84, 0x03, vcp, hi, lo];
    let chk = xor(SEED, &payload);
    [
        payload[0], payload[1], payload[2], payload[3], payload[4], chk,
    ]
}

/// Get VCP Feature request: `[0x82, 0x01, vcp, checksum]`.
pub fn get_vcp_request(vcp: u8) -> [u8; 4] {
    let payload = [0x82, 0x01, vcp];
    [payload[0], payload[1], payload[2], xor(SEED, &payload)]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VcpValue {
    pub current: u16,
    pub max: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplyError {
    /// Null frame, echo of our request, stale EDID bytes, or an error result code.
    BadHeader([u8; 6]),
    BadChecksum,
    MaxZero,
}

impl std::fmt::Display for ReplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReplyError::BadHeader(h) => write!(
                f,
                "bad reply header [{}]",
                h.iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            ReplyError::BadChecksum => write!(f, "bad reply checksum"),
            ReplyError::MaxZero => write!(f, "reply carries max 0"),
        }
    }
}

/// Validates a Get VCP Feature reply:
/// `[0x6E, 0x88, 0x02, result, vcp, type, maxHi, maxLo, curHi, curLo, checksum]`.
pub fn parse_get_vcp_reply(vcp: u8, reply: &[u8; REPLY_LEN]) -> Result<VcpValue, ReplyError> {
    let header_ok = reply[0] == 0x6E && reply[2] == 0x02 && reply[3] == 0x00 && reply[4] == vcp;
    if !header_ok {
        let mut head = [0u8; 6];
        head.copy_from_slice(&reply[..6]);
        return Err(ReplyError::BadHeader(head));
    }
    if xor(0x50, &reply[..10]) != reply[10] {
        return Err(ReplyError::BadChecksum);
    }
    let max = u16::from_be_bytes([reply[6], reply[7]]);
    let current = u16::from_be_bytes([reply[8], reply[9]]);
    if max == 0 {
        return Err(ReplyError::MaxZero);
    }
    Ok(VcpValue { current, max })
}

/// `round(current * 100 / max)`, clamped to 100.
pub fn raw_to_percent(current: u16, max: u16) -> Percent {
    let max = u32::from(max.max(1));
    let p = (u32::from(current) * 100 + max / 2) / max;
    Percent::clamped(i64::from(p))
}

/// `round(percent * max / 100)`.
pub fn percent_to_raw(percent: Percent, max: u16) -> u16 {
    let v = (u32::from(percent.get()) * u32::from(max) + 50) / 100;
    v as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(max: u16, cur: u16) -> [u8; REPLY_LEN] {
        let [mh, ml] = max.to_be_bytes();
        let [ch, cl] = cur.to_be_bytes();
        let mut r = [0x6E, 0x88, 0x02, 0x00, 0x10, 0x00, mh, ml, ch, cl, 0];
        r[10] = xor(0x50, &r[..10]);
        r
    }

    #[test]
    fn encodes_set_vcp() {
        // 0x3F ^ 0x84 ^ 0x03 ^ 0x10 ^ 0x00 ^ 0x32 = 0x9A
        assert_eq!(set_vcp(0x10, 50), [0x84, 0x03, 0x10, 0x00, 0x32, 0x9A]);
    }

    #[test]
    fn encodes_get_vcp_request() {
        // 0x3F ^ 0x82 ^ 0x01 ^ 0x10 = 0xAC
        assert_eq!(get_vcp_request(0x10), [0x82, 0x01, 0x10, 0xAC]);
    }

    #[test]
    fn accepts_good_reply() {
        assert_eq!(
            parse_get_vcp_reply(0x10, &reply(100, 37)),
            Ok(VcpValue {
                current: 37,
                max: 100
            })
        );
        assert_eq!(raw_to_percent(37, 100).get(), 37);
    }

    #[test]
    fn rejects_null_frame() {
        let mut r = [0u8; REPLY_LEN];
        r[..3].copy_from_slice(&[0x6E, 0x80, 0xBE]);
        assert!(matches!(
            parse_get_vcp_reply(0x10, &r),
            Err(ReplyError::BadHeader(_))
        ));
    }

    #[test]
    fn rejects_bad_checksum() {
        let mut r = reply(100, 37);
        r[10] ^= 0xFF;
        assert_eq!(parse_get_vcp_reply(0x10, &r), Err(ReplyError::BadChecksum));
    }

    #[test]
    fn rejects_wrong_vcp_echo() {
        let mut r = reply(100, 37);
        r[4] = 0x12;
        r[10] = xor(0x50, &r[..10]);
        assert!(matches!(
            parse_get_vcp_reply(0x10, &r),
            Err(ReplyError::BadHeader(_))
        ));
    }

    #[test]
    fn rejects_error_result_code() {
        let mut r = reply(100, 37);
        r[3] = 0x01;
        r[10] = xor(0x50, &r[..10]);
        assert!(matches!(
            parse_get_vcp_reply(0x10, &r),
            Err(ReplyError::BadHeader(_))
        ));
    }

    #[test]
    fn rejects_max_zero() {
        assert_eq!(
            parse_get_vcp_reply(0x10, &reply(0, 0)),
            Err(ReplyError::MaxZero)
        );
    }

    #[test]
    fn maps_other_scales() {
        assert_eq!(percent_to_raw(Percent::new(50).unwrap(), 255), 128);
        assert_eq!(percent_to_raw(Percent::new(100).unwrap(), 255), 255);
        assert_eq!(percent_to_raw(Percent::new(0).unwrap(), 255), 0);
        assert_eq!(raw_to_percent(128, 255).get(), 50);
        assert_eq!(raw_to_percent(300, 255).get(), 100);
    }

    #[test]
    fn read_rounds_halves_up() {
        // 1/200 is 0.5% and 3/200 is 1.5%: exact halves round up. 127/254 is exactly 50%.
        assert_eq!(raw_to_percent(1, 200).get(), 1);
        assert_eq!(raw_to_percent(3, 200).get(), 2);
        assert_eq!(raw_to_percent(127, 254).get(), 50);
        // Just under a half rounds down.
        assert_eq!(raw_to_percent(1, 201).get(), 0);
    }
}
