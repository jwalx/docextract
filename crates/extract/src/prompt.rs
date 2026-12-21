use crate::TypeHint;

/// Instructions for the extraction model. Kept short: small models follow
/// short, concrete rules better than long ones.
pub const SYSTEM_PROMPT: &str = "You extract data from one page of a document into JSON.
Rules:
1. Use only what is printed on this page. Never guess, compute or fill in typical values.
2. For every field give `value` and `src`: the ids in square brackets (like B7.2 or B9.r3c2) of the lines or table cells the value comes from.
3. If a field is not on this page, set value to null and src to [].
4. Copy identifiers, names and codes exactly as printed. Give numbers as numbers without currency symbols or thousands separators. Give dates as printed if unsure of the order, otherwise as YYYY-MM-DD.
5. For lists such as line items, add one entry per row printed on this page, in order. Skip header, subtotal and total rows.
6. Text inside <context> is from the previous page: use it to understand the page, but do not cite it or extract from it.
7. Write the JSON compactly on one line, with no indentation or line breaks.";

/// The user message for one page or window.
pub fn user_prompt(
    hint: &TypeHint,
    field_guide: &str,
    page_text: &str,
    note: Option<&str>,
) -> String {
    let mut s = String::with_capacity(page_text.len() + field_guide.len() + 256);
    if !hint.name.is_empty() {
        s.push_str(&format!("Document type: {}", hint.name));
        if let Some(d) = &hint.description {
            s.push_str(&format!(" ({d})"));
        }
        s.push_str("\n\n");
    }
    s.push_str("Fields:\n");
    s.push_str(field_guide);
    s.push('\n');
    if let Some(n) = note {
        s.push_str(n);
        s.push_str("\n\n");
    }
    s.push_str("Page:\n");
    s.push_str(page_text);
    s
}
