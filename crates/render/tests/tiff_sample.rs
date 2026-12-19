//! Decodes a real fax TIFF (CCITT G4) when DX_TIFF_SAMPLE points at one, and
//! checks the page comes out as dark text on white (photometric handled).
use dx_render::{PageSource, TiffSource};

#[test]
fn fax_tiff_decodes_upright() {
    let Ok(p) = std::env::var("DX_TIFF_SAMPLE") else {
        return;
    };
    let src = TiffSource::new(&std::fs::read(p).unwrap()).unwrap();
    assert!(src.page_count() >= 1);
    let r = src.render(1, 200.0).unwrap();
    let img = image::load_from_memory(&r.png).unwrap().to_luma8();
    let mean =
        img.pixels().map(|p| p.0[0] as f64).sum::<f64>() / (img.width() * img.height()) as f64;
    assert!(mean > 180.0, "page too dark ({mean:.0}): inverted?");
    assert!((r.page.width - 1664.0 * 72.0 / 200.0).abs() < 1.0);
}
