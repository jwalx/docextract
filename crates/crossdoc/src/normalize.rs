//! Normalisation and pairwise comparison by kind.

use crate::workflow::{FieldKind, Tolerance};
use dx_contracts::FlagStatus;
use dx_verify::normalize::{DateOrder, parse_amount, parse_date};
use serde_json::Value;

const LEGAL: &[&str] = &[
    "ltd",
    "limited",
    "llc",
    "l",
    "c",
    "inc",
    "incorporated",
    "corp",
    "corporation",
    "gmbh",
    "ag",
    "pvt",
    "private",
    "plc",
    "pte",
    "fze",
    "co",
    "company",
    "sa",
    "srl",
    "bv",
    "the",
];
const ABBR: &[(&str, &str)] = &[
    ("rd", "road"),
    ("st", "street"),
    ("ave", "avenue"),
    ("dr", "drive"),
    ("ln", "lane"),
    ("pl", "place"),
    ("tce", "terrace"),
    ("cres", "crescent"),
    ("ct", "court"),
    ("apt", "flat"),
    ("no", "number"),
];

fn as_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn strip_accents(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

pub fn norm_text(v: &Value) -> String {
    let s = strip_accents(&as_text(v).to_lowercase());
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn norm_identifier(v: &Value) -> String {
    as_text(v)
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '.' | '/'))
        .collect::<String>()
        .to_uppercase()
}

pub fn fold_identifier(v: &Value) -> String {
    norm_identifier(v)
        .chars()
        .map(|c| match c {
            'O' => '0',
            'I' => '1',
            'S' => '5',
            x => x,
        })
        .collect()
}

pub fn norm_org(v: &Value) -> String {
    norm_text(&Value::String(as_text(v).replace('&', " and ")))
        .split(' ')
        .filter(|w| !LEGAL.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn norm_person(v: &Value) -> Vec<String> {
    let s = as_text(v);
    let s = match s.split_once(',') {
        Some((last, first)) => format!("{first} {last}"),
        None => s,
    };
    let mut w: Vec<String> = norm_text(&Value::String(s))
        .split(' ')
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect();
    w.sort();
    w
}

pub fn to_date(v: &Value) -> Option<chrono::NaiveDate> {
    parse_date(&as_text(v), DateOrder::DayFirst).map(|(d, _)| d)
}

pub fn to_number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => parse_amount(s).map(|(x, _)| x),
        _ => None,
    }
}

fn address_parts(v: &Value) -> (String, Option<String>) {
    let words: Vec<String> = norm_text(v)
        .split(' ')
        .filter(|x| !x.is_empty())
        .map(|w| {
            ABBR.iter()
                .find(|(a, _)| *a == w)
                .map(|(_, b)| b.to_string())
                .unwrap_or(w.to_string())
        })
        .collect();
    let number = words
        .iter()
        .find(|w| {
            w.chars().next().is_some_and(|c| c.is_ascii_digit())
                && w.chars().filter(|c| !c.is_ascii_digit()).count() <= 1
        })
        .cloned();
    (words.join(" "), number)
}

/// Ratio of matching characters, 0..1 (similar to Python's SequenceMatcher).
pub fn sim(a: &str, b: &str) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    strsim::normalized_levenshtein(a, b)
}

fn token_sort_sim(a: &str, b: &str) -> f64 {
    let s = |x: &str| {
        let mut w: Vec<&str> = x.split(' ').collect();
        w.sort();
        w.join(" ")
    };
    sim(&s(a), &s(b))
}

/// Normalised display form, for logs and review screens.
pub fn display(kind: FieldKind, v: &Value) -> String {
    match kind {
        FieldKind::Identifier => norm_identifier(v),
        FieldKind::Organisation => norm_org(v),
        FieldKind::Person => norm_person(v).join(" "),
        FieldKind::Date => to_date(v).map(|d| d.to_string()).unwrap_or_default(),
        FieldKind::Amount | FieldKind::Quantity => {
            to_number(v).map(|n| format!("{n:.2}")).unwrap_or_default()
        }
        FieldKind::Address => address_parts(v).0,
        _ => norm_text(v),
    }
}

