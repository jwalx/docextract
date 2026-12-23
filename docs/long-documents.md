# Long documents (500 to 1000 pages)

Not tested at this size. This page reads the code and scales up what was
measured on 10- and 50-page statements
([evaluation.md](evaluation.md#three-50-page-statements-at-once-23-december-2026)).
The numbers below are estimates.

## What happens today

| Limit | Default | At 500 to 1000 pages |
|---|---|---|
| Pages per document (`DX_MAX_PAGES`) | 200 | refused before any work |
| File size (`DX_MAX_BYTES`) | 50 MB | refused: the 50-page scans were 18 to 34 MB, so 1000 scanned pages are about 350 to 700 MB |
| Time per document (`DX_DOCUMENT_TIMEOUT_SECS`) | 1 hour | returns `partial` with the pages read so far |

All three are settings, so they can be raised without code changes. Raising
them is not enough, for the reasons below.

## What would break or strain

- **Time.** A statement page has about 45 rows, and the model writes about 210
  tokens a row. 1000 pages is about 9 million output tokens: roughly 6 to 10
  hours on one 12 GB card at 250 to 400 tokens a second, and 3 to 5 hours for
  500 pages. One document is one job on one worker, so a second card does not
  help that document.
- **Memory.** Each page's prepared result, including its page image (about
  2.5 MB at 200 dpi), is kept until the whole document is done. That is about
  1.2 GB for 500 scanned pages and 2.5 GB for 1000, per document, on top of the
  models.
- **Result size.** About 2 KB of JSON per row (values, boxes, confidence), so
  about 45 MB for 500 pages and 90 MB for 1000, returned in one response and
  stored in the job store.
- **Several long documents at once.** They share the card. Three 50-page
  statements are about 1.5 million output tokens, so about 1 to 1.6 hours
  together on one 12 GB card, and each one can pass the one-hour limit and
  come back `partial`. Raise `DX_DOCUMENT_TIMEOUT_SECS` for statements, or
  batch them.
- **Joining.** Lists are joined in page order, so 45,000 rows come back in
  order. That part scales.
- **Totals.** A single value such as the closing balance takes the most
  confident answer across pages. With hundreds of pages there are more chances
  for one page's running balance to win over the printed summary. No balance
  check catches it today.
- **Restarts.** Pages done so far are not saved. If a node stops during a
  6-hour job, the job is queued again (after the timeout plus 5 minutes) and
  starts from page 1.

## What would make it work

1. Split a long document into batches of about 50 pages, run the batches as
   separate jobs across cards, and join them, with the totals taken from the
   summary page.
2. Free each page's image once the page is done, and keep only its result.
3. Write long results to a file in pieces instead of one JSON response.
4. Cite each table row once instead of each value, which should cut the
   model's output for statements by about half.
5. Check that the closing balance equals the opening balance plus money in
   minus money out, and equals the last row's balance, and flag it when not.
