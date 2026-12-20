//! macOS backend: CoreGraphics discovery, DisplayServices (built-in), DDC/CI over IOAVService.

pub mod avservice;
pub mod builtin;
pub mod cg;
pub mod names;

use std::collections::{HashMap, HashSet};

use super::matcher::{self, Identity, Pairing};
use super::{Backend, BackendError, Control, Discovered};
use crate::model::{DisplayInfo, Kind};
use cg::DisplayId;

pub struct MacBackend;

impl MacBackend {
    pub fn new() -> MacBackend {
        MacBackend
    }
}

/// Built-in displays first, the rest in CoreGraphics order.
pub fn builtin_first(displays: &[(DisplayId, bool)]) -> Vec<(DisplayId, bool)> {
    let mut out: Vec<_> = displays.iter().copied().filter(|d| d.1).collect();
    out.extend(displays.iter().copied().filter(|d| !d.1));
    out
}

/// The display's UUID, or `CGDISPLAY-<n>` when macOS gives none.
pub fn display_id(id: DisplayId, uuid: Option<String>) -> String {
    uuid.unwrap_or_else(|| format!("CGDISPLAY-{id}"))
}

/// How a discovered display's brightness will be controlled.
#[derive(Debug, PartialEq, Eq)]
pub enum Source<S> {
    /// The built-in panel, through DisplayServices.
    Builtin(DisplayId),
    /// An external display, through its paired DDC channel if it has one.
    Ddc(Option<S>),
}

/// One display as discovery assembles it, before its control is built.
#[derive(Debug, PartialEq, Eq)]
pub struct Assembled<S> {
    pub info: DisplayInfo,
    pub source: Source<S>,
    pub pairing_guessed: bool,
    /// The registry walk that paired this display's DDC channel was cut short.
    pub pairing_incomplete: bool,
}

/// Combines what CoreGraphics, AppKit and the IORegistry report into the display list.
/// `ordered` is built-in first (see `builtin_first`), `externals` holds the identity of
/// each external in the same order, and `channels` are the DDC channels from the walk.
/// `complete` is false when that walk was cut short: a channel may be missing, so every
/// external not paired by location or vendor+product is then marked as guessed.
pub fn assemble<S>(
    ordered: &[(DisplayId, bool)],
    uuid: impl Fn(DisplayId) -> Option<String>,
    names: &HashMap<DisplayId, String>,
    externals: &[(DisplayId, Identity)],
    channels: Vec<avservice::Channel<S>>,
    complete: bool,
) -> Vec<Assembled<S>> {
    let idents: Vec<_> = channels.iter().map(|c| c.identity.clone()).collect();
    let pairing = matcher::pair(&idents, externals);
    let guessed = if complete {
        guessed_displays(&pairing, &idents, externals)
    } else {
        // Traversal order over a list with gaps is a guess even with one display left.
        let pairing = Pairing {
            ambiguous: true,
            ..pairing.clone()
        };
        guessed_displays(&pairing, &idents, externals)
    };
    let mut channels: Vec<Option<avservice::Channel<S>>> = channels.into_iter().map(Some).collect();

    ordered
        .iter()
        .enumerate()
        .map(|(i, &(id, builtin))| {
            let index = i + 1;
            let uuid = display_id(id, uuid(id));
            if builtin {
                let name = pick_name(names.get(&id), None, index);
                return Assembled {
                    info: DisplayInfo {
                        id: uuid,
                        index,
                        name,
                        kind: Kind::Builtin,
                    },
                    source: Source::Builtin(id),
                    pairing_guessed: false,
                    pairing_incomplete: false,
                };
            }
            let channel = pairing
                .by_display
                .get(&id)
                .and_then(|&c| channels[c].take());
            let product = channel.as_ref().and_then(|c| c.product_name.clone());
            let name = pick_name(names.get(&id), product.as_ref(), index);
            Assembled {
                info: DisplayInfo {
                    id: uuid,
                    index,
                    name,
                    kind: Kind::Ddc,
                },
                source: Source::Ddc(channel.map(|c| c.service)),
                pairing_guessed: guessed.contains(&id),
                pairing_incomplete: !complete,
            }
        })
        .collect()
}

/// macOS name, then the IORegistry product name, then `Display <index>`.
pub fn pick_name(screen: Option<&String>, product: Option<&String>, index: usize) -> String {
    screen
        .or(product)
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| format!("Display {index}"))
}

/// External displays whose DDC pairing is a guess: when the matcher had to fall back to
/// traversal order among more than one display, every display it did not pair by location
/// or vendor+product. Those could not be told apart, so any of them may have the wrong channel.
pub fn guessed_displays(
    pairing: &Pairing,
    services: &[Option<Identity>],
    displays: &[(DisplayId, Identity)],
) -> HashSet<DisplayId> {
    if !pairing.ambiguous {
        return pairing.guessed.clone();
    }
    let by_identity = |id: &DisplayId, d: &Identity| {
        let Some(s) = pairing
            .by_display
            .get(id)
            .and_then(|&c| services.get(c))
            .and_then(Option::as_ref)
        else {
            return false;
        };
        let same_place =
            matches!(&s.location, Some(l) if !l.is_empty() && d.location.as_deref() == Some(l));
        same_place || (s.vendor == d.vendor && s.product == d.product)
    };
    let mut out: HashSet<DisplayId> = displays
        .iter()
        .filter(|(id, d)| !by_identity(id, d))
        .map(|(id, _)| *id)
        .collect();
    // A model-only match among identical monitors is a guess too.
    out.extend(&pairing.guessed);
    out
}

