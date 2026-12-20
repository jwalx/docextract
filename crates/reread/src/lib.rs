//! Reread: a second, independent look at weak fields.
//!
//! For each field below the review threshold (at most `max_crops` per page),
//! the region around its source is cropped from the page image at high
//! resolution, a small vision-language model transcribes the crop, and the
//! text model re-extracts just those fields from the transcription. The two
//! reads are then reconciled: agreement raises confidence (both would have to
//! be wrong), a clear correction replaces the value, and a disagreement the
//! evidence cannot settle keeps the text value and goes to review.

use dx_contracts::*;
use dx_llm::{ChatModel, ChatRequest, Message, parse_json_reply};
use dx_schema::{CompiledSchema, Leaf, set_at};
use dx_verify::confidence::agree;
use dx_verify::ground::match_score;
use dx_verify::normalize::{DateOrder, normalize};
use image::GenericImageView;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::Cursor;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RereadConfig {
    pub max_crops: usize,
    /// Margin around the field's box, in points.
    pub margin_pt: f32,
    /// Crops are upscaled so their shorter side is at least this many pixels.
    pub min_side_px: u32,
    /// Confidence given to a value only the second look found.
    pub override_confidence: f32,
    #[serde(default)]
    pub date_order: DateOrder,
}

impl Default for RereadConfig {
    fn default() -> Self {
        Self {
            max_crops: 6,
            margin_pt: 12.0,
            min_side_px: 384,
            override_confidence: 0.8,
            date_order: DateOrder::DayFirst,
        }
    }
}

/// The page image the crops come from.
#[derive(Debug, Clone)]
pub struct PageRaster {
    /// PNG or JPEG bytes.
    pub bytes: Vec<u8>,
    /// Pixels per point (dpi / 72).
    pub scale: f32,
    /// Layout regions of the page, in points. A weak field is read from the
    /// whole region that holds it (so the reader sees its label and
    /// neighbours), unless the region is too large to read well at once.
    pub regions: Vec<BBox>,
}

/// What the second look did to one field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RereadOutcome {
    pub path: String,
    pub method: Method,
    pub transcription: String,
    pub reread_value: Value,
}

pub struct Rereader {
    vision: Arc<dyn ChatModel>,
    text: Arc<dyn ChatModel>,
    cfg: RereadConfig,
}

impl Rereader {
    pub fn new(vision: Arc<dyn ChatModel>, text: Arc<dyn ChatModel>, cfg: RereadConfig) -> Self {
        Self { vision, text, cfg }
    }

    /// Re-reads weak fields of a page result in place.
    pub async fn reread(
        &self,
        result: &mut PageResult,
        weak: &[String],
        raster: &PageRaster,
        schema: &CompiledSchema,
        ctx: &StageCtx,
    ) -> StageResult<Vec<RereadOutcome>> {
        let img = image::load_from_memory(&raster.bytes)
            .map_err(|e| StageError::InvalidInput(format!("page image: {e}")))?;
        let mut outcomes = Vec::new();
        // One crop per region: fields sharing a box are read together.
        let mut groups: Vec<(BBox, Vec<String>)> = Vec::new();
        for path in weak {
            let Some(f) = result.fields.get(path) else {
                continue;
            };
            let Some(fb) = f.bbox else { continue };
            let (cx, cy) = fb.center();
            let b = raster
                .regions
                .iter()
                .filter(|r| r.contains_point(cx, cy) && r.area() <= REGION_MAX_AREA_PT2)
                .min_by(|a, b| a.area().total_cmp(&b.area()))
                .copied()
                .unwrap_or(fb);
            match groups.iter_mut().find(|(gb, _)| gb.iou(&b) > 0.5) {
                Some((gb, ps)) => {
                    *gb = gb.union(&b);
                    ps.push(path.clone());
                }
                None => groups.push((b, vec![path.clone()])),
            }
        }
        for (bbox, paths) in groups.into_iter().take(self.cfg.max_crops) {
            ctx.check()?;
            let crop = crop_png(
                &img,
                &bbox,
                raster.scale,
                self.cfg.margin_pt,
                self.cfg.min_side_px,
            )?;
            let transcription = self.transcribe(crop, ctx).await?;
            let leaves: Vec<(String, Leaf)> = paths
                .iter()
                .filter_map(|p| schema.leaf_for(p).map(|l| (p.clone(), l.clone())))
                .collect();
            let values = self.reextract(&transcription, &leaves, ctx).await?;
            for (path, leaf) in &leaves {
                let raw = values.get(&key_of(path)).cloned().unwrap_or(Value::Null);
                let n = normalize(
                    &raw,
                    leaf.kind.as_str(),
                    leaf.format.as_deref(),
                    self.cfg.date_order,
                );
                let new_value = if n.issue.is_some() {
                    Value::Null
                } else {
                    n.value
                };
                let method = reconcile(result, path, &new_value, &transcription, &self.cfg);
                outcomes.push(RereadOutcome {
                    path: path.clone(),
                    method,
                    transcription: transcription.clone(),
                    reread_value: new_value,
                });
            }
        }
        result.rereads += outcomes.len() as u32;
        Ok(outcomes)
    }

