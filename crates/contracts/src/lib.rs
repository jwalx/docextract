//! Shared contracts for DocExtract.
//!
//! Every module (crate) in the workspace reads and writes the types defined
//! here. Each type derives [`schemars::JsonSchema`], so the JSON Schema of every
//! module's input and output can be exported (`docextract contracts`) and used
//! to test a module from JSON files alone.

pub mod case;
pub mod classify;
pub mod error;
pub mod fields;
pub mod geometry;
pub mod hash;
pub mod page;
pub mod stage;

pub use case::*;
pub use classify::*;
pub use error::*;
pub use fields::*;
pub use geometry::*;
pub use hash::*;
pub use page::*;
pub use stage::*;

/// Re-exported so every module implements [`Stage`] with the same macro.
pub use async_trait::async_trait;

/// Version of the contracts crate, stamped on every result.
pub const CONTRACTS_VERSION: &str = env!("CARGO_PKG_VERSION");
