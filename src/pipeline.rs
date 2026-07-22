use anyhow::{Context, Result};
use std::fs;
use std::path::PathBuf;

use crate::inference::TableDetector;
use crate::ocr::OcrEngine;
use crate::pdf::PdfRenderer;

/// Everything needed to run one extraction job. Shared by the CLI and the GUI.
#[derive(Debug, Clone)]
pub struct ExtractionConfig {
    /// Path to the source PDF file.
    pub pdf_path: String,
    /// Directory the CSV files will be written into. Created if missing.
    pub output_dir: PathBuf,
    /// Pages to process, 1-indexed (as shown in a PDF viewer).
    pub pages: Vec<u16>,
    /// Tesseract language code, e.g. "eng", "fra".
    pub lang: String,
    /// Path to the ONNX table-detection model.
    pub model_path: String,
    /// Rasterization DPI. 300 is a good default for OCR accuracy vs. speed.
    pub dpi: f32,
}

/// Progress updates emitted while an extraction job runs, so a GUI can
/// show a live log/progress bar instead of blocking silently.
#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Log(String),
    PageStarted { page: u16, total_pages: usize },
    TablesDetected { page: u16, count: usize },
    TableFound { page: u16, index: usize },
    TableExtracted { page: u16, index: usize, rows: usize, cols: usize },
    NoGridDetected { page: u16, index: usize },
    FileWritten(PathBuf),
    PageFailed { page: u16, error: String },
    Finished { files_written: usize },
}

/// Runs the full detect -> slice -> OCR -> CSV pipeline over the configured
/// pages of a single PDF, calling `on_progress` as it goes. Returns the list
/// of CSV file paths that were written.
pub fn run_extraction(
    cfg: &ExtractionConfig,
    on_progress: impl Fn(ProgressEvent),
) -> Result<Vec<PathBuf>> {
    if !PathBuf::from(&cfg.model_path).exists() {
        anyhow::bail!("Model file not found at '{}'", cfg.model_path);
    }

    fs::create_dir_all(&cfg.output_dir)
        .with_context(|| format!("Failed to create output directory '{}'", cfg.output_dir.display()))?;

    on_progress(ProgressEvent::Log(format!(
        "Initializing pipeline (lang: {})...",
        cfg.lang
    )));

    let renderer = PdfRenderer::new()?;
    let document = renderer.load(&cfg.pdf_path)?;
    let mut detector = TableDetector::new(&cfg.model_path, 640)?;
    let ocr = OcrEngine::new(&cfg.lang);

    let mut written_files = Vec::new();
    let total_pages = cfg.pages.len();

    for &page_num in &cfg.pages {
        if page_num == 0 {
            on_progress(ProgressEvent::Log(
                "Warning: pages are 1-indexed. Skipping page 0.".to_string(),
            ));
            continue;
        }

        on_progress(ProgressEvent::PageStarted {
            page: page_num,
            total_pages,
        });

        let page_idx = page_num - 1;
        let page_image = match renderer.render_page(&document, page_idx, cfg.dpi) {
            Ok(img) => img,
            Err(e) => {
                on_progress(ProgressEvent::PageFailed {
                    page: page_num,
                    error: e.to_string(),
                });
                continue;
            }
        };

        let detected_tables = detector.detect(&page_image)?;
        on_progress(ProgressEvent::TablesDetected {
            page: page_num,
            count: detected_tables.len(),
        });

        for (idx, table_bbox) in detected_tables.iter().enumerate() {
            on_progress(ProgressEvent::TableFound {
                page: page_num,
                index: idx + 1,
            });

            let x = table_bbox.x1.max(0.0) as u32;
            let y = table_bbox.y1.max(0.0) as u32;
            let width = (table_bbox.x2 - table_bbox.x1).max(0.0) as u32;
            let height = (table_bbox.y2 - table_bbox.y1).max(0.0) as u32;
            let table_img = page_image.crop_imm(x, y, width, height);

            let cells = crate::structure::detect_grid(&table_img);

            if cells.is_empty() {
                on_progress(ProgressEvent::NoGridDetected {
                    page: page_num,
                    index: idx + 1,
                });
                continue;
            }

            let num_rows = cells.iter().map(|c| c.row).max().unwrap_or(0) + 1;
            let num_cols = cells.iter().map(|c| c.col).max().unwrap_or(0) + 1;

            let csv_path = cfg
                .output_dir
                .join(format!("output_page{}_table{}.csv", page_num, idx + 1));
            let mut wtr = csv::Writer::from_path(&csv_path)?;

            let mut current_row = 0;
            let mut row_data = vec!["".to_string(); num_cols];

            for cell in cells {
                if cell.row != current_row {
                    wtr.write_record(&row_data)?;
                    current_row = cell.row;
                    row_data = vec!["".to_string(); num_cols];
                }

                let text = ocr.extract_text(&table_img, &cell).unwrap_or_default();
                row_data[cell.col] = text;
            }

            wtr.write_record(&row_data)?;
            wtr.flush()?;

            on_progress(ProgressEvent::TableExtracted {
                page: page_num,
                index: idx + 1,
                rows: num_rows,
                cols: num_cols,
            });
            on_progress(ProgressEvent::FileWritten(csv_path.clone()));
            written_files.push(csv_path);
        }
    }

    on_progress(ProgressEvent::Finished {
        files_written: written_files.len(),
    });

    Ok(written_files)
}

/// Parses a page-range string like "1,2,5-8,32" into a sorted, de-duplicated
/// list of 1-indexed page numbers. Used by the GUI's text input; the CLI
/// keeps its existing space-separated `--pages` list via clap.
pub fn parse_page_ranges(input: &str) -> Result<Vec<u16>> {
    let mut pages = Vec::new();

    for part in input.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }

        if let Some((start, end)) = part.split_once('-') {
            let start: u16 = start
                .trim()
                .parse()
                .with_context(|| format!("Invalid page range '{}'", part))?;
            let end: u16 = end
                .trim()
                .parse()
                .with_context(|| format!("Invalid page range '{}'", part))?;
            if start == 0 || end < start {
                anyhow::bail!("Invalid page range '{}'", part);
            }
            pages.extend(start..=end);
        } else {
            let page: u16 = part
                .parse()
                .with_context(|| format!("Invalid page number '{}'", part))?;
            pages.push(page);
        }
    }

    pages.sort_unstable();
    pages.dedup();

    if pages.is_empty() {
        anyhow::bail!("No valid page numbers found in '{}'", input);
    }

    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mixed_ranges() {
        assert_eq!(parse_page_ranges("1,3-5,2").unwrap(), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn rejects_empty() {
        assert!(parse_page_ranges("").is_err());
    }

    #[test]
    fn rejects_backwards_range() {
        assert!(parse_page_ranges("5-2").is_err());
    }
}
