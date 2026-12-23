use super::*;

fn w(t: &str, x0: f32, y0: f32, x1: f32, y1: f32) -> Word {
    Word::new(t, BBox::new(x0, y0, x1, y1))
}

fn input(words: Vec<Word>, regions: Vec<Region>) -> PageMapInput {
    PageMapInput {
        document_id: "d1".into(),
        number: 1,
        width: 600.0,
        height: 800.0,
        words,
        regions,
        tables: vec![],
        text_source: TextSourceMix::Native,
        image_ref: None,
        carry_in: None,
    }
}

#[test]
fn groups_words_into_lines_left_to_right() {
    let lines = group_lines(vec![
        w("World", 60.0, 100.0, 100.0, 110.0),
        w("Hello", 10.0, 101.0, 50.0, 111.0),
        w("Next", 10.0, 130.0, 40.0, 140.0),
    ]);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text(), "Hello World");
    assert_eq!(lines[1].text(), "Next");
}

#[test]
fn wide_gap_marks_key_value() {
    let lines = group_lines(vec![
        w("Total", 10.0, 100.0, 40.0, 110.0),
        w("120.00", 400.0, 100.0, 440.0, 110.0),
    ]);
    assert_eq!(lines[0].text(), "Total | 120.00");
    assert!(lines[0].is_key_value());
}

#[test]
fn xy_cut_reads_columns_before_rows() {
    // Title across the top, then two columns.
    let boxes = vec![
        BBox::new(300.0, 100.0, 550.0, 400.0), // right column
        BBox::new(50.0, 20.0, 550.0, 60.0),    // title
        BBox::new(50.0, 100.0, 280.0, 400.0),  // left column
    ];
    assert_eq!(xy_cut_order(&boxes), vec![1, 2, 0]);
}

#[test]
fn every_word_survives_without_layout() {
    let words = vec![
        w("Invoice", 50.0, 100.0, 120.0, 120.0),
        w("No:", 50.0, 150.0, 80.0, 160.0),
        w("INV-7", 85.0, 150.0, 130.0, 160.0),
        w("1", 295.0, 780.0, 305.0, 790.0),
    ];
    let out = build(input(words, vec![]));
    let n: usize = out
        .page
        .blocks
        .iter()
        .map(|b| b.lines.iter().map(|l| l.words.len()).sum::<usize>())
        .sum();
    assert_eq!(n, 4);
    // Footer page number is furniture and is not in the LLM text.
    assert!(!out.text.text.contains("] 1\n"));
    assert!(out.text.text.contains("[B1.1]"));
    assert!(out.text.text.contains("No: INV-7"));
}

#[test]
fn ids_follow_reading_order_and_are_stable() {
    let words = vec![
        w("Left", 60.0, 110.0, 100.0, 120.0),
        w("Right", 310.0, 110.0, 350.0, 120.0),
    ];
    let regions = vec![
        Region {
            kind: BlockKind::Paragraph,
            bbox: BBox::new(300.0, 100.0, 550.0, 400.0),
            score: 0.9,
            order: None,
            label: None,
        },
        Region {
            kind: BlockKind::Paragraph,
            bbox: BBox::new(50.0, 100.0, 280.0, 400.0),
            score: 0.9,
            order: None,
            label: None,
        },
    ];
    let a = build(input(words.clone(), regions.clone()));
    let b = build(input(words, regions));
    assert_eq!(a.page.blocks[0].text(), "Left");
    assert_eq!(a.page.blocks[1].text(), "Right");
    assert_eq!(
        serde_json::to_string(&a.page).unwrap(),
        serde_json::to_string(&b.page).unwrap()
    );
}

#[test]
fn low_score_regions_are_ignored() {
    let words = vec![w("Text", 60.0, 110.0, 100.0, 120.0)];
    let regions = vec![Region {
        kind: BlockKind::Table,
        bbox: BBox::new(50.0, 100.0, 280.0, 400.0),
        score: 0.1,
        order: None,
        label: None,
    }];
    let out = build(input(words, regions));
    assert_eq!(out.page.blocks.len(), 1);
    assert_ne!(out.page.blocks[0].kind, BlockKind::Table);
}

#[test]
fn table_cells_get_ids_and_open_tables_carry_over() {
    let cells = vec![
        Cell {
            id: String::new(),
            row: 0,
            col: 0,
            rowspan: 1,
            colspan: 1,
            text: "Item".into(),
            bbox: BBox::new(50.0, 600.0, 200.0, 620.0),
            header: true,
        },
        Cell {
            id: String::new(),
            row: 0,
            col: 1,
            rowspan: 1,
            colspan: 1,
            text: "Qty".into(),
            bbox: BBox::new(200.0, 600.0, 300.0, 620.0),
            header: true,
        },
        Cell {
            id: String::new(),
            row: 1,
            col: 0,
            rowspan: 1,
            colspan: 1,
            text: "Bolt".into(),
            bbox: BBox::new(50.0, 620.0, 200.0, 640.0),
            header: false,
        },
        Cell {
            id: String::new(),
            row: 1,
            col: 1,
            rowspan: 1,
            colspan: 1,
            text: "4".into(),
            bbox: BBox::new(200.0, 620.0, 300.0, 640.0),
            header: false,
        },
    ];
    let table = Table {
        rows: 2,
        cols: 2,
        cells,
        open_at_bottom: true,
    };
    let mut inp = input(
        vec![
            w("Item", 55.0, 602.0, 90.0, 618.0),
            w("Qty", 205.0, 602.0, 230.0, 618.0),
        ],
        vec![Region {
            kind: BlockKind::Table,
            bbox: BBox::new(50.0, 600.0, 300.0, 760.0),
            score: 0.9,
            order: None,
            label: None,
        }],
    );
    inp.tables = vec![RegionTable { region: 0, table }];
    let out = build(inp);
    assert!(out.text.text.contains("[B1.r1c1] 4"));
    let open = out
        .carry_out
        .open_table
        .clone()
        .unwrap_or_else(|| panic!("{}", out.text.text));
    assert_eq!(open.header, vec!["Item".to_string(), "Qty".to_string()]);
}

