//! Resolves the `<display|all>` argument of `dyuti set` to displays.

use crate::model::DisplayInfo;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectError {
    /// A name substring matched more than one display (their names).
    Ambiguous(Vec<String>),
    /// Nothing matched; the display may be unplugged.
    NoMatch,
}

/// Returns positions in `displays` selected by `arg`, checked in order:
/// `all`, full id (case-insensitive), list index, name substring (case-insensitive).
pub fn resolve(arg: &str, displays: &[DisplayInfo]) -> Result<Vec<usize>, SelectError> {
    if arg.eq_ignore_ascii_case("all") {
        // With no display online, `all` selects nothing: that is no match, not a success.
        if displays.is_empty() {
            return Err(SelectError::NoMatch);
        }
        return Ok((0..displays.len()).collect());
    }
    if let Some(i) = displays.iter().position(|d| d.id.eq_ignore_ascii_case(arg)) {
        return Ok(vec![i]);
    }
    if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) {
        return match arg
            .parse::<usize>()
            .ok()
            .and_then(|n| displays.iter().position(|d| d.index == n))
        {
            Some(i) => Ok(vec![i]),
            None => Err(SelectError::NoMatch),
        };
    }
    // An empty or blank argument is a substring of every name: match nothing instead.
    if arg.trim().is_empty() {
        return Err(SelectError::NoMatch);
    }
    let needle = arg.to_lowercase();
    let hits: Vec<usize> = displays
        .iter()
        .enumerate()
        .filter(|(_, d)| d.name.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    match hits.len() {
        0 => Err(SelectError::NoMatch),
        1 => Ok(hits),
        _ => Err(SelectError::Ambiguous(
            hits.iter().map(|&i| displays[i].name.clone()).collect(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    fn displays() -> Vec<DisplayInfo> {
        vec![
            DisplayInfo {
                id: "37D8832A-2D66-02CA-B9F7-8F30A301B230".into(),
                index: 1,
                name: "Built-in Display".into(),
                kind: Kind::Builtin,
            },
            DisplayInfo {
                id: "AAAAAAAA-0000-0000-0000-000000000002".into(),
                index: 2,
                name: "External Monitor".into(),
                kind: Kind::Ddc,
            },
        ]
    }

    #[test]
    fn all() {
        assert_eq!(resolve("all", &displays()), Ok(vec![0, 1]));
        assert_eq!(resolve("all", &[]), Err(SelectError::NoMatch));
    }

    #[test]
    fn all_any_case() {
        for arg in ["ALL", "All", "aLl"] {
            assert_eq!(resolve(arg, &displays()), Ok(vec![0, 1]), "arg {arg}");
            assert_eq!(resolve(arg, &[]), Err(SelectError::NoMatch), "arg {arg}");
        }
    }

    #[test]
    fn by_id_any_case() {
        assert_eq!(
            resolve("37d8832a-2d66-02ca-b9f7-8f30a301b230", &displays()),
            Ok(vec![0])
        );
    }

    #[test]
    fn by_index() {
        assert_eq!(resolve("2", &displays()), Ok(vec![1]));
        assert_eq!(resolve("3", &displays()), Err(SelectError::NoMatch));
        assert_eq!(resolve("0", &displays()), Err(SelectError::NoMatch));
    }

    #[test]
    fn digits_never_match_a_name() {
        let mut d = displays();
        d[1].name = "Monitor 27".into();
        assert_eq!(resolve("27", &d), Err(SelectError::NoMatch));
        assert_eq!(resolve("Monitor 27", &d), Ok(vec![1]));
    }

    #[test]
    fn empty_matches_nothing() {
        // "" is a substring of every name; it must not select the only display.
        assert_eq!(resolve("", &displays()[..1]), Err(SelectError::NoMatch));
        assert_eq!(resolve("  ", &displays()), Err(SelectError::NoMatch));
    }

    #[test]
    fn by_name_substring() {
        assert_eq!(resolve("external", &displays()), Ok(vec![1]));
        assert_eq!(resolve("BUILT", &displays()), Ok(vec![0]));
    }

    #[test]
    fn ambiguous_name() {
        let mut d = displays();
        d[1].name = "Studio Display".into();
        assert_eq!(
            resolve("display", &d),
            Err(SelectError::Ambiguous(vec![
                "Built-in Display".into(),
                "Studio Display".into()
            ]))
        );
    }

    #[test]
    fn unplugged() {
        assert_eq!(
            resolve("external", &displays()[..1]),
            Err(SelectError::NoMatch)
        );
    }
}
