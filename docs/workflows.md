# Workflows and cases

A workflow says which documents a case needs (slots), which values they must share (links) and which conditions
must hold (rules). The five in `workflows/` cover KYC onboarding, a supplier three-way match, a medical claim, an
export shipment and a loan application.

```yaml
id: supplier_payment
name: Supplier payment (three-way match)
documents:
  - {slot: purchase_order, types: [purchase_order], required: true, count: '1'}
  - {slot: invoice, types: [invoice], required: true, count: '1'}
  - {slot: grn, types: [goods_received_note], required: false, count: 0..1}
links:
  - concept: po_number
    kind: identifier
    fields: [purchase_order.po_number, invoice.po_reference, grn.po_reference]
  - concept: order_total
    kind: amount
    tolerance: 0.5%
    fields: [purchase_order.total, invoice.total]
  - concept: holder_name
    kind: person
    fields:
      - join: [identity.given_names, identity.surname]   # a value printed in parts
      - bank_statement.account_holder_name
  - concept: items
    kind: table
    fields: [purchase_order.line_items, invoice.line_items]
    key: {purchase_order: description, invoice: description}
    compare:
      quantity: {purchase_order: quantity, invoice: quantity}
rules:
  - id: invoice_within_po_total
    expr: invoice.total <= purchase_order.total * 1.02
  - id: invoice_after_order
    expr: d(invoice.invoice_date) >= d(purchase_order.order_date)
```

Field paths are `slot.path`; `a.b`, `items[0].amount` and `items/0/amount` all work.

## Comparison kinds

| Kind | Normalisation | Match / partial / mismatch |
|---|---|---|
| `identifier` | spaces and `- . /` removed, upper case | equal; look-alike characters O/0, I/1, S/5 folded = match with a warning |
| `identifier_set` | as identifier, as a set | same set |
| `organisation` | legal suffixes (Ltd, Limited, Pvt, GmbH, Inc, …) and `&` | token-sorted similarity ≥ 0.95 / ≥ 0.85 |
| `person` | "Surname, Given" reordered, accents, name parts sorted | equal; initials = match; a missing part = partial |
| `date` | parsed to a day | within `tolerance` days |
| `amount` | parsed number; currency compared | within tolerance (`0.01` or `0.5%`); different currencies = not comparable |
| `quantity` | parsed number | within tolerance (default exact) |
| `address` | abbreviations (Rd, St, Ave…) expanded | house number must agree; similarity ≥ 0.9 / ≥ 0.75 |
| `text` | lower case, punctuation removed | equal / token-sorted similarity ≥ 0.9 |
| `table` | rows matched on `key` | `compare` columns per row; missing rows flagged |

A link's status is the worst pair: `mismatch` > `missing` > `not_comparable` > `partial_match` > `match`. With three
or more values, `disagreeing_documents` names the odd one out. A field that a document's schema does not have is not
compared. Severity defaults to high for identifiers, amounts, quantities, dates and tables and low for names and
addresses; `severity:` overrides it. `confirmed: false` means a value involved was read with confidence below 0.75,
so the flag may come from a reading error rather than the documents.

## Case status
- `incomplete`: a required slot is empty;
- `needs_review`: a mismatch, missing or not-comparable value, a failed rule, or an unknown or unexpected document;
- `complete`: otherwise (a partial match alone keeps a case complete).

This logic reproduces the test dataset's reference implementation exactly on its gold data: 130/130 case statuses,
958/958 flags, 312/312 rules (`docextract eval cases`, also run in CI).

## Rule language
Rules are small, safe expressions over `{<slot>: data, <slot>_all: [data, …], case_date}` (in a workflow) or the
document's data (in a schema's `x-rules`). There are no loops, no side effects and no access outside the data.

| | |
|---|---|
| Values | numbers, `'text'`, `true`, `false`, `null`, paths `slot.field`, `items[0].amount` |
| Lists | `items[].amount` (every item's amount), `items[]` (the items) |
| Operators | `+ - * /`, `== != < <= > >=` (numbers compare within the rule's `tolerance`, default 0.005), `&& || !` |
| Functions | `sum`, `count`, `min`, `max`, `abs`, `round(x[, digits])`, `exists`, `len`, `lower`, `upper`, `d(date)` (a date as ISO, so dates compare), `days(a, b)` (days from a to b), `all_found(xs, ys, tol)` (every number in xs appears in ys) |

A rule that needs a missing value is not failed: it reports `passed: null` with `error: "missing value"`, because the
missing value is already reported on its own.

```yaml
x-rules:
  - id: lines_add_up
    expr: abs(sum(line_items[].amount) - subtotal) <= 0.01
    message: Line amounts should add up to the subtotal
```
