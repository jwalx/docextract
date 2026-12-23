use super::*;
use dx_embed::HashingEmbedder;
use dx_llm::ScriptedModel;

const CATALOG: &str = r#"
types:
  - id: invoice
    name: Invoice
    family: finance
    description: A seller's request for payment listing goods or services, amounts, tax and a total due.
    key_fields: [invoice_number, invoice_date, total]
    keywords: [invoice, bill to, amount due, total, tax, invoice number]
    negative_keywords: [credit note]
    confusable_with: [credit_note]
  - id: credit_note
    name: Credit note
    family: finance
    description: A seller's document reducing what a buyer owes, referring to an earlier invoice.
    key_fields: [credit_note_number, original_invoice, total]
    keywords: [credit note, credit memo, refund, original invoice]
  - id: bill_of_lading
    name: Bill of lading
    family: logistics
    description: A carrier's receipt for goods shipped, naming shipper, consignee, vessel and ports.
    key_fields: [bl_number, shipper, consignee]
    keywords: [bill of lading, shipper, consignee, vessel, port of loading, notify party]
"#;

async fn classifier(llm: ScriptedModel) -> Classifier {
    Classifier::new(
        Catalog::from_yaml(CATALOG).unwrap(),
        Arc::new(HashingEmbedder::default()),
        None,
        Arc::new(llm),
        ClassifyConfig::default(),
    )
    .await
    .unwrap()
}

const PAGE: &str = "# Page 1\n[B1.1] TAX INVOICE\n[B2.1] Invoice Number: INV-001\n[B3.1] Bill To: Acme Ltd\n[B4.1] Total amount due 1,200.00";

#[tokio::test]
async fn retrieval_ranks_the_right_family_first() {
    let c = classifier(ScriptedModel::new("llm")).await;
    let cands = c
        .candidates(
            &ClassifyInput {
                text: PAGE.into(),
                ..Default::default()
            },
            &StageCtx::new("t"),
        )
        .await
        .unwrap();
    assert_eq!(cands[0].type_id, "invoice");
    assert_eq!(cands.last().unwrap().type_id, "bill_of_lading");
}

