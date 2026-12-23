//! Shows the cells found from printed lines, for saved page JSON
//! (`docextract pages --json`) and the page image as binary PGM.
use dx_contracts::{BlockKind, PageModel, Word};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let page: PageModel = serde_json::from_slice(&std::fs::read(&a[1]).unwrap()).unwrap();
    let pgm = std::fs::read(&a[2]).unwrap();
    let mut it = pgm.splitn(4, |b| *b == b'\n').skip(1);
    let size = String::from_utf8(it.next().unwrap().to_vec()).unwrap();
    let mut n = size.split(' ').map(|x| x.parse::<usize>().unwrap());
    let (width, height) = (n.next().unwrap(), n.next().unwrap());
    let data = &pgm[pgm.len() - width * height..];
    let words: Vec<Word> = page
        .blocks
        .iter()
        .flat_map(|b| b.lines.iter().flat_map(|l| l.words.iter().cloned()))
        .collect();
    for b in page.blocks.iter().filter(|b| b.kind == BlockKind::Table) {
        let g = dx_tables::Gray {
            data,
            width,
            height,
        };
        let t = std::time::Instant::now();
        let r = dx_tables::ruled_table(g, page.width / width as f32, &words, &b.bbox, page.height);
        let ms = t.elapsed().as_millis();
        match r {
            None => println!("{} {} lines: none ({ms} ms)", b.id, b.lines.len()),
            Some(t) => {
                println!(
                    "{} {} lines: {}x{} ({ms} ms)",
                    b.id,
                    b.lines.len(),
                    t.rows,
                    t.cols
                );
                for c in &t.cells {
                    println!(
                        "  r{}c{} {}x{} {}",
                        c.row, c.col, c.rowspan, c.colspan, c.text
                    );
                }
            }
        }
    }
}
