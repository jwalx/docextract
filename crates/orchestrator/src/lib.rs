//! Orchestrator: runs the independent stages as one pipeline.
//!
//! * [`Engine`] runs a document page by page: render → native text or OCR →
//!   layout → tables → page model → extract → verify → second look, then
//!   merges pages. CPU stages run on a bounded blocking pool; model calls go
//!   through slot-limited clients; page results are cached by content.
//! * [`FairQueue`] is the bounded, per-tenant round-robin job queue the API
//!   puts work on.
//! * [`build_engine`] wires models from configuration.

mod build;
mod cache;
mod config;
pub mod crops;
pub mod deskew;
mod engine;
mod queue;

pub use build::{BuildReport, build_engine};
pub use cache::PageCache;
pub use config::EngineConfig;
pub use engine::{
    ClassifyResult, Engine, ExtractRequest, Models, PreparedPage, ProcessResult, SegmentLabel,
    SegmentResult, generic_schema,
};
pub use queue::{FairQueue, PushError};

#[cfg(test)]
mod tests;
