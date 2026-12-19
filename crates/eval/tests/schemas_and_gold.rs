//! Every catalog schema compiles (cited schema, leaves, field guide) and every
//! gold document in the dataset validates against its type's schema.

use dx_schema::CompiledSchema;
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn catalog_schemas_compile_and_gold_validates() {
    let mut compiled = std::collections::HashMap::new();
    for e in std::fs::read_dir(repo().join("schemas")).unwrap() {
        let p = e.unwrap().path();
        let s = CompiledSchema::from_text(&std::fs::read_to_string(&p).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert!(!s.leaves.is_empty());
        assert!(serde_json::to_string(&s.cited).unwrap().len() < 200_000);
        compiled.insert(p.file_stem().unwrap().to_string_lossy().to_string(), s);
    }
    assert_eq!(compiled.len(), 23);
    let gold_dir = repo().join("dataset/data/gold");
    let mut checked = 0;
    for e in std::fs::read_dir(&gold_dir).unwrap() {
        let g: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(e.unwrap().path()).unwrap()).unwrap();
        let Some(s) = g["doc_type"].as_str().and_then(|t| compiled.get(t)) else {
            continue;
        };
        let errs = s.validate(&g["data"]);
        assert!(errs.is_empty(), "{}: {errs:?}", g["document_id"]);
        checked += 1;
    }
    assert!(checked > 500, "only {checked} gold documents checked");
}
