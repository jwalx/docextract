use dx_contracts::{Mode, PageModel, PageResult, cache_key, json_hash};
use moka::future::Cache;

/// Page results keyed by what produced them: the page's content (its
/// model, so OCR and layout versions are included), the schema, the mode and
/// the extraction model. A repeated page (resubmitted file, shared cover
/// page) costs nothing.
#[derive(Clone)]
pub struct PageCache {
    inner: Option<Cache<String, PageResult>>,
}

impl PageCache {
    pub fn new(capacity: u64) -> Self {
        Self {
            inner: (capacity > 0).then(|| {
                Cache::builder()
                    .max_capacity(capacity)
                    .time_to_idle(std::time::Duration::from_secs(24 * 3600))
                    .build()
            }),
        }
    }

    pub fn key(&self, page: &PageModel, schema_hash: &str, mode: Mode, model: &str) -> String {
        // The document id and page number are not part of the content.
        let mut p = page.clone();
        p.document_id.clear();
        p.number = 0;
        let mode = if mode == Mode::Accurate {
            "accurate"
        } else {
            "quick"
        };
        cache_key(&[&json_hash(&p), schema_hash, mode, model])
    }

    pub async fn get(&self, key: &str) -> Option<PageResult> {
        self.inner.as_ref()?.get(key).await
    }

    pub async fn put(&self, key: String, r: PageResult) {
        if let Some(c) = &self.inner {
            c.insert(key, r).await;
        }
    }
}
