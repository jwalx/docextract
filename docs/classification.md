# Classification with LLM knowledge

## Step 0: the fast first pass (optional, recommended on CPU)

A nearest-example classifier (`crates/classify/src/fast.rs`) labels most pages before any of the steps below. Pages
become TF-IDF vectors of words and word pairs; a page takes the type of its most similar labelled pages (your
labelled pages plus the catalog's own type profiles). It needs no model download and takes about 0.4 ms a page on
one core. It decides alone only when it is sure: the nearest example at least 0.35 similar, 0.08 ahead of the next
type, and no "not this type" word from the catalog (`negative_keywords`, such as "pro forma" or "quotation") in the
page's heading area. Everything else goes through the steps below, LLM included. Each example also remembers
whether it was a first page, which is how merged PDFs are cut into documents without the LLM.

Train it on pages you have labelled, then point the service at the file:

```bash
docextract eval page-text --dataset dataset --out pages.jsonl --split dev,test
docextract eval classify-fast --dataset dataset --pages pages.jsonl --train dev --test test \
  --out preds-cls --baseline-out preds-cls-base --model-out models/classifier.json
export DX_CLASSIFIER_MODEL=models/classifier.json
```

On the dataset's test split it labels 85% of pages on its own, 99.2% of those correctly (see
[evaluation](evaluation.md)).

## Three steps

**1. Candidates (cheap, independent signals).** Each catalog type has a profile: name, description, key fields,
keywords, and examples (added from corrections). These signals rank every type:
- *text*: cosine similarity between the page text's embedding and each type's profile and examples
  (Qwen3-Embedding-0.6B through llama.cpp; a built-in hashing embedder when none is configured);
- *keywords*: BM25 over keywords and key-field names, minus a penalty for each negative keyword present
  ("credit note" argues against "invoice");
- *title*: a line or table cell near the top that names the type, weighted by how much of the line the name fills;
- *look*: similarity of the page thumbnail's ink layout to example thumbnails, when you register some.

Ranks are fused with reciprocal rank fusion (k = 60), which needs no score calibration between signals. The top 5
go on, plus the known look-alikes (`confusable_with`) of the first, so a proforma invoice is always judged against
a commercial invoice.

**2. Decision (the LLM reads the page).** The LLM sees the page text and the shortlisted types' descriptions and
must answer, under a grammar, with one shortlisted id or `unknown`, the line ids that prove it, the runner-up, why it
is not the runner-up, and its certainty. Labels outside the shortlist are impossible; evidence ids not on the page are
dropped. Certainty, agreement with retrieval and real evidence set the confidence.

**3. Fit check (after extraction).** The chosen type's key fields are extracted. If fewer than 60% are found with
confidence, and the runner-up's key fields fit at least 20 points better, the label switches to the runner-up
(`method: fit_swap`) and goes to review. A good fit raises confidence.

Multi-document files are split first (`crates/split`): between each pair of pages a boundary score combines page
numbering restarting (`Page 1 of 3`), the document number changing, the text drifting apart and a title block at the
top of the next page; unclear breaks are asked of the LLM.

`unknown` is a real answer: those documents get the generic schema (title, number, date, issuer, recipient, total,
labelled values) and, in a case, appear under `completeness.unknown_documents`.

## Why this beats a CNN classifier

| | CNN / fine-tuned image classifier | DocExtract |
|---|---|---|
| New document type | collect and label hundreds of examples, retrain, redeploy | add a catalog entry (description, keywords, schema); works immediately |
| What it judges | pixels and layout; similar-looking forms collapse together | what the document *says and is for*, using the LLM's knowledge of thousands of document kinds |
| Look-alikes (invoice vs proforma vs credit note) | the hardest case: near-identical layouts | judged explicitly against each other, with evidence lines |
| Unknown documents | forced into the nearest trained class | `unknown` is a candidate; out-of-catalogue pages stay out |
| Explanation | a score | the lines that prove the label, the runner-up and why not |
| Errors | silent | checked by extraction fit; corrections become retrieval examples |
| Layout changes (new vendor template) | often need retraining | text meaning is stable across templates |

A CNN is faster per page and still useful when the type set is fixed and the visual signal dominates (for example
ID card designs); the look signal keeps that strength inside the retrieval step instead of making it the decision.

## Improving it over time
- Send corrections to `POST /v1/feedback` (`{"document_id", "kind": "label", "payload": {"label": "credit_note"}}`).
  They are stored for review; add confirmed snippets to the type's `examples` in the catalog.
- Measure with the dataset: `python dataset/eval/score_classification.py --include-bundles` gives accuracy,
  per-label precision and recall (including `unknown`), the confusion matrix and split boundary scores.
