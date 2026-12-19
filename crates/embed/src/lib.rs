//! Embeddings for classification and page splitting.
//!
//! * [`HttpEmbedder`] calls an OpenAI-compatible `/v1/embeddings` endpoint,
//!   such as `llama-server --embedding` running Qwen3-Embedding-0.6B.
//! * [`HashingEmbedder`] needs no model: hashed word and character n-grams.
//!   It is the fallback and what the tests use.
//! * [`ThumbEmbedder`] describes how a page *looks* (ink layout on a coarse
//!   grid), which separates forms that share words but not layout.
//!
//! All vectors are L2-normalised, so cosine similarity is a dot product.

use dx_contracts::{StageCtx, StageError, StageResult};
use image::GenericImageView;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[async_trait::async_trait]
pub trait TextEmbedder: Send + Sync {
    fn name(&self) -> &str;
    fn dims(&self) -> usize;
    async fn embed(&self, texts: &[String], ctx: &StageCtx) -> StageResult<Vec<Vec<f32>>>;
}

pub trait ImageEmbedder: Send + Sync {
    fn name(&self) -> &str;
    fn embed_image(&self, image_bytes: &[u8]) -> StageResult<Vec<f32>>;
}

/// Cosine similarity of two L2-normalised vectors.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// Feature hashing of words and character trigrams. Deterministic, fast,
/// and good enough to rank document types by vocabulary.
#[derive(Debug, Clone)]
pub struct HashingEmbedder {
    dims: usize,
}

impl HashingEmbedder {
    pub fn new(dims: usize) -> Self {
        Self { dims: dims.max(16) }
    }

    pub fn embed_one(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0f32; self.dims];
        let lower = text.to_lowercase();
        let mut add = |feat: &str, w: f32| {
            let h = blake3::hash(feat.as_bytes());
            let b = h.as_bytes();
            let idx = u64::from_le_bytes(b[0..8].try_into().expect("8 bytes")) as usize % self.dims;
            let sign = if b[8] & 1 == 0 { 1.0 } else { -1.0 };
            v[idx] += sign * w;
        };
        for word in lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 1)
        {
            add(&format!("w:{word}"), 1.0);
            let chars: Vec<char> = format!(" {word} ").chars().collect();
            for t in chars.windows(3) {
                add(&format!("c:{}", t.iter().collect::<String>()), 0.3);
            }
        }
        // Sublinear term weighting.
        v.iter_mut().for_each(|x| *x = x.signum() * x.abs().sqrt());
        normalize(&mut v);
        v
    }
}

impl Default for HashingEmbedder {
    fn default() -> Self {
        Self::new(1024)
    }
}

#[async_trait::async_trait]
impl TextEmbedder for HashingEmbedder {
    fn name(&self) -> &str {
        "hashing"
    }
    fn dims(&self) -> usize {
        self.dims
    }
    async fn embed(&self, texts: &[String], ctx: &StageCtx) -> StageResult<Vec<Vec<f32>>> {
        ctx.check()?;
        Ok(texts.iter().map(|t| self.embed_one(t)).collect())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpEmbedderConfig {
    pub url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
    /// Prefix the model expects on queries (Qwen3-Embedding uses an
    /// instruction prefix); empty for none.
    #[serde(default)]
    pub query_prefix: String,
    pub dims: usize,
}

/// OpenAI-compatible embeddings endpoint.
pub struct HttpEmbedder {
    cfg: HttpEmbedderConfig,
    http: reqwest::Client,
}

impl HttpEmbedder {
    pub fn new(cfg: HttpEmbedderConfig) -> StageResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| StageError::Internal(e.to_string()))?;
        Ok(Self { cfg, http })
    }
}

#[derive(Deserialize)]
struct EmbResp {
    data: Vec<EmbItem>,
}
#[derive(Deserialize)]
struct EmbItem {
    embedding: Vec<f32>,
    #[serde(default)]
    index: usize,
}

