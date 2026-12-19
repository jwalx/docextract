use crate::workflow::{FieldKind, SharedField};
use dx_verify::normalize::{DateOrder, parse_amount, parse_date};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Match,
    Partial,
    Mismatch,
    NotComparable,
}

impl Comparison {
    pub(crate) fn rank(self) -> u8 {
        match self {
            Comparison::Match => 0,
            Comparison::Partial => 1,
            Comparison::NotComparable => 2,
            Comparison::Mismatch => 3,
        }
    }
}

const LEGAL: &[&str] = &[
    "ltd", "limited", "inc", "incorporated", "llc", "llp", "gmbh", "pvt", "private", "co", "company", "corp", "corporation", "plc", "sa", "ag", "bv",
    "nv", "srl", "spa", "pty", "the", "and",
];

const ADDR: &[(&str, &str)] = &[
    ("street", "st"), ("road", "rd"), ("avenue", "ave"), ("boulevard", "blvd"), ("suite", "ste"), ("floor", "fl"), ("building", "bldg"),
    ("north", "n"), ("south", "s"), ("east", "e"), ("west", "w"), ("apartment", "apt"), ("lane", "ln"), ("drive", "dr"),
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn as_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        other => Some(other.to_string()),
    }
}

/// Canonical form of a value for display and exact comparison.
pub fn normalise_for(kind: FieldKind, v: &Value) -> Option<String> {
    let t = as_text(v)?;
    Some(match kind {
        FieldKind::Identifier => t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase(),
        FieldKind::Organisation => words(&t).into_iter().filter(|w| !LEGAL.contains(&w.as_str())).collect::<Vec<_>>().join(" "),
        FieldKind::Person => {
            let mut w = words(&t);
            w.sort();
            w.join(" ")
        }
        FieldKind::Date => parse_date(&t, DateOrder::DayFirst).map(|(d, _)| d.to_string()).unwrap_or(t),
        FieldKind::Amount => match v {
            Value::Number(n) => format!("{:.2}", n.as_f64().unwrap_or(0.0)),
            _ => parse_amount(&t).map(|(x, _)| format!("{x:.2}")).unwrap_or(t),
        },
        FieldKind::Address => words(&t)
            .into_iter()
            .map(|w| ADDR.iter().find(|(a, _)| *a == w).map(|(_, b)| b.to_string()).unwrap_or(w))
            .collect::<Vec<_>>()
            .join(" "),
        FieldKind::Text => words(&t).join(" "),
        FieldKind::Table => t,
    })
}

fn jaccard(a: &str, b: &str) -> f64 {
    let sa: std::collections::HashSet<&str> = a.split(' ').filter(|x| !x.is_empty()).collect();
    let sb: std::collections::HashSet<&str> = b.split(' ').filter(|x| !x.is_empty()).collect();
    if sa.is_empty() && sb.is_empty() {
        return 1.0;
    }
    sa.intersection(&sb).count() as f64 / sa.union(&sb).count().max(1) as f64
}

/// Compares two values of a shared field.
pub fn compare_values(sf: &SharedField, a: &Value, b: &Value) -> Comparison {
    if a.is_null() || b.is_null() {
        return Comparison::NotComparable;
    }
    if sf.kind == FieldKind::Table {
        return compare_tables(a, b);
    }
    let (Some(na), Some(nb)) = (normalise_for(sf.kind, a), normalise_for(sf.kind, b)) else {
        return Comparison::NotComparable;
    };
    if na == nb {
        return Comparison::Match;
    }
    match sf.kind {
        FieldKind::Amount => {
            let (Ok(x), Ok(y)) = (na.parse::<f64>(), nb.parse::<f64>()) else { return Comparison::NotComparable };
            let tol = sf.tolerance.unwrap_or(0.0).max(sf.tolerance_pct.unwrap_or(0.0) * x.abs().max(y.abs())).max(0.005);
            if (x - y).abs() <= tol {
                Comparison::Match
            } else if (x - y).abs() <= tol * 10.0 {
                Comparison::Partial
            } else {
                Comparison::Mismatch
            }
        }
        FieldKind::Date => Comparison::Mismatch,
        FieldKind::Identifier => {
            if strsim::levenshtein(&na, &nb) <= 1 && na.len() >= 5 || na.ends_with(&nb) || nb.ends_with(&na) {
                Comparison::Partial
            } else {
                Comparison::Mismatch
            }
        }
        FieldKind::Organisation | FieldKind::Text => {
            if strsim::jaro_winkler(&na, &nb) >= 0.92 || jaccard(&na, &nb) >= 0.6 {
                Comparison::Partial
            } else {
                Comparison::Mismatch
            }
        }
        FieldKind::Person => {
            let (wa, wb): (Vec<&str>, Vec<&str>) = (na.split(' ').collect(), nb.split(' ').collect());
            // Surnames equal and the rest compatible as initials.
            let fa: Vec<&str> = wa.iter().copied().filter(|x| x.len() > 1).collect();
            let fb: Vec<&str> = wb.iter().copied().filter(|x| x.len() > 1).collect();
            let shared = fa.iter().filter(|x| fb.contains(x)).count();
            if shared >= 1 && (fa.len().min(fb.len()) <= shared + 1) {
                Comparison::Partial
            } else {
                Comparison::Mismatch
            }
        }
        FieldKind::Address => {
            let j = jaccard(&na, &nb);
            if j >= 0.8 {
                Comparison::Match
            } else if j >= 0.5 {
                Comparison::Partial
            } else {
                Comparison::Mismatch
            }
        }
        FieldKind::Table => unreachable!("handled above"),
    }
}

fn compare_tables(a: &Value, b: &Value) -> Comparison {
    let (Some(xa), Some(xb)) = (a.as_array(), b.as_array()) else { return Comparison::NotComparable };
    let key = |v: &Value| words(&v.to_string()).join(" ");
    let sa: Vec<String> = xa.iter().map(key).collect();
    let sb: Vec<String> = xb.iter().map(key).collect();
    let same = sa.iter().filter(|x| sb.contains(x)).count();
    if xa.len() == xb.len() && same == xa.len() {
        Comparison::Match
    } else if same * 2 >= xa.len().max(xb.len()) {
        Comparison::Partial
    } else {
        Comparison::Mismatch
    }
}
