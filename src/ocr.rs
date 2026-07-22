use anyhow::Result;
use image::DynamicImage;
use std::io::Cursor;
use tesseract::Tesseract;

use crate::structure::CellBbox;

pub struct OcrEngine {
    lang: String,
}

impl OcrEngine {
    // Accept the language dynamically upon initialization
    pub fn new(lang: &str) -> Self {
        Self {
            lang: lang.to_string(),
        }
    }

    pub fn extract_text(&self, img: &DynamicImage, cell: &CellBbox) -> Result<String> {
        let x = cell.x.max(0);
        let y = cell.y.max(0);
        let width = cell.width;
        let height = cell.height;

        let cropped = img.crop_imm(x, y, width, height);

        let mut png_buffer = Cursor::new(Vec::new());
        cropped.write_to(&mut png_buffer, image::ImageFormat::Png)?;
        let png_bytes = png_buffer.into_inner();

        // Use the dynamically passed language
        let mut tess = Tesseract::new(None, Some(&self.lang))?;

        // Silence debug spam and optimize for tiny table cells
        tess = tess.set_variable("debug_file", "/dev/null")?;
        tess = tess.set_variable("tessedit_pageseg_mode", "7")?;
        tess = tess.set_image_from_mem(&png_bytes)?;

        let text = tess.get_text()?;
        Ok(text.replace('\n', " ").trim().to_string())
    }
}
