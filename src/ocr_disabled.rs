//! Stands in for [`crate::ocr`] in builds without the `ocr` feature.

use anyhow::Result;

use crate::geometry::Rect;
use crate::raster::Gray;

pub enum OcrPool {}

impl OcrPool {
    pub fn new(_lang: &str) -> Result<Self> {
        anyhow::bail!("this page needs OCR, but tabula-rs was built without the 'ocr' feature")
    }

    pub fn read_areas(&mut self, _page: &Gray, _areas: &[Rect], _dpi: f32) -> Result<Vec<String>> {
        match *self {}
    }
}