impl Backend for MacBackend {
    fn online_ids(&self) -> Result<Vec<String>, BackendError> {
        let ids = cg::online_displays().map_err(|e| {
            BackendError::Unreachable(format!("CGGetOnlineDisplayList failed ({e})"))
        })?;
        let flagged: Vec<_> = ids.iter().map(|&id| (id, cg::is_builtin(id))).collect();
        Ok(builtin_first(&flagged)
            .iter()
            .map(|&(id, _)| display_id(id, cg::uuid(id)))
            .collect())
    }

    fn discover(&self) -> Result<Vec<Discovered>, BackendError> {
        let ids = cg::online_displays().map_err(|e| {
            BackendError::Unreachable(format!("CGGetOnlineDisplayList failed ({e})"))
        })?;
        let flagged: Vec<_> = ids.iter().map(|&id| (id, cg::is_builtin(id))).collect();
        let ordered = builtin_first(&flagged);
        let names = names::screen_names();

        let externals: Vec<(DisplayId, Identity)> = ordered
            .iter()
            .filter(|d| !d.1)
            .map(|&(id, _)| {
                let (vendor, product, serial) = cg::edid_identity(id);
                (
                    id,
                    Identity {
                        vendor,
                        product,
                        serial,
                        location: avservice::display_location(id),
                    },
                )
            })
            .collect();
        let (channels, complete) = if externals.is_empty() {
            (Vec::new(), true)
        } else {
            avservice::walk()
        };

        Ok(
            assemble(&ordered, cg::uuid, &names, &externals, channels, complete)
                .into_iter()
                .map(|a| Discovered {
                    info: a.info,
                    control: match a.source {
                        Source::Builtin(id) => {
                            Box::new(builtin::BuiltinControl::new(id)) as Box<dyn Control>
                        }
                        Source::Ddc(service) => Box::new(
                            avservice::DdcControl::new(service)
                                .walk_complete(!a.pairing_incomplete),
                        ),
                    },
                    pairing_guessed: a.pairing_guessed,
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_sorted_first() {
        assert_eq!(
            builtin_first(&[(5, false), (1, true), (7, false)]),
            vec![(1, true), (5, false), (7, false)]
        );
    }

    fn ident(vendor: u32, product: u32) -> Identity {
        Identity {
            vendor,
            product,
            serial: 0,
            location: None,
        }
    }

    #[test]
    fn guessed_only_when_the_matcher_had_to_guess() {
        // Two identical monitors and two channels with no identity: both are guesses.
        let displays = vec![(10, ident(1, 1)), (20, ident(1, 1))];
        let p = matcher::pair(&[None, None], &displays);
        assert!(p.ambiguous);
        assert_eq!(
            guessed_displays(&p, &[None, None], &displays),
            HashSet::from([10, 20])
        );
        // A third monitor paired by vendor+product is not a guess.
        let mut displays3 = displays.clone();
        displays3.push((30, ident(2, 2)));
        let services = [None, Some(ident(2, 2)), None];
        let p = matcher::pair(&services, &displays3);
        assert_eq!(
            guessed_displays(&p, &services, &displays3),
            HashSet::from([10, 20])
        );
        // One monitor left for one channel: traversal order is not a guess.
        let one = vec![(10, ident(1, 1))];
        let p = matcher::pair(&[None], &one);
        assert!(guessed_displays(&p, &[None], &one).is_empty());
        // Every channel matched by identity: nothing guessed.
        let services = [Some(ident(1, 1)), Some(ident(2, 2))];
        let two = vec![(10, ident(1, 1)), (20, ident(2, 2))];
        let p = matcher::pair(&services, &two);
        assert!(guessed_displays(&p, &services, &two).is_empty());
        // Two identical monitors that share one serial: matched by serial, still a guess.
        let same = Identity {
            serial: 0x0101_0101,
            ..ident(1, 1)
        };
        let services = [Some(same.clone()), Some(same.clone())];
        let twins = vec![(10, same.clone()), (20, same)];
        let p = matcher::pair(&services, &twins);
        assert_eq!(
            guessed_displays(&p, &services, &twins),
            HashSet::from([10, 20])
        );
    }

    #[test]
    fn name_fallbacks() {
        let s = "External Monitor".to_owned();
        let p = "External Monitor (IOReg)".to_owned();
        let blank = " ".to_owned();
        assert_eq!(pick_name(Some(&s), Some(&p), 2), "External Monitor");
        assert_eq!(pick_name(None, Some(&p), 2), "External Monitor (IOReg)");
        assert_eq!(pick_name(None, None, 2), "Display 2");
        assert_eq!(pick_name(Some(&blank), None, 3), "Display 3");
        // A blank macOS name is still the name chosen; the spec then gives `Display <index>`.
        assert_eq!(pick_name(Some(&blank), Some(&p), 2), "Display 2");
    }

    #[test]
    fn id_falls_back_to_cgdisplay_number() {
        assert_eq!(display_id(5, None), "CGDISPLAY-5");
        assert_eq!(display_id(5, Some("A-B".into())), "A-B");
    }

    fn channel(
        service: &'static str,
        identity: Option<Identity>,
        product_name: Option<&str>,
    ) -> avservice::Channel<&'static str> {
        avservice::Channel {
            service,
            identity,
            product_name: product_name.map(str::to_owned),
        }
    }

    fn info(id: &str, index: usize, name: &str, kind: Kind) -> DisplayInfo {
        DisplayInfo {
            id: id.into(),
            index,
            name: name.into(),
            kind,
        }
    }

    #[test]
    fn assemble_wires_ids_names_channels_and_guesses() {
        // Built-in 1 with a UUID; external 5 with no UUID, no macOS name and a channel
        // that names it; external 7 with a macOS name and no channel.
        let ordered = [(1, true), (5, false), (7, false)];
        let uuid = |id| (id != 5).then(|| format!("UUID-{id}"));
        let names = HashMap::from([
            (1, "Built-in Display".to_owned()),
            (7, "Other Monitor".to_owned()),
        ]);
        let externals = [(5, ident(1, 1)), (7, ident(2, 2))];
        let channels = vec![channel("ch-a", Some(ident(1, 1)), Some("External Monitor"))];
        let got = assemble(&ordered, uuid, &names, &externals, channels, true);
        assert_eq!(
            got,
            vec![
                Assembled {
                    info: info("UUID-1", 1, "Built-in Display", Kind::Builtin),
                    source: Source::Builtin(1),
                    pairing_guessed: false,
                    pairing_incomplete: false,
                },
                Assembled {
                    info: info("CGDISPLAY-5", 2, "External Monitor", Kind::Ddc),
                    source: Source::Ddc(Some("ch-a")),
                    pairing_guessed: false,
                    pairing_incomplete: false,
                },
                Assembled {
                    info: info("UUID-7", 3, "Other Monitor", Kind::Ddc),
                    source: Source::Ddc(None),
                    pairing_guessed: false,
                    pairing_incomplete: false,
                },
            ]
        );
    }

    #[test]
    fn assemble_names_unpaired_external_by_index_and_marks_guesses() {
        // No macOS names. Two identical monitors and two anonymous channels: both guessed.
        // A third monitor has no channel, so its product name cannot be used.
        let ordered = [(10, false), (20, false), (30, false)];
        let names = HashMap::new();
        let externals = [(10, ident(1, 1)), (20, ident(1, 1)), (30, ident(3, 3))];
        let channels = vec![
            channel("ch-a", None, Some("External Monitor")),
            channel("ch-b", None, None),
        ];
        let got = assemble(&ordered, |_| None, &names, &externals, channels, true);
        let names: Vec<_> = got.iter().map(|a| a.info.name.as_str()).collect();
        assert_eq!(names, ["External Monitor", "Display 2", "Display 3"]);
        let guessed: Vec<_> = got.iter().map(|a| a.pairing_guessed).collect();
        assert_eq!(guessed, [true, true, true]);
        assert_eq!(got[2].source, Source::Ddc(None));
        assert!(got.iter().all(|a| a.info.kind == Kind::Ddc));
    }

    #[test]
    fn assemble_marks_guesses_after_a_cut_short_walk() {
        // Built-in 1; external 10 matched by vendor+product; external 20 got no channel,
        // maybe because the walk was cut short before reaching it.
        let ordered = [(1, true), (10, false), (20, false)];
        let names = HashMap::new();
        let externals = [(10, ident(1, 1)), (20, ident(2, 2))];
        let walk = || vec![channel("ch-a", Some(ident(1, 1)), None)];
        let flags = |got: &[Assembled<&str>]| -> Vec<(bool, bool)> {
            got.iter()
                .map(|a| (a.pairing_guessed, a.pairing_incomplete))
                .collect()
        };
        let got = assemble(&ordered, |_| None, &names, &externals, walk(), true);
        assert_eq!(flags(&got), [(false, false); 3]);
        let got = assemble(&ordered, |_| None, &names, &externals, walk(), false);
        assert_eq!(flags(&got), [(false, false), (false, true), (true, true)]);
        assert_eq!(got[1].source, Source::Ddc(Some("ch-a")));
        assert_eq!(got[2].source, Source::Ddc(None));

        // One anonymous channel left for one monitor: a guess only when the walk was cut
        // short, since the right channel may be the one that is missing.
        let ordered = [(10, false)];
        let externals = [(10, ident(1, 1))];
        let anon = || vec![channel("ch-a", None, None)];
        let got = assemble(&ordered, |_| None, &names, &externals, anon(), true);
        assert_eq!(flags(&got), [(false, false)]);
        let got = assemble(&ordered, |_| None, &names, &externals, anon(), false);
        assert_eq!(flags(&got), [(true, true)]);
    }
}