    async fn transcribe(&self, png: Vec<u8>, ctx: &StageCtx) -> StageResult<String> {
        let req = ChatRequest::new(
            "reread-transcribe",
            vec![Message::user_with_image(
                "Transcribe all text in this image exactly as printed, line by line. Keep numbers, punctuation and spacing. Output only the text.",
                "image/png",
                png,
            )],
        )
        .with_max_tokens(512);
        Ok(self.vision.chat(req, ctx).await?.content.trim().to_string())
    }

    async fn reextract(
        &self,
        transcription: &str,
        leaves: &[(String, Leaf)],
        ctx: &StageCtx,
    ) -> StageResult<Map<String, Value>> {
        let mut props = Map::new();
        let mut guide = String::new();
        for (path, leaf) in leaves {
            let t = match leaf.kind.as_str() {
                "list" => json!({"type": ["array", "null"], "items": {"type": "string"}}),
                k => json!({"type": [k, "null"]}),
            };
            props.insert(key_of(path), t);
            guide.push_str(&format!(
                "- {}: {}{}\n",
                key_of(path),
                path,
                leaf.description
                    .as_ref()
                    .map(|d| format!(" ({d})"))
                    .unwrap_or_default()
            ));
        }
        let schema = json!({"type": "object", "properties": props, "required": props.keys().collect::<Vec<_>>(), "additionalProperties": false});
        let req = ChatRequest::new(
            "reread-extract",
            vec![
                Message::system("You read a small piece of a document and fill in the requested fields. Use only the given text. Use null when a field is not there."),
                Message::user(format!("Fields:\n{guide}\nText:\n{transcription}")),
            ],
        )
        .with_schema(schema)
        .with_max_tokens(512);
        let r = self.text.chat(req, ctx).await?;
        match parse_json_reply(&r.content)? {
            Value::Object(m) => Ok(m),
            _ => Err(StageError::InvalidOutput(
                "re-extraction reply is not an object".into(),
            )),
        }
    }
}

fn key_of(path: &str) -> String {
    path.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Reconciles one field. Returns the method recorded on the field.
fn reconcile(
    result: &mut PageResult,
    path: &str,
    new: &Value,
    transcription: &str,
    cfg: &RereadConfig,
) -> Method {
    let Some(f) = result.fields.get_mut(path) else {
        return Method::Null;
    };
    if new.is_null() {
        f.issues
            .push("second look could not read this field".into());
        return f.method;
    }
    if values_equal(&f.value, new) {
        f.confidence = agree(f.confidence, cfg.override_confidence);
        f.method = Method::TextAndReread;
        return f.method;
    }
    let old_score = if f.value.is_null() {
        0.0
    } else {
        match_score(&f.value, transcription, cfg.date_order)
    };
    let new_score = match_score(new, transcription, cfg.date_order);
    let old_grounding = f.signals.get("grounding").copied().unwrap_or(0.0);
    if new_score >= 0.9 && (old_score < 0.6 || old_grounding < 0.6) {
        let method = if f.value.is_null() {
            Method::Reread
        } else {
            Method::RereadOverride
        };
        f.issues
            .push(format!("second look replaced {} with {}", f.value, new));
        f.value = new.clone();
        f.confidence = cfg.override_confidence * new_score;
        f.method = method;
        set_at(&mut result.data, path, new.clone());
        method
    } else {
        f.issues
            .push(format!("second look read {new}; kept the page-text value"));
        f.confidence *= 0.9;
        f.method
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() < 0.005
        }
        (Value::String(x), Value::String(y)) => {
            let n = |s: &str| {
                s.chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>()
            };
            n(x) == n(y)
        }
        _ => a == b,
    }
}

/// Regions larger than this (about a third of a letter page) are not used
/// as crops for one field; the field's own box is.
const REGION_MAX_AREA_PT2: f32 = 160_000.0;

/// Crops a region (in points) from the page image, with a margin, upscaled
/// so small print reaches the vision model at a readable size. Returns PNG.
pub fn crop_png(
    img: &image::DynamicImage,
    bbox: &BBox,
    scale: f32,
    margin_pt: f32,
    min_side_px: u32,
) -> StageResult<Vec<u8>> {
    let (w, h) = img.dimensions();
    let x0 = ((bbox.x0 - margin_pt) * scale).max(0.0) as u32;
    let y0 = ((bbox.y0 - margin_pt) * scale).max(0.0) as u32;
    let x1 = (((bbox.x1 + margin_pt) * scale) as u32).min(w);
    let y1 = (((bbox.y1 + margin_pt) * scale) as u32).min(h);
    if x1 <= x0 || y1 <= y0 {
        return Err(StageError::InvalidInput("crop outside the page".into()));
    }
    let mut crop = img.crop_imm(x0, y0, x1 - x0, y1 - y0);
    let short = crop.width().min(crop.height());
    if short < min_side_px {
        let f = min_side_px as f32 / short.max(1) as f32;
        let (nw, nh) = (
            ((crop.width() as f32) * f) as u32,
            ((crop.height() as f32) * f) as u32,
        );
        // Cap the long side so a wide line does not become a huge image.
        let cap = 2048.0 / nw.max(nh) as f32;
        let (nw, nh) = if cap < 1.0 {
            ((nw as f32 * cap) as u32, (nh as f32 * cap) as u32)
        } else {
            (nw, nh)
        };
        crop = crop.resize_exact(
            nw.max(1),
            nh.max(1),
            image::imageops::FilterType::CatmullRom,
        );
    }
    let mut out = Vec::new();
    crop.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| StageError::Internal(format!("png encode: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests;
