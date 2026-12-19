//! Merge: page results into one document result.
//!
//! * A single-value field takes the best value across pages (highest
//!   confidence). When pages give different values with good confidence,
//!   the field is flagged and its confidence reduced.
//! * Lists of objects (line items, rows) are concatenated in page order and
//!   re-indexed.
//! * Lists of scalars are united, keeping first-seen order.
//!
//! The merged object is then validated against the full schema and the
//! business rules once more, because rules like "lines add up to the total"
//! often span pages.

use dx_contracts::*;
use dx_schema::{CompiledSchema, generic_path, get_at, set_at};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// The merged document.
#[derive(Debug, Clone, Default)]
pub struct Merged {
    pub data: Value,
    pub fields: BTreeMap<String, FieldResult>,
    pub validation: ValidationReport,
    pub needs_review: Vec<String>,
}

/// Values from different pages that disagree are only flagged when both are
/// at least this confident.
const DISAGREE_MIN: f32 = 0.6;

pub fn merge(schema: &CompiledSchema, pages: &[PageResult], review_threshold: f32) -> Merged {
    let mut data = schema.null_skeleton();
    let mut fields: BTreeMap<String, FieldResult> = BTreeMap::new();

    // Which top-level paths are arrays of objects.
    let array_roots: Vec<String> = schema
        .leaves
        .iter()
        .filter(|l| l.repeated)
        .filter_map(|l| l.path.split("[]").next().map(str::to_string))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();

    // 1. Single-value fields.
    for leaf in schema.leaves.iter().filter(|l| !l.repeated) {
        let candidates: Vec<&FieldResult> = pages
            .iter()
            .filter_map(|p| p.fields.get(&leaf.path))
            .collect();
        if candidates.is_empty() {
            fields.insert(leaf.path.clone(), FieldResult::null(&leaf.path));
            continue;
        }
        let best = candidates
            .iter()
            .filter(|f| !f.is_null())
            .max_by(|a, b| a.confidence.total_cmp(&b.confidence))
            .or_else(|| candidates.first())
            .copied()
            .cloned()
            .expect("non-empty");
        let mut best = best;
        if leaf.kind == dx_schema::LeafKind::List {
            let mut union: Vec<Value> = Vec::new();
            for f in candidates.iter().filter(|f| !f.is_null()) {
                for v in f.value.as_array().into_iter().flatten() {
                    if !union.contains(v) {
                        union.push(v.clone());
                    }
                }
            }
            if !union.is_empty() {
                best.value = Value::Array(union);
            }
        } else if !best.is_null() {
            let rivals: Vec<&&FieldResult> = candidates
                .iter()
                .filter(|f| !f.is_null() && f.value != best.value && f.confidence >= DISAGREE_MIN)
                .collect();
            if !rivals.is_empty() && best.confidence >= DISAGREE_MIN {
                let pages_list: Vec<String> = rivals
                    .iter()
                    .filter_map(|f| f.page.map(|p| p.to_string()))
                    .collect();
                best.issues.push(format!(
                    "other pages show a different value (page {})",
                    pages_list.join(", ")
                ));
                best.confidence *= 0.9;
            }
        }
        set_at(&mut data, &leaf.path, best.value.clone());
        fields.insert(leaf.path.clone(), best);
    }

    // 2. Lists of objects: concatenate and re-index.
    for root in &array_roots {
        let mut offset = 0usize;
        let mut items: Vec<Value> = Vec::new();
        for p in pages {
            let page_items = get_at(&p.data, root)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let n = page_items.len();
            for (k, f) in &p.fields {
                if let Some(rest) = k.strip_prefix(&format!("{root}[")) {
                    let Some((idx, tail)) = rest.split_once(']') else {
                        continue;
                    };
                    let Ok(i) = idx.parse::<usize>() else {
                        continue;
                    };
                    let new_path = format!("{root}[{}]{tail}", i + offset);
                    let mut nf = f.clone();
                    nf.path = new_path.clone();
                    fields.insert(new_path, nf);
                }
            }
            items.extend(page_items);
            offset += n;
        }
        set_at(&mut data, root, Value::Array(items));
    }

    // 3. Validate the whole document again.
    let mut signals = HashMap::new();
    let before: HashMap<String, usize> = fields
        .iter()
        .map(|(k, f)| (k.clone(), f.issues.len()))
        .collect();
    let validation = dx_verify::check(schema, &mut data, &mut fields, &mut signals);
    for (k, f) in fields.iter_mut() {
        let new_rule_failures = f
            .issues
            .iter()
            .skip(before.get(k).copied().unwrap_or(0))
            .filter(|i| i.starts_with("rule "))
            .count();
        f.confidence *= 0.7f32.powi(new_rule_failures as i32);
    }

    // 4. Review list: weak values, and required values that are missing.
    let mut needs_review: Vec<String> = fields
        .iter()
        .filter(|(p, f)| {
            let required = schema.leaf_for(p).is_some_and(|l| l.required);
            f.confidence < review_threshold && (!f.is_null() || required)
        })
        .map(|(p, _)| p.clone())
        .collect();
    needs_review.sort_by_key(|p| {
        schema
            .leaves
            .iter()
            .position(|l| l.path == generic_path(p))
            .unwrap_or(usize::MAX)
    });

    Merged {
        data,
        fields,
        validation,
        needs_review,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(path: &str, v: Value, c: f32, page: u32) -> (String, FieldResult) {
        let mut r = FieldResult::null(path);
        r.value = v;
        r.confidence = c;
        r.page = Some(page);
        r.method = Method::Text;
        (path.to_string(), r)
    }

    #[test]
    fn merges_pages() {
        let schema = CompiledSchema::compile(&json!({
            "type": "object",
            "required": ["invoice_number", "total"],
            "properties": {
                "invoice_number": {"type": "string"},
                "total": {"type": "number"},
                "po": {"type": "string"},
                "items": {"type": "array", "items": {"type": "object", "properties": {"amount": {"type": "number"}}}}
            },
            "x-rules": [{"id": "sum", "expr": "sum(items[].amount) == total"}]
        }))
        .unwrap();
        let p1 = PageResult {
            page: 1,
            data: json!({"invoice_number": "A-1", "total": null, "po": null, "items": [{"amount": 10.0}]}),
            fields: BTreeMap::from([
                f("invoice_number", json!("A-1"), 0.95, 1),
                f("total", Value::Null, 0.0, 1),
                f("items[0].amount", json!(10.0), 0.9, 1),
            ]),
            ..Default::default()
        };
        let p2 = PageResult {
            page: 2,
            data: json!({"invoice_number": "A-7", "total": 30.0, "po": null, "items": [{"amount": 20.0}]}),
            fields: BTreeMap::from([
                f("invoice_number", json!("A-7"), 0.7, 2),
                f("total", json!(30.0), 0.9, 2),
                f("items[0].amount", json!(20.0), 0.9, 2),
            ]),
            ..Default::default()
        };
        let m = merge(&schema, &[p1, p2], 0.75);
        assert_eq!(m.data["invoice_number"], "A-1");
        assert_eq!(m.data["total"], 30.0);
        assert_eq!(m.data["items"], json!([{"amount": 10.0}, {"amount": 20.0}]));
        assert_eq!(m.fields["items[1].amount"].page, Some(2));
        assert!(m.validation.checks[0].passed);
        assert!(m.fields["invoice_number"].issues[0].contains("page 2"));
        assert!(
            m.validation.schema_valid,
            "{:?}",
            m.validation.schema_errors
        );
        assert!(!m.needs_review.contains(&"po".to_string()));
    }
}
