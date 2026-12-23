# The extraction pipeline, step by step

One page at a time, accuracy first, output always in the schema's shape.

## 1. Ingest
The format is read from the bytes (PDF, PNG, JPEG, TIFF including multi-page fax G4, WebP, BMP), never from the
name. Size and page limits apply. The content hash (`b3:…`) is the document id and part of every cache key.

## 2. Render and choose the text source
PDF pages are rendered by PDFium at `DX_RENDER_DPI` (200). The PDF's own text layer is used only when it passes the
**text-layer check**: at least 20 characters, under 5% unreadable characters (replacement or private-use code
points, which come from fonts without a Unicode map), and text spread over the page rather than a thin strip (a
scanned page with an OCR'd stamp). Otherwise the page goes to OCR. Images always go to OCR.

Images much taller than a sheet (long screenshots, photos joined together) are cut into pages at blank bands. A page
lying on its side or upside down is turned upright when `doc_ori.onnx` is in the OCR model folder; boxes then refer to
the turned page and a page warning says so.

## 3. OCR
PP-OCRv6 (detection + recognition; small by default, medium for the most accuracy) through `oar-ocr` on ONNX Runtime. Each recognised line becomes words with boxes in
page points and the line's confidence; word boxes come from the engine when available.

## 4. Layout (optional)
Docling Heron (RT-DETRv2) finds titles, headings, paragraphs, tables, key-value areas, headers and footers. Layout
is a hint: regions below 0.35 are ignored, and words that no region claims are kept and grouped by rules. Without
a layout model, blocks come from text geometry alone, which works well on clean digital pages.

## 5. Tables
Inside table regions, rows are visual lines (a wrapped description joins the row above) and columns are vertical
gaps present in at least 80% of rows. A header row is detected from text. A table touching the page bottom is
marked open and its header carries over to the next page.

Tables with printed grid lines are read from those lines first (`DX_RULED_TABLES`, on by default): each area the lines
enclose is a cell, so merged cells and text wrapped inside a cell stay together, also on tilted photos. Side-by-side
address boxes are read one box at a time. When the lines hold too few of the words, the word-gap method is used.

## 6. Page model and page text
Blocks get ids in reading order (`B7`), lines `B7.2`, cells `B9.r3c2`. Reading order is the model's when it gives
one, otherwise recursive XY-cut. Page headers and footers go last and are left out of the text. The page text the
LLM reads looks like:

```
<context from previous page, do not cite>
Section: Line items
Open table continues, columns: Description | Qty | Amount
</context>

# Page 2

[B1.1] ## Statement of account
[B2.1] Account: | 12345678 | Period: | 01/03/2026 - 31/03/2026
[B3] table 4x3
| [B3.r0c0] Date | [B3.r0c1] Description | [B3.r0c2] Amount |
|---|---|---|
| [B3.r1c0] 02/03 | [B3.r1c1] Salary ACME | [B3.r1c2] 4,210.00 |
```

` | ` marks a wide gap inside a line, which keeps labels next to their values.

## 7. Extract
Your schema is compiled into a **cited schema**: every leaf becomes `{"value": <type or null>, "src": [ids]}`, every
property is required and no others are allowed, and only keywords llama.cpp's grammar handles are kept (types,
enum, const, date formats). The LLM (Qwen3.5-4B by default, thinking off) is forced into it by grammar-constrained
decoding, at temperature 0, with log-probabilities on. The prompt is short and concrete: use only this page, cite
ids, null when absent, copy identifiers exactly, one entry per printed row, never cite the carried-over context.
Pages longer than `max_window_tokens` are split at block boundaries into overlapping windows; answers are merged
and differing values are marked.

## 8. Verify
For every value:
- **Normalise** by type and format: amounts (`1,234.56`, `1.234,56`, `1,23,456.00`, `(120.00)`, `S$-389.87`,
  `CHF 1'234.50`), dates (ISO, d/m/y, m/d/y, month names, ordinals; ambiguous day/month flagged), currencies
  (symbols and codes; `$` and `¥` flagged ambiguous), IBAN (mod-97 checked), phone, email, booleans, lists.
- **Ground**: does the cited text contain the value? Exact after normalising, numbers by value, dates by day, then
  fuzzy windows for OCR slips. If the citation is wrong, the whole page is searched and the best line is used (with
  a lower citation signal).
- **Validate** the whole object against the full schema (`jsonschema`, draft 2020-12). Optional values that break a
  constraint the grammar could not enforce (minimum, pattern, length) are set to null with the reason.
- **Rules** from `x-rules` run (see [workflows.md](workflows.md) for the language); a failed rule lowers the
  confidence of the fields it touches.
- **Score**: `0.40·grounding + 0.20·OCR confidence + 0.20·token probability + 0.10·layout score + 0.10·citation`,
  then ×0.7 per failed rule, ×0.85 if ambiguous, ×0.9 if windows disagreed, ×0.5 if normalisation failed, ×0.6 on a
  schema error; not-found values are capped at 0.3. A calibration map fitted on labelled data
  (`docextract eval calibrate`) turns this into a probability.

`"x-format": "gstin"` checks Indian GST numbers by layout and check character; look-alike characters are repaired only
where the position allows one reading, and a number that fails is kept but flagged.

## 9. Second look (accurate mode)
Fields below `review_threshold` (0.75) with a location, at most 6 crops per page, are cropped from the page image
with a margin, upscaled so small print is readable, and transcribed by a vision model (by default Qwen3.5-4B itself, which is natively multimodal; PaddleOCR-VL-1.6 can be set as a separate reader). The text
model then re-extracts just those fields from the transcription. Reconciliation:
- same value → confidence raised by noisy-OR (both readings would have to be wrong), method `text_and_reread`;
- different value that the transcription clearly supports while the first reading was weakly grounded → replaced,
  method `reread_override`, with the old value in `issues`;
- otherwise → the first value is kept, confidence lowered, and the disagreement noted.
Rules and schema are checked again afterwards.

### Pictures on the page
Stamps, signatures, logos, charts, photos and barcodes are returned in `graphics` (`DX_GRAPHICS`, on by default). Barcodes
are decoded in code; the vision model describes the rest in accurate mode, at most 8 per page.

## 10. Merge pages
Single values take the most confident non-null reading across pages (other pages' different values are flagged);
lists of rows are concatenated in page order and re-indexed; lists of scalars are united. Schema and rules run
once more on the whole document (rules like "lines add up to the total" span pages).

## 11. The result
`data` is the clean object in your schema's shape. `fields` has, per value: the printed text, page, block, line ids,
box, confidence, method, signals and issues. `needs_review` lists weak values and required values that are missing.
`validation` has the schema verdict and every rule. `partial` is true when a deadline stopped processing.

## Modes
- `accurate` (default): everything above.
- `quick`: no second look; weak fields go straight to `needs_review`. Classification may skip the LLM when every
  retrieval signal agrees by a wide margin and the type has no look-alikes.