/// Compares two values. Returns the status and an optional warning.
pub fn compare(
    kind: FieldKind,
    a: &Value,
    b: &Value,
    tol: Option<&Tolerance>,
    cur_a: Option<&str>,
    cur_b: Option<&str>,
) -> (FlagStatus, Option<&'static str>) {
    use FlagStatus::*;
    match kind {
        FieldKind::Identifier => {
            if norm_identifier(a) == norm_identifier(b) {
                (Match, None)
            } else if fold_identifier(a) == fold_identifier(b) {
                (Match, Some("lookalike_characters"))
            } else {
                (Mismatch, None)
            }
        }
        FieldKind::IdentifierSet => {
            let set = |v: &Value| -> std::collections::BTreeSet<String> {
                v.as_array()
                    .map(|x| x.iter().map(fold_identifier).collect())
                    .unwrap_or_else(|| [fold_identifier(v)].into_iter().collect())
            };
            if set(a) == set(b) {
                (Match, None)
            } else {
                (Mismatch, None)
            }
        }
        FieldKind::Organisation => {
            let s = token_sort_sim(&norm_org(a), &norm_org(b));
            if s >= 0.95 {
                (Match, None)
            } else if s >= 0.85 {
                (PartialMatch, None)
            } else {
                (Mismatch, None)
            }
        }
        FieldKind::Person => {
            let (pa, pb) = (norm_person(a), norm_person(b));
            if pa == pb {
                return (Match, None);
            }
            let sa: std::collections::BTreeSet<&String> = pa.iter().collect();
            let sb: std::collections::BTreeSet<&String> = pb.iter().collect();
            let (small, big) = if sa.len() <= sb.len() {
                (&sa, &sb)
            } else {
                (&sb, &sa)
            };
            if !small.is_empty() && small.len() < big.len() && small.is_subset(big) {
                return (PartialMatch, Some("name_part_missing"));
            }
            let init_ok = |x: &Vec<String>, y: &Vec<String>| {
                x.iter().all(|t| {
                    y.iter().any(|u| {
                        t == u
                            || (t.chars().count() == 1 && u.starts_with(t.as_str()))
                            || (u.chars().count() == 1 && t.starts_with(u.as_str()))
                    })
                })
            };
            if pa.len() == pb.len() && init_ok(&pa, &pb) && init_ok(&pb, &pa) {
                (Match, Some("initials"))
            } else {
                (Mismatch, None)
            }
        }
        FieldKind::Date => match (to_date(a), to_date(b)) {
            (Some(x), Some(y)) => {
                let days = tol.map(|t| t.absolute(0.0, 0.0)).unwrap_or(0.0) as i64;
                if (x - y).num_days().abs() <= days {
                    (Match, None)
                } else {
                    (Mismatch, None)
                }
            }
            _ => (NotComparable, Some("unparseable_date")),
        },
        FieldKind::Amount | FieldKind::Quantity => {
            if kind == FieldKind::Amount {
                if let (Some(x), Some(y)) = (cur_a, cur_b) {
                    if !x.eq_ignore_ascii_case(y) {
                        return (NotComparable, Some("currency_differs"));
                    }
                }
            }
            match (to_number(a), to_number(b)) {
                (Some(x), Some(y)) => {
                    let t = tol
                        .map(|t| t.absolute(x, y))
                        .unwrap_or(if kind == FieldKind::Amount { 0.01 } else { 0.0 });
                    if (x - y).abs() <= t + 1e-9 {
                        (Match, None)
                    } else {
                        (Mismatch, None)
                    }
                }
                _ => (NotComparable, Some("unparseable_number")),
            }
        }
        FieldKind::Address => {
            let ((ta, na), (tb, nb)) = (address_parts(a), address_parts(b));
            if ta == tb {
                return (Match, None);
            }
            if na != nb {
                return (Mismatch, None);
            }
            let s = sim(&ta, &tb);
            if s >= 0.9 {
                (Match, None)
            } else if s >= 0.75 {
                (PartialMatch, None)
            } else {
                (Mismatch, None)
            }
        }
        FieldKind::Text | FieldKind::Table => {
            let (ta, tb) = (norm_text(a), norm_text(b));
            if ta == tb {
                (Match, None)
            } else if token_sort_sim(&ta, &tb) >= 0.9 {
                (PartialMatch, None)
            } else {
                (Mismatch, None)
            }
        }
    }
}
