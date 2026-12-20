//! Pairs DDC channels (IOAVService) with external monitors. Pure: no IOKit state.
//!
//! Ported from Crisp (`Crisp/Models/DDCServiceMatcher.swift`, MIT,
//! Copyright (c) 2026 Didrik Galteland; see THIRD_PARTY_LICENSES).
//!
//! `services` are channels in IORegistry traversal order; `displays` are external
//! displays in CoreGraphics order. Both orders matter: do not sort either.

use std::collections::{HashMap, HashSet};

/// Vendor/product/serial as IORegistry `ProductAttributes` and CoreGraphics report them,
/// plus the stable IORegistry/CoreDisplay location when known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub vendor: u32,
    pub product: u32,
    pub serial: u32,
    pub location: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pairing {
    /// Channel index for each display id.
    pub by_display: HashMap<u32, usize>,
    /// True when the traversal-order fallback guessed among more than one display.
    pub ambiguous: bool,
    /// Displays matched by vendor+product (or vendor+product+serial) while another free
    /// display had the same identity: which of them a channel drives is a guess.
    pub guessed: HashSet<u32>,
}

/// Matches channels to displays: location, then vendor+product+non-zero serial,
/// then vendor+product, then traversal order for whatever is left.
///
/// Each tier runs over every channel before the next tier starts, so a weaker match
/// on an earlier channel cannot take a display that a stronger match points to.
pub fn pair(services: &[Option<Identity>], displays: &[(u32, Identity)]) -> Pairing {
    let mut by_display = HashMap::new();
    let mut used: HashSet<u32> = HashSet::new();
    let mut matched = vec![false; services.len()];
    let mut guessed: HashSet<u32> = HashSet::new();

    let tiers: [fn(&Identity, &Identity) -> bool; 3] = [
        |s, d| matches!(&s.location, Some(l) if !l.is_empty() && d.location.as_deref() == Some(l)),
        |s, d| {
            s.serial != 0
                && d.serial != 0
                && d.vendor == s.vendor
                && d.product == s.product
                && d.serial == s.serial
        },
        |s, d| d.vendor == s.vendor && d.product == s.product,
    ];
    for (t, tier) in tiers.iter().enumerate() {
        for (i, service) in services.iter().enumerate() {
            let Some(idty) = service else { continue };
            if matched[i] {
                continue;
            }
            let candidates: Vec<u32> = displays
                .iter()
                .filter(|(id, d)| !used.contains(id) && tier(idty, d))
                .map(|(id, _)| *id)
                .collect();
            // The last tier matches by model only: with two identical free monitors, picking
            // the first one is a guess, for it and for the ones it could have been.
            // The serial tier is no better when several free monitors report the same
            // serial (many models write one placeholder serial into every unit).
            if t >= 1 && candidates.len() > 1 {
                guessed.extend(&candidates);
            }
            let found = displays
                .iter()
                .find(|(id, _)| candidates.first() == Some(id));
            if let Some((id, _)) = found {
                by_display.insert(*id, i);
                used.insert(*id);
                matched[i] = true;
            }
        }
    }
    let unmatched: Vec<usize> = (0..services.len()).filter(|i| !matched[*i]).collect();

    let mut leftovers: Vec<u32> = displays
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| !used.contains(id))
        .collect();
    leftovers.sort_unstable();
    for (n, i) in unmatched.iter().enumerate() {
        if let Some(id) = leftovers.get(n) {
            by_display.insert(*id, *i);
        }
    }
    let ambiguous = !unmatched.is_empty() && leftovers.len() > 1;
    Pairing {
        by_display,
        ambiguous,
        guessed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(vendor: u32, product: u32, serial: u32, location: Option<&str>) -> Identity {
        Identity {
            vendor,
            product,
            serial,
            location: location.map(str::to_owned),
        }
    }

    #[test]
    fn location_wins_over_model() {
        let services = vec![Some(id(1, 1, 0, Some("/b"))), Some(id(1, 1, 0, Some("/a")))];
        let displays = vec![(10, id(1, 1, 0, Some("/a"))), (20, id(1, 1, 0, Some("/b")))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display[&10], 1);
        assert_eq!(p.by_display[&20], 0);
        assert!(!p.ambiguous);
    }

    #[test]
    fn serial_before_model() {
        let services = vec![Some(id(1, 1, 222, None))];
        let displays = vec![(10, id(1, 1, 111, None)), (20, id(1, 1, 222, None))];
        assert_eq!(pair(&services, &displays).by_display.get(&20), Some(&0));
    }

    #[test]
    fn vendor_product_match() {
        let services = vec![Some(id(0x1E6D, 0x5B9A, 0, None))];
        let displays = vec![(5, id(0x1E6D, 0x5B9A, 0, None))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display.get(&5), Some(&0));
        assert!(!p.ambiguous);
    }

    #[test]
    fn traversal_fallback() {
        let services = vec![None, None];
        let displays = vec![(30, id(1, 1, 0, None)), (20, id(2, 2, 0, None))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display[&20], 0);
        assert_eq!(p.by_display[&30], 1);
        assert!(p.ambiguous);
    }

    #[test]
    fn display_without_channel() {
        let services = vec![Some(id(1, 1, 0, None))];
        let displays = vec![(10, id(1, 1, 0, None)), (20, id(9, 9, 0, None))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display.get(&10), Some(&0));
        assert_eq!(p.by_display.get(&20), None);
    }

    #[test]
    fn serial_match_beats_earlier_model_match() {
        // The first channel lacks a serial; it must not take the display whose serial
        // the second channel matches exactly.
        let services = vec![Some(id(1, 1, 0, None)), Some(id(1, 1, 222, None))];
        let displays = vec![(10, id(1, 1, 222, None)), (20, id(1, 1, 111, None))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display[&10], 1);
        assert_eq!(p.by_display[&20], 0);
        assert!(!p.ambiguous);
    }

    #[test]
    fn location_match_beats_earlier_model_match() {
        let services = vec![Some(id(1, 1, 0, None)), Some(id(1, 1, 0, Some("/a")))];
        let displays = vec![(10, id(1, 1, 0, Some("/a"))), (20, id(1, 1, 0, None))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display[&10], 1);
        assert_eq!(p.by_display[&20], 0);
    }

    #[test]
    fn mixed_tiers_and_traversal() {
        // Tier order across all channels: location, serial, model, then traversal.
        let services = vec![
            None,
            Some(id(2, 2, 0, None)),
            Some(id(1, 1, 5, None)),
            Some(id(3, 3, 0, Some("/c"))),
        ];
        let displays = vec![
            (40, id(9, 9, 0, None)),
            (30, id(3, 3, 0, Some("/c"))),
            (20, id(2, 2, 0, None)),
            (10, id(1, 1, 5, None)),
        ];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display[&30], 3);
        assert_eq!(p.by_display[&10], 2);
        assert_eq!(p.by_display[&20], 1);
        assert_eq!(p.by_display[&40], 0);
        assert!(!p.ambiguous);
    }

    #[test]
    fn identical_models_matched_by_model_are_a_guess() {
        // Two identical monitors, no serial, no location: whichever comes first is a guess.
        let services = [Some(id(1, 1, 0, None)), Some(id(1, 1, 0, None))];
        let displays = [(10, id(1, 1, 0, None)), (20, id(1, 1, 0, None))];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display.len(), 2);
        assert!(!p.ambiguous);
        assert_eq!(p.guessed, HashSet::from([10, 20]));
        // A single monitor of that model matched by model is not a guess.
        let p = pair(&services[..1], &displays[..1]);
        assert!(p.guessed.is_empty());
        // Told apart by serial: not a guess.
        let services = [Some(id(1, 1, 7, None)), Some(id(1, 1, 8, None))];
        let displays = [(10, id(1, 1, 8, None)), (20, id(1, 1, 7, None))];
        assert!(pair(&services, &displays).guessed.is_empty());
    }

    #[test]
    fn identical_monitors_sharing_a_serial_are_a_guess() {
        // Two identical monitors that both report the same placeholder serial.
        let services = [
            Some(id(1, 1, 0x0101_0101, None)),
            Some(id(1, 1, 0x0101_0101, None)),
        ];
        let displays = [
            (10, id(1, 1, 0x0101_0101, None)),
            (20, id(1, 1, 0x0101_0101, None)),
        ];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display.len(), 2);
        assert!(!p.ambiguous);
        assert_eq!(p.guessed, HashSet::from([10, 20]));
        // A third monitor with a unique serial is told apart: not a guess.
        let services = [
            Some(id(1, 1, 0x0101_0101, None)),
            Some(id(1, 1, 9, None)),
            Some(id(1, 1, 0x0101_0101, None)),
        ];
        let displays = [
            (10, id(1, 1, 0x0101_0101, None)),
            (30, id(1, 1, 9, None)),
            (20, id(1, 1, 0x0101_0101, None)),
        ];
        let p = pair(&services, &displays);
        assert_eq!(p.by_display[&30], 1);
        assert_eq!(p.guessed, HashSet::from([10, 20]));
        // A single monitor with that serial is not a guess.
        let p = pair(&services[..1], &displays[..1]);
        assert!(p.guessed.is_empty());
    }
}
