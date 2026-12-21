//! Straightens scanned pages that were fed in at a slant, before layout and
//! OCR. Rows of a tilted table otherwise mix values from neighbouring rows.

use dx_contracts::{StageError, StageResult};
use image::{GrayImage, Rgb, RgbImage};
use std::io::Cursor;

/// Smallest tilt worth correcting, in degrees.
pub const MIN_ANGLE: f32 = 0.3;
/// Largest tilt searched, in degrees.
pub const MAX_ANGLE: f32 = 8.0;

/// The slope of the text lines, in degrees (positive: lines fall to the
/// right in image coordinates). Projection profile: the angle at which the
/// dark pixels pile into the sharpest rows.
pub fn estimate_angle(gray: &GrayImage) -> f32 {
    // Work on a small copy: about 1000 px wide is plenty for the angle.
    let scale = (1000.0 / gray.width() as f32).min(1.0);
    let small = if scale < 1.0 {
        image::imageops::resize(
            gray,
            (gray.width() as f32 * scale) as u32,
            (gray.height() as f32 * scale) as u32,
            image::imageops::FilterType::Triangle,
        )
    } else {
        gray.clone()
    };
    let (w, h) = small.dimensions();
    let pts: Vec<(f32, f32)> = small
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[0] < 128)
        .map(|(x, y, _)| (x as f32 - w as f32 / 2.0, y as f32))
        .collect();
    if pts.len() < 200 {
        return 0.0;
    }
    let score = |deg: f32| -> f64 {
        let t = deg.to_radians().tan();
        let pad = (w as f32 * t.abs()) as i64 + 2;
        let mut bins = vec![0u32; (h as i64 + 2 * pad) as usize];
        for &(x, y) in &pts {
            let yy = (y - x * t).round() as i64 + pad;
            if yy >= 0 && (yy as usize) < bins.len() {
                bins[yy as usize] += 1;
            }
        }
        bins.iter().map(|&b| (b as f64) * (b as f64)).sum()
    };
    let best = |from: f32, to: f32, step: f32| -> f32 {
        let mut a = from;
        let (mut best_a, mut best_s) = (0.0, f64::MIN);
        while a <= to + 1e-6 {
            let s = score(a);
            if s > best_s {
                best_s = s;
                best_a = a;
            }
            a += step;
        }
        best_a
    };
    let coarse = best(-MAX_ANGLE, MAX_ANGLE, 0.25);
    best(coarse - 0.25, coarse + 0.25, 0.05)
}

/// Rotates the image so lines with slope `deg` come out level. Same size,
/// rotated about the centre, so page coordinates keep their meaning; corners
/// are filled white. Bilinear sampling.
pub fn rotate(img: &RgbImage, deg: f32) -> RgbImage {
    let (w, h) = img.dimensions();
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let (s, c) = deg.to_radians().sin_cos();
    let mut out = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
    for (x, y, px) in out.enumerate_pixels_mut() {
        let dx = x as f32 + 0.5 - cx;
        let dy = y as f32 + 0.5 - cy;
        let sx = cx + dx * c - dy * s - 0.5;
        let sy = cy + dx * s + dy * c - 0.5;
        if sx < 0.0 || sy < 0.0 || sx >= (w - 1) as f32 || sy >= (h - 1) as f32 {
            continue;
        }
        let (x0, y0) = (sx.floor() as u32, sy.floor() as u32);
        let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
        let p = |xx: u32, yy: u32| img.get_pixel(xx, yy).0;
        let (a, b, cc, d) = (p(x0, y0), p(x0 + 1, y0), p(x0, y0 + 1), p(x0 + 1, y0 + 1));
        for k in 0..3 {
            let top = a[k] as f32 * (1.0 - fx) + b[k] as f32 * fx;
            let bot = cc[k] as f32 * (1.0 - fx) + d[k] as f32 * fx;
            px.0[k] = (top * (1.0 - fy) + bot * fy).round() as u8;
        }
    }
    out
}

fn decode(png: &[u8]) -> StageResult<RgbImage> {
    Ok(image::load_from_memory(png)
        .map_err(|e| StageError::Internal(format!("page image: {e}")))?
        .to_rgb8())
}

fn encode(img: RgbImage) -> StageResult<Vec<u8>> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| StageError::Internal(e.to_string()))?;
    Ok(out)
}

/// Straightens a page image. Returns the image (unchanged when the tilt is
/// under `MIN_ANGLE`) and the angle that was corrected.
pub fn deskew_png(png: Vec<u8>) -> StageResult<(Vec<u8>, f32)> {
    let img = decode(&png)?;
    let angle = estimate_angle(&image::DynamicImage::ImageRgb8(img.clone()).to_luma8());
    if angle.abs() < MIN_ANGLE {
        return Ok((png, 0.0));
    }
    Ok((encode(rotate(&img, angle))?, angle))
}

/// Applies a known correction (from the page render) to another render of
/// the same page, such as the sharper one crops come from.
pub fn rotate_png(png: Vec<u8>, angle: f32) -> StageResult<Vec<u8>> {
    if angle == 0.0 {
        return Ok(png);
    }
    encode(rotate(&decode(&png)?, angle))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text-like dark bars at a slope of `deg`.
    fn lines(deg: f32) -> RgbImage {
        let (w, h) = (800u32, 600u32);
        let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
        let t = deg.to_radians().tan();
        for row in 0..12 {
            let y0 = 60.0 + row as f32 * 40.0;
            for x in 100..700u32 {
                if (x / 9) % 5 == 4 {
                    continue; // word gaps
                }
                let y = y0 + (x as f32 - 400.0) * t;
                for dy in 0..8 {
                    let yy = (y + dy as f32) as u32;
                    if yy < h {
                        img.put_pixel(x, yy, Rgb([0, 0, 0]));
                    }
                }
            }
        }
        img
    }

    fn gray(img: &RgbImage) -> GrayImage {
        image::DynamicImage::ImageRgb8(img.clone()).to_luma8()
    }

    #[test]
    fn finds_and_removes_the_tilt() {
        for deg in [-3.0f32, -1.2, 2.5] {
            let img = lines(deg);
            let a = estimate_angle(&gray(&img));
            assert!((a - deg).abs() < 0.15, "estimated {a} for {deg}");
            let straight = rotate(&img, a);
            let left = estimate_angle(&gray(&straight));
            assert!(left.abs() < 0.15, "left {left} after correcting {deg}");
        }
    }

    #[test]
    fn a_straight_page_is_left_alone() {
        assert!(estimate_angle(&gray(&lines(0.0))).abs() < MIN_ANGLE);
    }
}
