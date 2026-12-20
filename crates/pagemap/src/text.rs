use dx_contracts::{BlockKind, CarryOver, OpenTable, PageModel, PageText, Table};
use std::fmt::Write;

/// Writes the page text the extraction LLM reads.
///
/// Every line is prefixed with its id (`[B7.2]`), so the model can cite where a
/// value came from. Tables become markdown grids whose cells carry ids
/// (`[B9.r3c2]`). Page headers and footers are left out. Context carried from
/// the previous page (an open table's header, the last heading) is written
/// first, marked as context so it is never cited.
pub fn write_page_text(page: &PageModel, carry_in: Option<&CarryOver>) -> PageText {
    let mut out = String::new();
    if let Some(c) = carry_in
        && (c.last_heading.is_some() || c.open_table.is_some())
    {
        out.push_str("<context from previous page, do not cite>\n");
        if let Some(h) = &c.last_heading {
            let _ = writeln!(out, "Section: {h}");
        }
        if let Some(t) = &c.open_table {
            let _ = writeln!(
                out,
                "Open table continues, columns: {}",
                t.header.join(" | ")
            );
        }
        out.push_str("</context>\n\n");
    }
    let _ = writeln!(out, "# Page {}", page.number);
    // Page headers first and footers last. On business documents the "header"
    // often holds the sender's name and address, so it is never dropped.
    let headers = page
        .blocks
        .iter()
        .filter(|b| b.kind == BlockKind::PageHeader);
    let content = page.blocks.iter().filter(|b| !b.kind.is_furniture());
    let footers = page
        .blocks
        .iter()
        .filter(|b| b.kind == BlockKind::PageFooter);
    for b in headers
        .chain(content)
        .chain(footers)
        .filter(|b| !(b.kind.is_furniture() && is_page_number(&b.text())))
    {
        out.push('\n');
        match (&b.kind, &b.table) {
            (_, Some(t)) => write_table(&mut out, &b.id, t),
            (BlockKind::Figure, None) if b.lines.is_empty() => {
                let _ = writeln!(out, "[{}] (figure)", b.id);
            }
            _ => {
                let prefix = match b.kind {
                    BlockKind::Title => "# ",
                    BlockKind::Heading => "## ",
                    _ => "",
                };
                for l in &b.lines {
                    let _ = writeln!(out, "[{}] {prefix}{}", l.id, l.text);
                }
            }
        }
    }
    let approx_tokens = approx_tokens(&out);
    PageText {
        page: page.number,
        text: out,
        carry_over: carry_in.cloned(),
        approx_tokens,
    }
}

fn write_table(out: &mut String, block_id: &str, t: &Table) {
    let _ = writeln!(out, "[{block_id}] table {}x{}", t.rows, t.cols);
    for r in 0..t.rows {
        out.push('|');
        for c in 0..t.cols {
            match t.cells.iter().find(|x| x.row == r && x.col == c) {
                Some(cell) if !cell.text.trim().is_empty() => {
                    let _ = write!(
                        out,
                        " [{}] {} |",
                        cell.id,
                        cell.text.trim().replace('|', "/")
                    );
                }
                Some(_) | None => out.push_str("  |"),
            }
        }
        out.push('\n');
        if r == 0 && t.cells.iter().any(|x| x.row == 0 && x.header) {
            out.push('|');
            for _ in 0..t.cols {
                out.push_str("---|");
            }
            out.push('\n');
        }
    }
}

/// Rough token count (about 4 characters per token) used for budgeting.
pub fn approx_tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

/// What the next page needs to know: a table that runs off the bottom of this
/// page, and the last heading seen.
pub fn carry_out(page: &PageModel) -> CarryOver {
    let content: Vec<_> = page
        .blocks
        .iter()
        .filter(|b| !b.kind.is_furniture())
        .collect();
    let last_heading = content
        .iter()
        .rev()
        .find(|b| matches!(b.kind, BlockKind::Heading | BlockKind::Title))
        .map(|b| b.text());
    let open_table = content.last().and_then(|b| {
        let t = b.table.as_ref()?;
        let near_bottom = b.bbox.y1 > page.height * 0.85;
        (t.open_at_bottom || near_bottom).then(|| OpenTable {
            block_id: b.id.clone(),
            page: page.number,
            header: t.header_texts(),
        })
    });
    CarryOver {
        open_table,
        last_heading,
    }
}

/// "3", "- 3 -", "Page 3", "Page 3 of 7", "3/7": page furniture with nothing
/// to extract.
fn is_page_number(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    let t = t.trim_start_matches("page").trim();
    let mut digits = 0;
    for w in t.split(|c: char| c.is_whitespace() || c == '/' || c == '-') {
        if w.is_empty() || w == "of" {
            continue;
        }
        if !w.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        digits += 1;
    }
    (1..=2).contains(&digits)
}