#[test]
fn carry_in_is_written_as_context() {
    let mut inp = input(vec![w("x", 60.0, 110.0, 100.0, 120.0)], vec![]);
    inp.carry_in = Some(CarryOver {
        open_table: None,
        last_heading: Some("Line items".into()),
    });
    let out = build(inp);
    assert!(out.text.text.starts_with("<context from previous page"));
    assert!(out.text.text.contains("Section: Line items"));
}

#[test]
fn page_header_text_is_kept_and_page_numbers_are_not() {
    let words = vec![
        w("Acme", 50.0, 20.0, 100.0, 30.0),
        w("Ltd", 105.0, 20.0, 130.0, 30.0),
        w("Total", 50.0, 300.0, 90.0, 310.0),
        w("Page", 270.0, 780.0, 300.0, 790.0),
        w("1", 305.0, 780.0, 310.0, 790.0),
    ];
    let regions = vec![
        Region {
            kind: BlockKind::PageHeader,
            bbox: BBox::new(40.0, 10.0, 200.0, 40.0),
            score: 0.9,
            order: Some(0),
            label: None,
        },
        Region {
            kind: BlockKind::Paragraph,
            bbox: BBox::new(40.0, 290.0, 200.0, 320.0),
            score: 0.9,
            order: Some(1),
            label: None,
        },
        Region {
            kind: BlockKind::PageFooter,
            bbox: BBox::new(260.0, 770.0, 320.0, 795.0),
            score: 0.9,
            order: Some(2),
            label: None,
        },
    ];
    let text = build(input(words, regions)).text.text;
    let acme = text.find("Acme Ltd").expect("header written");
    assert!(acme < text.find("Total").unwrap(), "header comes first");
    assert!(!text.contains("] Page 1"), "{text}");
}

#[test]
fn nested_table_regions_are_written_once() {
    let words = vec![
        w("Tax", 55.0, 102.0, 80.0, 112.0),
        w("6.00", 205.0, 102.0, 230.0, 112.0),
    ];
    let cell = |col: u32, text: &str, x0: f32, x1: f32| Cell {
        id: String::new(),
        row: 0,
        col,
        rowspan: 1,
        colspan: 1,
        text: text.into(),
        bbox: BBox::new(x0, 100.0, x1, 115.0),
        header: false,
    };
    let table = |rows: u32| Table {
        rows,
        cols: 2,
        cells: vec![cell(0, "Tax", 50.0, 200.0), cell(1, "6.00", 200.0, 300.0)],
        open_at_bottom: false,
    };
    let mut inp = input(
        words,
        vec![
            Region {
                kind: BlockKind::Table,
                bbox: BBox::new(50.0, 100.0, 300.0, 120.0),
                score: 0.95,
                order: None,
                label: None,
            },
            Region {
                kind: BlockKind::Table,
                bbox: BBox::new(50.0, 100.0, 300.0, 200.0),
                score: 0.9,
                order: None,
                label: None,
            },
            Region {
                kind: BlockKind::Paragraph,
                bbox: BBox::new(50.0, 100.0, 300.0, 115.0),
                score: 0.9,
                order: None,
                label: None,
            },
        ],
    );
    inp.tables = vec![
        RegionTable {
            region: 0,
            table: table(1),
        },
        RegionTable {
            region: 1,
            table: table(4),
        },
    ];
    let out = build(inp);
    let tables: Vec<_> = out
        .page
        .blocks
        .iter()
        .filter(|b| b.table.is_some())
        .collect();
    assert_eq!(tables.len(), 1, "the inner table is dropped");
    assert_eq!(tables[0].table.as_ref().unwrap().rows, 4);
    // The words sit in the table, not in a second text block.
    assert_eq!(out.page.blocks.len(), 1);
}

#[test]
fn words_a_table_left_out_stay_as_text() {
    let words = vec![
        w("Tax", 55.0, 102.0, 80.0, 112.0),
        w("Note", 55.0, 150.0, 90.0, 160.0),
    ];
    let mut inp = input(
        words,
        vec![Region {
            kind: BlockKind::Table,
            bbox: BBox::new(50.0, 100.0, 300.0, 200.0),
            score: 0.9,
            order: None,
            label: None,
        }],
    );
    inp.tables = vec![RegionTable {
        region: 0,
        table: Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                id: String::new(),
                row: 0,
                col: 0,
                rowspan: 1,
                colspan: 1,
                text: "Tax".into(),
                bbox: BBox::new(50.0, 100.0, 300.0, 115.0),
                header: false,
            }],
            open_at_bottom: false,
        },
    }];
    let text = build(inp).text.text;
    assert!(text.contains("Tax"));
    assert!(text.contains("] Note"), "{text}");
}
