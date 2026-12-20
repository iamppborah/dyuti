//! CLI output: stable JSON shapes for scripts, aligned text for people.

use serde::Serialize;

use crate::model::{DisplayInfo, Kind, Percent};

#[derive(Serialize)]
pub struct ListEntry {
    pub id: String,
    pub index: usize,
    pub name: String,
    pub kind: Kind,
    pub brightness: Option<Percent>,
    /// macOS automatic brightness: built-in panel only, `null` when unknown or external.
    pub auto_brightness: Option<bool>,
}

#[derive(Serialize)]
pub struct ListJson {
    pub displays: Vec<ListEntry>,
}

#[derive(Serialize)]
pub struct SetEntry {
    pub id: String,
    pub index: usize,
    pub name: String,
    pub kind: Kind,
    pub ok: bool,
    pub brightness: Option<Percent>,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct SetJson {
    pub results: Vec<SetEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadArguments,
    AmbiguousDisplay,
    NoDisplay,
}

#[derive(Serialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Serialize)]
pub struct ErrorJson {
    pub error: ErrorBody,
}

impl ListEntry {
    pub fn new(
        info: &DisplayInfo,
        brightness: Option<Percent>,
        auto_brightness: Option<bool>,
    ) -> ListEntry {
        ListEntry {
            id: info.id.clone(),
            index: info.index,
            name: info.name.clone(),
            kind: info.kind,
            brightness,
            // Only the built-in panel has it, whatever the control reported.
            auto_brightness: auto_brightness.filter(|_| info.kind == Kind::Builtin),
        }
    }
}

impl SetEntry {
    pub fn new(info: &DisplayInfo, result: Result<Percent, String>) -> SetEntry {
        let (ok, brightness, error) = match result {
            Ok(p) => (true, Some(p), None),
            Err(e) => (false, None, Some(e)),
        };
        SetEntry {
            id: info.id.clone(),
            index: info.index,
            name: info.name.clone(),
            kind: info.kind,
            ok,
            brightness,
            error,
        }
    }
}

pub fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("output types always serialise")
}

pub fn error_json(code: ErrorCode, message: &str) -> String {
    json(&ErrorJson {
        error: ErrorBody {
            code,
            message: message.to_owned(),
        },
    })
}

/// One line per display: index, name, kind, percent (`?` when unknown), id.
pub fn list_text(entries: &[ListEntry]) -> String {
    let name_w = entries
        .iter()
        .map(|e| e.name.chars().count())
        .max()
        .unwrap_or(0);
    let idx_w = entries
        .iter()
        .map(|e| e.index.to_string().len())
        .max()
        .unwrap_or(1);
    let mut out = String::new();
    for e in entries {
        let pct = e.brightness.map_or("?".to_owned(), |p| p.to_string());
        let auto = match e.auto_brightness {
            Some(true) => "  auto-brightness on",
            Some(false) => "  auto-brightness off",
            None => "",
        };
        out.push_str(&format!(
            "{:>idx_w$}  {:<name_w$}  {:<7}  {:>4}  {}{auto}\n",
            e.index,
            e.name,
            e.kind.as_str(),
            pct,
            e.id
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(index: usize, name: &str, kind: Kind) -> DisplayInfo {
        DisplayInfo {
            id: format!("ID-{index}"),
            index,
            name: name.into(),
            kind,
        }
    }

    #[test]
    fn list_json_shape() {
        let entries = vec![
            ListEntry::new(
                &info(1, "Built-in Display", Kind::Builtin),
                Percent::new(62),
                Some(true),
            ),
            // An external monitor is always null, even if its control said otherwise.
            ListEntry::new(&info(2, "External Monitor", Kind::Ddc), None, Some(true)),
        ];
        assert_eq!(
            json(&ListJson { displays: entries }),
            r#"{"displays":[{"id":"ID-1","index":1,"name":"Built-in Display","kind":"builtin","brightness":62,"auto_brightness":true},{"id":"ID-2","index":2,"name":"External Monitor","kind":"ddc","brightness":null,"auto_brightness":null}]}"#
        );
        let off = ListEntry::new(&info(1, "B", Kind::Builtin), Percent::new(1), Some(false));
        assert!(json(&off).ends_with(r#""brightness":1,"auto_brightness":false}"#));
        let unknown = ListEntry::new(&info(1, "B", Kind::Builtin), Percent::new(1), None);
        assert!(json(&unknown).ends_with(r#""auto_brightness":null}"#));
    }

    #[test]
    fn set_json_partial_failure() {
        let results = vec![
            SetEntry::new(
                &info(1, "Built-in Display", Kind::Builtin),
                Ok(Percent::new(50).unwrap()),
            ),
            SetEntry::new(
                &info(2, "External Monitor", Kind::Ddc),
                Err("unreachable: no DDC channel".into()),
            ),
        ];
        assert_eq!(
            json(&SetJson { results }),
            r#"{"results":[{"id":"ID-1","index":1,"name":"Built-in Display","kind":"builtin","ok":true,"brightness":50,"error":null},{"id":"ID-2","index":2,"name":"External Monitor","kind":"ddc","ok":false,"brightness":null,"error":"unreachable: no DDC channel"}]}"#
        );
    }

    #[test]
    fn error_json_shape() {
        assert_eq!(
            error_json(ErrorCode::BadArguments, "bad"),
            r#"{"error":{"code":"bad_arguments","message":"bad"}}"#
        );
        assert_eq!(
            serde_json::to_string(&ErrorCode::AmbiguousDisplay).unwrap(),
            r#""ambiguous_display""#
        );
        assert_eq!(
            serde_json::to_string(&ErrorCode::NoDisplay).unwrap(),
            r#""no_display""#
        );
    }

    #[test]
    fn list_text_columns() {
        let entries = vec![
            ListEntry::new(
                &info(1, "Built-in Display", Kind::Builtin),
                Percent::new(62),
                Some(false),
            ),
            ListEntry::new(&info(2, "External Monitor", Kind::Ddc), None, None),
        ];
        assert_eq!(
            list_text(&entries),
            "1  Built-in Display  builtin   62%  ID-1  auto-brightness off\n2  External Monitor  ddc         ?  ID-2\n"
        );
        let on = ListEntry::new(&info(1, "B", Kind::Builtin), Percent::new(5), Some(true));
        assert!(list_text(&[on]).ends_with("ID-1  auto-brightness on\n"));
        let unknown = ListEntry::new(&info(1, "B", Kind::Builtin), Percent::new(5), None);
        assert!(list_text(&[unknown]).ends_with("ID-1\n"));
    }
}