#[async_trait::async_trait]
impl TextEmbedder for HttpEmbedder {
    fn name(&self) -> &str {
        &self.cfg.model
    }
    fn dims(&self) -> usize {
        self.cfg.dims
    }
    async fn embed(&self, texts: &[String], ctx: &StageCtx) -> StageResult<Vec<Vec<f32>>> {
        ctx.check()?;
        let input: Vec<String> = texts
            .iter()
            .map(|t| format!("{}{}", self.cfg.query_prefix, t))
            .collect();
        let url = format!("{}/v1/embeddings", self.cfg.url.trim_end_matches('/'));
        let mut rb = self
            .http
            .post(url)
            .json(&serde_json::json!({"model": self.cfg.model, "input": input}));
        if let Some(k) = &self.cfg.api_key {
            rb = rb.bearer_auth(k);
        }
        let resp = tokio_select(rb.send(), ctx).await?;
        if !resp.status().is_success() {
            return Err(StageError::ModelUnavailable(format!(
                "embeddings returned {}",
                resp.status()
            )));
        }
        let mut body: EmbResp = resp
            .json()
            .await
            .map_err(|e| StageError::InvalidOutput(e.to_string()))?;
        body.data.sort_by_key(|d| d.index);
        Ok(body
            .data
            .into_iter()
            .map(|d| {
                let mut v = d.embedding;
                normalize(&mut v);
                v
            })
            .collect())
    }
}

async fn tokio_select(
    fut: impl std::future::Future<Output = reqwest::Result<reqwest::Response>>,
    ctx: &StageCtx,
) -> StageResult<reqwest::Response> {
    tokio::select! {
        r = fut => r.map_err(|e| StageError::ModelUnavailable(format!("embeddings: {e}"))),
        _ = ctx.cancel.cancelled() => Err(StageError::Cancelled),
    }
}

/// Page "look": ink density on a 16x16 grid plus row and column profiles of a
/// 64-pixel-wide thumbnail. Cheap and model-free.
#[derive(Debug, Clone, Default)]
pub struct ThumbEmbedder;

impl ImageEmbedder for ThumbEmbedder {
    fn name(&self) -> &str {
        "thumb-grid"
    }
    fn embed_image(&self, bytes: &[u8]) -> StageResult<Vec<f32>> {
        let img = image::load_from_memory(bytes)
            .map_err(|e| StageError::InvalidInput(format!("image: {e}")))?;
        let g = img
            .grayscale()
            .resize_exact(64, 64, image::imageops::FilterType::Triangle);
        let mut grid = vec![0f32; 16 * 16];
        let mut rows = vec![0f32; 64];
        let mut cols = vec![0f32; 64];
        for (x, y, p) in g.pixels() {
            let ink = 1.0 - p.0[0] as f32 / 255.0;
            grid[(y as usize / 4) * 16 + x as usize / 4] += ink;
            rows[y as usize] += ink;
            cols[x as usize] += ink;
        }
        let mut v = grid;
        v.extend(rows.iter().map(|r| r * 0.25));
        v.extend(cols.iter().map(|c| c * 0.25));
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        v.iter_mut().for_each(|x| *x -= mean);
        normalize(&mut v);
        Ok(v)
    }
}

/// Embeds `texts` with a shared cache key so repeated catalog descriptions
/// are not re-embedded. Returns `blake3(model || text)`.
pub fn cache_key(model: &str, text: &str) -> String {
    let mut h = blake3::Hasher::new();
    h.update(model.as_bytes());
    h.update(&[0]);
    h.update(text.as_bytes());
    h.finalize().to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn similar_texts_are_closer() {
        let e = HashingEmbedder::default();
        let v = e
            .embed(
                &[
                    "Invoice number total amount due".into(),
                    "Tax invoice: amount due and total".into(),
                    "Bill of lading shipper consignee vessel".into(),
                ],
                &StageCtx::new("t"),
            )
            .await
            .unwrap();
        assert!(cosine(&v[0], &v[1]) > cosine(&v[0], &v[2]));
        assert!((cosine(&v[0], &v[0]) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn thumbnails_compare_layout() {
        let mk = |top: bool| {
            let mut img = image::GrayImage::from_pixel(200, 280, image::Luma([255]));
            for y in 0..60 {
                for x in 0..200 {
                    let yy = if top { y } else { 220 + y };
                    img.put_pixel(x, yy, image::Luma([0]));
                }
            }
            let mut out = Vec::new();
            image::DynamicImage::ImageLuma8(img)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            ThumbEmbedder.embed_image(&out).unwrap()
        };
        let (a, b, c) = (mk(true), mk(true), mk(false));
        assert!(cosine(&a, &b) > 0.99);
        assert!(cosine(&a, &c) < 0.5);
    }
}
