//! Graphics: what a page shows besides text, as structured JSON.
//!
//! [`candidates`] picks the places to look at: the layout model's picture,
//! chart and seal regions, and the space around a printed signature label
//! (layout models have no signature class). [`decode_barcode`] reads QR,
//! PDF417 and other codes exactly, without a model. Everything else is named
//! and read by the vision model from a crop: the words in a stamp, whether a
//! signature is really there, and a chart's data points.

use dx_contracts::*;
use dx_llm::{ChatModel, ChatRequest, Message, parse_json_reply};
use serde_json::{Value, json};
use std::sync::Arc;

/// Vision calls allowed per page.
pub const MAX_VISION_CALLS: usize = 8;

/// A place on the page to look at.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub bbox: BBox,
    /// What the layout model or the label suggests.
    pub hint: GraphicKind,
    pub score: f32,
}

fn hint_for(label: &str) -> Option<GraphicKind> {
    Some(match label {
        "seal" => GraphicKind::Stamp,
        "chart" => GraphicKind::Chart,
        "header_image" | "footer_image" => GraphicKind::Logo,
        "image" | "picture" | "figure" => GraphicKind::Other,
        _ => return None,
    })
}

/// Does this line label a place to sign?
fn is_signature_label(text: &str) -> bool {
    let t = text.to_lowercase();
    t.chars().count() < 90 && (t.contains("signature") || t.contains("signatory"))
}

/// Where to look: graphic regions first, then signature labels no region
/// already covers.
pub fn candidates(regions: &[Region], page: &PageModel, min_score: f32) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for r in regions.iter().filter(|r| r.score >= min_score) {
        let Some(hint) = r.label.as_deref().and_then(hint_for) else {
            continue;
        };
        if out.iter().any(|c| c.bbox.iou(&r.bbox) > 0.6) {
            continue;
        }
        out.push(Candidate {
            bbox: r.bbox,
            hint,
            score: r.score,
        });
    }
    let lines = page.blocks.iter().flat_map(|b| b.lines.iter());
    for l in lines.filter(|l| is_signature_label(&l.text)) {
        let h = l.bbox.height().max(6.0);
        // People sign above, beside or just below the label.
        let area = BBox::new(
            (l.bbox.x0 - h).max(0.0),
            (l.bbox.y0 - 5.0 * h).max(0.0),
            (l.bbox.x1 + 14.0 * h).min(page.width),
            (l.bbox.y1 + 3.0 * h).min(page.height),
        );
        let seen = out
            .iter()
            .any(|c| c.hint == GraphicKind::Signature && c.bbox.iou(&area) > 0.4);
        if !seen {
            out.push(Candidate {
                bbox: area,
                hint: GraphicKind::Signature,
                score: 0.5,
            });
        }
    }
    out
}

/// Reads a barcode or QR code from a crop of the page. Small print is
/// enlarged; returns the symbology and the text.
pub fn decode_barcode(
    page: &image::DynamicImage,
    bbox: &BBox,
    px_per_pt: f32,
) -> Option<(String, String)> {
    let m = 4.0;
    let x0 = ((bbox.x0 - m) * px_per_pt).max(0.0) as u32;
    let y0 = ((bbox.y0 - m) * px_per_pt).max(0.0) as u32;
    let x1 = (((bbox.x1 + m) * px_per_pt) as u32).min(page.width());
    let y1 = (((bbox.y1 + m) * px_per_pt) as u32).min(page.height());
    if x1 <= x0 + 8 || y1 <= y0 + 8 {
        return None;
    }
    let crop = page.crop_imm(x0, y0, x1 - x0, y1 - y0).grayscale();
    for scale in [1u32, 2, 3] {
        let (w, h) = (crop.width() * scale, crop.height() * scale);
        if w.max(h) > 3000 {
            break;
        }
        let img = if scale == 1 {
            crop.clone()
        } else {
            crop.resize_exact(w, h, image::imageops::FilterType::CatmullRom)
        };
        if let Ok(r) = rxing::helpers::detect_in_luma(img.to_luma8().into_raw(), w, h, None) {
            let text = r.getText().trim().to_string();
            if !text.is_empty() {
                return Some((r.getBarcodeFormat().to_string(), text));
            }
        }
    }
    None
}

const PROMPT: &str = "This is a small piece cut out of a scanned document. Say what the main graphic in it is and read it.
kind: stamp (inked rubber stamp or seal), signature (handwritten signature or initials), logo, chart (graph with data), photo (picture of a person or thing), barcode (barcode or QR code), diagram, or none when there is only printed text, lines or empty space.
text: the words in the stamp, logo or diagram exactly as printed, or null. Do not include printed text outside the graphic. Never guess letters you cannot read.
signed: true only when there is handwriting that signs the document, also inside a stamp.
chart: for a chart only, its title, axis labels and every data point; otherwise null. Give values only when they are printed or can be read off the axis.";

