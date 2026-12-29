//! Extracts bordered tables from PDFs.
//!
//! Ruling lines come from the PDF's own vector graphics or, for scans, from
//! the page image ([`raster`]). Both feed the same grid builder ([`grid`]).
//! Cell text comes from the PDF when it is usable, and from OCR otherwise.

pub mod geometry;
pub mod grid;
#[cfg_attr(not(feature = "ocr"), path = "ocr_disabled.rs")]
pub mod ocr;
pub mod pdf;
pub mod pipeline;
pub mod raster;
#[cfg(feature = "ocr")]
mod repair;
pub mod text;

pub use pipeline::{run_extraction, ExtractionConfig, OcrMode, ProgressEvent};