#[tokio::test]
async fn llm_decides_among_candidates_with_lookalikes() {
    let llm = ScriptedModel::new("llm");
    llm.push(r#"{"label":"invoice","evidence":["B1.1","B9.9"],"runner_up":"credit_note","why_not_runner_up":"No reference to an earlier invoice","certainty":"high"}"#);
    let c = classifier(llm.clone()).await;
    let r = c
        .classify(
            &ClassifyInput {
                text: PAGE.into(),
                ..Default::default()
            },
            &StageCtx::new("t"),
        )
        .await
        .unwrap();
    assert_eq!(r.label, "invoice");
    assert_eq!(r.method, ClassMethod::Llm);
    // Evidence ids that are not on the page are dropped.
    assert_eq!(r.evidence, vec!["B1.1".to_string()]);
    assert_eq!(r.runner_up.as_deref(), Some("credit_note"));
    let req = &llm.requests()[0];
    assert!(req.messages[1].text().contains("- credit_note"));
    let enum_vals = &req.json_schema.as_ref().unwrap()["properties"]["label"]["enum"];
    assert!(enum_vals.as_array().unwrap().contains(&json!("unknown")));
}

#[tokio::test]
async fn rejects_labels_outside_the_shortlist() {
    let llm = ScriptedModel::new("llm");
    llm.push(r#"{"label":"passport","evidence":[],"runner_up":null,"why_not_runner_up":"","certainty":"high"}"#);
    let c = classifier(llm).await;
    assert!(
        c.classify(
            &ClassifyInput {
                text: PAGE.into(),
                ..Default::default()
            },
            &StageCtx::new("t")
        )
        .await
        .is_err()
    );
}

#[test]
fn fit_check_swaps_to_a_better_fitting_runner_up() {
    let mut c = unknown("", vec![]);
    c.label = "invoice".into();
    c.runner_up = Some("credit_note".into());
    c.confidence = 0.9;
    assert!(apply_fit(&mut c, 0.2, Some(0.9), 0.6));
    assert_eq!(c.label, "credit_note");
    assert_eq!(c.method, ClassMethod::FitSwap);
    let mut d = unknown("", vec![]);
    d.label = "invoice".into();
    d.confidence = 0.8;
    assert!(!apply_fit(&mut d, 1.0, None, 0.6));
    assert!(d.confidence > 0.8);
}

#[test]
fn catalog_validation() {
    let c = Catalog::from_yaml("- {id: a, name: A, description: x, confusable_with: [b]}").unwrap();
    assert!(c.get("a").unwrap().confusable_with.is_empty());
    assert!(Catalog::from_yaml("types:\n  - {id: unknown, name: A, description: x}").is_err());
    let mut c = Catalog::from_yaml(CATALOG).unwrap();
    assert!(c.add_example("invoice", "TAX INVOICE No 5", 3));
    assert_eq!(c.get("invoice").unwrap().examples.len(), 1);
}

#[tokio::test]
async fn fast_first_pass_skips_the_llm_only_when_sure() {
    use crate::fast::{Example, FastClassifier};
    let ex = |label: &str, text: &str| Example {
        label: label.into(),
        first: true,
        text: text.into(),
        group: String::new(),
    };
    let model = FastClassifier::train(&[
        ex(
            "invoice",
            "Invoice invoice number bill to amount due total tax payment terms",
        ),
        ex(
            "bill_of_lading",
            "Bill of lading shipper consignee vessel port of loading notify party",
        ),
        ex(
            "credit_note",
            "Credit note original invoice refund credit memo",
        ),
    ]);
    // A scripted model with no answers: any LLM call fails the test.
    let c = classifier(ScriptedModel::new("none"))
        .await
        .with_fast(model);
    let sure = "[B1.1] BILL OF LADING\n[B1.2] Shipper: Acme | Consignee: Beta\n[B1.3] Vessel MSC Aurora, port of loading Hamburg, notify party Beta";
    let r = c
        .classify(
            &ClassifyInput {
                text: sure.into(),
                thumbnail: None,
                mode: Mode::Accurate,
            },
            &StageCtx::new("t"),
        )
        .await
        .unwrap();
    assert_eq!(r.label, "bill_of_lading");
    assert_eq!(r.method, ClassMethod::Signals);
    // A title with a "not this type" word is never decided by the first pass.
    assert!(
        c.fast_decision("[B1.1] Invoice. Credit note for invoice 12, amount due total tax")
            .is_none()
    );
}

#[tokio::test]
async fn a_title_line_ranks_its_type_first() {
    let c = classifier(ScriptedModel::new("none")).await;
    // Mostly invoice words, but the page's title says what it is.
    let text = "[B1.1] BILL OF LADING\n[B2.1] Invoice number 12 | amount due 5 | total | tax";
    let r = c
        .candidates(
            &ClassifyInput {
                text: text.into(),
                thumbnail: None,
                mode: Mode::Accurate,
            },
            &StageCtx::new("t"),
        )
        .await
        .unwrap();
    assert_eq!(r[0].type_id, "bill_of_lading");
}

async fn decide_page(answer: &str, page: &str) -> Classification {
    let llm = ScriptedModel::new("llm");
    llm.push(answer);
    let c = classifier(llm).await;
    c.classify(
        &ClassifyInput {
            text: page.into(),
            ..Default::default()
        },
        &StageCtx::new("t"),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_title_naming_another_kind_turns_the_answer_into_unknown() {
    // The title is split across table cells, as OCR of a ruled header gives.
    let page = "# Page 1\n| [B1.r0c0] CREDIT | [B1.r0c1] NOTE |\n[B2.1] Invoice Number: INV-001\n[B3.1] Total amount due 1,200.00";
    let r = decide_page(
        r#"{"label":"invoice","evidence":["B2.1"],"runner_up":"credit_note","why_not_runner_up":"","certainty":"high"}"#,
        page,
    )
    .await;
    assert_eq!(r.label, "unknown");
    assert_eq!(r.runner_up.as_deref(), Some("invoice"));
}

#[tokio::test]
async fn an_unsure_answer_without_the_types_words_is_unknown() {
    let page = "# Page 1\n[B1.1] QUOTATION\n[B2.1] Kestrel Wholesale\n[B3.1] Valid for 30 days";
    let unsure = r#"{"label":"bill_of_lading","evidence":["B1.1"],"runner_up":null,"why_not_runner_up":"","certainty":"medium"}"#;
    assert_eq!(decide_page(unsure, page).await.label, "unknown");
    // A sure answer stands, and so does an unsure one with the type's words.
    let sure = unsure.replace("medium", "high");
    assert_eq!(decide_page(&sure, page).await.label, "bill_of_lading");
    let with_words = format!("{page}\n[B4.1] Shipper: Acme  Consignee: Beta");
    assert_eq!(
        decide_page(unsure, &with_words).await.label,
        "bill_of_lading"
    );
}

#[test]
fn sure_page_types_add_document_starts() {
    let h = |l: &str, first: bool| Some((l.to_string(), first));
    // Text similarity joined an invoice and the goods received note after it,
    // and two payslips in a row.
    let segs = add_sure_breaks(
        vec![vec![1], vec![2, 3], vec![4, 5]],
        &[
            h("purchase_order", true),
            h("invoice", true),
            h("goods_received_note", true),
            h("payslip", true),
            h("payslip", true),
        ],
    );
    assert_eq!(segs, vec![vec![1], vec![2], vec![3], vec![4], vec![5]]);
    // A statement's second page is not a first page; an unsure page adds nothing.
    let segs = add_sure_breaks(
        vec![vec![1, 2, 3]],
        &[h("bank_statement", true), h("bank_statement", false), None],
    );
    assert_eq!(segs, vec![vec![1, 2, 3]]);
}

#[tokio::test]
async fn the_previous_pages_context_is_not_this_pages_title() {
    let page = "<context from previous page, do not cite>\nsection: credit note\n</context>\n# Page 1\n[B1.1] TAX INVOICE\n[B2.1] Invoice Number: INV-001\n[B3.1] Total amount due 1,200.00";
    let r = decide_page(
        r#"{"label":"invoice","evidence":["B1.1"],"runner_up":"credit_note","why_not_runner_up":"","certainty":"high"}"#,
        page,
    )
    .await;
    assert_eq!(r.label, "invoice");
}