fn reply_schema() -> Value {
    let s = json!({"type": ["string", "null"]});
    json!({
        "type": "object",
        "properties": {
            "kind": {"type": "string", "enum": ["stamp", "signature", "logo", "chart", "photo", "barcode", "diagram", "none"]},
            "text": s,
            "signed": {"type": "boolean"},
            "chart": {"anyOf": [{"type": "null"}, {
                "type": "object",
                "properties": {
                    "chart_type": s, "title": s, "x_label": s, "y_label": s,
                    "series": {"type": "array", "maxItems": 12, "items": {
                        "type": "object",
                        "properties": {
                            "name": s,
                            "points": {"type": "array", "maxItems": 60, "items": {
                                "type": "object",
                                "properties": {"label": s, "value": {"type": ["number", "null"]}},
                                "required": ["label", "value"], "additionalProperties": false
                            }}
                        },
                        "required": ["name", "points"], "additionalProperties": false
                    }}
                },
                "required": ["chart_type", "title", "x_label", "y_label", "series"],
                "additionalProperties": false
            }]}
        },
        "required": ["kind", "text", "signed", "chart"],
        "additionalProperties": false
    })
}

/// Names and reads every candidate. Barcodes come first and need no model;
/// without a vision model the rest keeps the layout model's own name, and
/// signature labels (which prove nothing by themselves) are left out.
pub async fn read_graphics(
    page_number: u32,
    page_png: &[u8],
    px_per_pt: f32,
    cands: Vec<Candidate>,
    vision: Option<&Arc<dyn ChatModel>>,
    ctx: &StageCtx,
) -> StageResult<(Vec<Graphic>, Vec<String>)> {
    let mut out: Vec<Graphic> = Vec::new();
    let mut warnings = Vec::new();
    if cands.is_empty() {
        return Ok((out, warnings));
    }
    let img = image::load_from_memory(page_png)
        .map_err(|e| StageError::InvalidInput(format!("page image: {e}")))?;
    let mut calls = 0;
    for c in cands {
        ctx.check()?;
        let mut g = Graphic {
            id: String::new(),
            page: page_number,
            kind: c.hint,
            bbox: c.bbox,
            confidence: c.score,
            text: None,
            signed: None,
            code_format: None,
            chart: None,
        };
        if c.hint != GraphicKind::Signature
            && let Some((format, text)) = decode_barcode(&img, &c.bbox, px_per_pt)
        {
            g.kind = GraphicKind::Barcode;
            g.code_format = Some(format);
            g.text = Some(text);
            g.confidence = 1.0;
            out.push(g);
            continue;
        }
        match vision {
            Some(v) if calls < MAX_VISION_CALLS => {
                calls += 1;
                let png = dx_reread::crop_png(&img, &c.bbox, px_per_pt, 4.0, 384)?;
                let req = ChatRequest::new(
                    "graphics",
                    vec![Message::user_with_image(PROMPT, "image/png", png)],
                )
                .with_schema(reply_schema())
                .with_max_tokens(1500);
                let reply = match v.chat(req, ctx).await {
                    Ok(r) => parse_json_reply(&r.content),
                    Err(StageError::Cancelled) => return Err(StageError::Cancelled),
                    Err(e) => Err(e),
                };
                match reply {
                    Ok(r) => {
                        if !apply_reply(&mut g, &r) {
                            continue;
                        }
                    }
                    Err(e) => {
                        warnings.push(format!("a graphic could not be read: {e}"));
                        if c.hint == GraphicKind::Signature {
                            continue;
                        }
                    }
                }
            }
            Some(_) => {
                warnings.push(format!(
                    "more than {MAX_VISION_CALLS} graphics on the page: the rest were not read"
                ));
                break;
            }
            None if c.hint == GraphicKind::Signature => continue,
            None => {}
        }
        // The area around a signature label often holds a stamp that was
        // already found as a region.
        let twice = out
            .iter_mut()
            .find(|o| o.kind == g.kind && overlap(&o.bbox, &g.bbox) > 0.5);
        match twice {
            Some(o) => {
                if g.signed == Some(true) {
                    o.signed = Some(true);
                }
            }
            None => out.push(g),
        }
    }
    for (i, g) in out.iter_mut().enumerate() {
        g.id = format!("G{}", i + 1);
    }
    Ok((out, warnings))
}

/// Share of the smaller box that lies inside the other.
fn overlap(a: &BBox, b: &BBox) -> f32 {
    a.covered_by(b).max(b.covered_by(a))
}

/// Writes the model's answer onto the graphic. False: nothing is there.
fn apply_reply(g: &mut Graphic, r: &Value) -> bool {
    let signed = r["signed"].as_bool().unwrap_or(false);
    g.kind = match r["kind"].as_str().unwrap_or("none") {
        "stamp" => GraphicKind::Stamp,
        "signature" => GraphicKind::Signature,
        "logo" => GraphicKind::Logo,
        "chart" => GraphicKind::Chart,
        "photo" => GraphicKind::Photo,
        "barcode" => GraphicKind::Barcode,
        "diagram" => GraphicKind::Diagram,
        _ => return false,
    };
    // A label alone is no signature.
    if g.kind == GraphicKind::Signature && !signed {
        return false;
    }
    if matches!(g.kind, GraphicKind::Stamp | GraphicKind::Signature) {
        g.signed = Some(signed);
    }
    // An unreadable code must not come back as invented text.
    if g.kind == GraphicKind::Barcode {
        return true;
    }
    g.text = r["text"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    if g.kind == GraphicKind::Chart && r["chart"].is_object() {
        g.chart = Some(r["chart"].clone());
    }
    true
}

#[cfg(test)]
mod tests;
