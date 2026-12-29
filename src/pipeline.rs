//! PDF in, CSV files out. Shared by the CLI and the GUI.

use anyhow::{Context, Result};
use pdfium_render::prelude::PdfPage;
use std::fs;
use std::path::{Path, PathBuf};

use crate::geometry::Rect;
use crate::grid::{find_grids, Grid};
use crate::ocr::OcrPool;
use crate::pdf::{self, PdfRenderer};
use crate::raster::{deskew, find_rules, Gray};
use crate::text::{fill_cells, has_caption, is_caption, Glyph};

/// Images must cover this much of a page without tables for it to be
/// treated as a scan.
const SCAN_COVERAGE: f32 = 0.6;
/// How far above a table its caption may start, in points.
const CAPTION_REACH: f32 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OcrMode {
    /// Use OCR for scans and for cells whose text is unreadable
    Auto,
    /// Ignore the PDF's own text and lines; use this if they are wrong
    Always,
    /// Never use OCR
    Never,
}

#[derive(Debug, Clone)]
pub struct ExtractionConfig {
    pub pdf_path: PathBuf,
    /// Created if missing.
    pub output_dir: PathBuf,
    /// 1-based page numbers; empty means every page.
    pub pages: Vec<u16>,
    /// Tesseract language code, e.g. "eng", "fra" or "eng+fra".
    pub lang: String,
    pub ocr: OcrMode,
    /// Resolution pages are scanned at when OCR is needed.
    pub dpi: f32,
    /// Merge a table that continues on the next page into one file.
    pub join_pages: bool,
}

impl ExtractionConfig {
    pub fn new(pdf_path: impl Into<PathBuf>, output_dir: impl Into<PathBuf>) -> Self {
        Self {
            pdf_path: pdf_path.into(),
            output_dir: output_dir.into(),
            pages: Vec::new(),
            lang: "eng".into(),
            ocr: OcrMode::Auto,
            dpi: 300.0,
            join_pages: true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Started {
        pages: usize,
    },
    PageDone {
        page: u16,
        tables: usize,
        used_ocr: bool,
    },
    PageFailed {
        page: u16,
        error: String,
    },
    TableWritten {
        path: PathBuf,
        first_page: u16,
        last_page: u16,
        rows: usize,
        cols: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub first_page: u16,
    pub last_page: u16,
    /// Position among the tables of its first page, from 1.
    pub index: usize,
    pub rows: Vec<Vec<String>>,
    captioned: bool,
    header_rows: usize,
}

#[derive(Debug, Default)]
pub struct Extraction {
    pub files: Vec<PathBuf>,
    pub failed_pages: Vec<u16>,
}

/// Extracts every table and writes one CSV file for each. A page that fails
/// is reported and skipped; anything else that goes wrong is an error.
pub fn run_extraction(
    cfg: &ExtractionConfig,
    mut on_progress: impl FnMut(ProgressEvent),
) -> Result<Extraction> {
    let renderer = PdfRenderer::new()?;
    let document = renderer.load(&cfg.pdf_path)?;
    fs::create_dir_all(&cfg.output_dir)
        .with_context(|| format!("Failed to create '{}'", cfg.output_dir.display()))?;

    let pages = if cfg.pages.is_empty() {
        (1..=document.pages().len()).collect()
    } else {
        cfg.pages.clone()
    };

    on_progress(ProgressEvent::Started { pages: pages.len() });

    let mut reader = PageReader { cfg, ocr: None };
    let mut result = Extraction::default();
    let mut write = |table: Table, on_progress: &mut dyn FnMut(ProgressEvent)| -> Result<()> {
        let path = write_csv(&table, &cfg.output_dir)?;
        result.files.push(path.clone());
        on_progress(ProgressEvent::TableWritten {
            path,
            first_page: table.first_page,
            last_page: table.last_page,
            rows: table.rows.len(),
            cols: table.rows.first().map_or(0, Vec::len),
        });
        Ok(())
    };

    // The last table seen, held back in case the next page continues it.
    let mut pending: Option<Table> = None;
    let mut failed_pages = Vec::new();
    for number in pages {
        let page = match pdf::page(&document, number) {
            Ok(page) => page,
            Err(e) => {
                failed_pages.push(number);
                on_progress(ProgressEvent::PageFailed {
                    page: number,
                    error: format!("{e:#}"),
                });
                continue;
            }
        };
        let (tables, used_ocr) = reader
            .read(&page, number)
            .with_context(|| format!("Page {number}"))?;
        on_progress(ProgressEvent::PageDone {
            page: number,
            tables: tables.len(),
            used_ocr,
        });

        for table in tables {
            let table = match &mut pending {
                Some(previous) if cfg.join_pages => match join(previous, table) {
                    Some(separate) => separate,
                    None => continue,
                },
                _ => table,
            };
            if let Some(finished) = pending.replace(table) {
                write(finished, &mut on_progress)?;
            }
        }
    }
    if let Some(finished) = pending {
        write(finished, &mut on_progress)?;
    }
    result.failed_pages = failed_pages;
    Ok(result)
}

struct GridText {
    texts: Vec<String>,
    captioned: bool,
    used_ocr: bool,
}

struct PageReader<'a> {
    cfg: &'a ExtractionConfig,
    ocr: Option<OcrPool>,
}

impl PageReader<'_> {
    /// Returns the page's tables and whether OCR was needed.
    fn read(&mut self, page: &PdfPage, number: u16) -> Result<(Vec<Table>, bool)> {
        let content = pdf::read_page(page)?;
        let mut image: Option<Gray> = None;
        let mut grids = Vec::new();
        if self.cfg.ocr != OcrMode::Always {
            grids = find_grids(&content.rules);
        }

        let looks_scanned = grids.is_empty()
            && self.cfg.ocr == OcrMode::Auto
            && content.image_coverage >= SCAN_COVERAGE;
        // Once straightened, the image no longer lines up with the PDF's text.
        let mut ignore_text = false;
        if looks_scanned || self.cfg.ocr == OcrMode::Always {
            let straight = deskew(pdf::render(page, self.cfg.dpi)?);
            grids = find_grids(&find_rules(&straight, self.cfg.dpi));
            image = Some(straight);
            ignore_text = true;
        }

        let mut tables = Vec::new();
        let mut used_ocr = false;
        let mut previous_bottom = 0.0;
        for grid in &grids {
            let above = Rect {
                x0: grid.rect.x0,
                y0: (grid.rect.y0 - CAPTION_REACH).max(previous_bottom),
                x1: grid.rect.x1,
                y1: grid.rect.y0 - 1.0,
            };
            let glyphs = if ignore_text {
                None
            } else {
                Some(&content.glyphs[..])
            };
            let read = self.read_grid(page, grid, above, glyphs, &mut image)?;
            if read.texts.iter().filter(|t| !t.is_empty()).count() < 2 {
                continue;
            }
            used_ocr |= read.used_ocr;
            previous_bottom = grid.rect.y1;
            tables.push(Table {
                first_page: number,
                last_page: number,
                index: tables.len() + 1,
                rows: grid.to_rows(&read.texts),
                captioned: read.captioned,
                header_rows: grid.header_rows(),
            });
        }
        Ok((tables, used_ocr))
    }

    /// Reads the cells of one grid, from `glyphs` where possible.
    fn read_grid(
        &mut self,
        page: &PdfPage,
        grid: &Grid,
        above: Rect,
        glyphs: Option<&[Glyph]>,
        image: &mut Option<Gray>,
    ) -> Result<GridText> {
        let mut result = GridText {
            texts: vec![String::new(); grid.cells.len()],
            captioned: false,
            used_ocr: false,
        };
        let mut unread: Vec<usize> = (0..grid.cells.len()).collect();
        if let Some(glyphs) = glyphs {
            result.captioned = has_caption(glyphs, above.y0, above.y1);
            let filled = fill_cells(grid, glyphs);
            if filled.iter().any(|(text, _)| !text.is_empty()) {
                unread.retain(|&i| !filled[i].1);
                result.texts = filled.into_iter().map(|(text, _)| text).collect();
            }
        }
        if unread.is_empty() || self.cfg.ocr == OcrMode::Never {
            return Ok(result);
        }

        let dpi = self.cfg.dpi;
        let image = match image {
            Some(image) => image,
            None => image.insert(pdf::render(page, dpi)?),
        };
        let mut areas: Vec<Rect> = unread.iter().map(|&i| grid.cells[i].rect).collect();
        areas.push(above);
        let mut read = self.ocr()?.read_areas(image, &areas, dpi)?;
        let heading = read.pop().unwrap_or_default();
        result.captioned |= heading.lines().any(is_caption);
        for (i, text) in unread.into_iter().zip(read) {
            result.texts[i] = text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        result.used_ocr = true;
        Ok(result)
    }

    fn ocr(&mut self) -> Result<&mut OcrPool> {
        if self.ocr.is_none() {
            self.ocr = Some(OcrPool::new(&self.cfg.lang)?);
        }
        Ok(self.ocr.as_mut().expect("just created"))
    }
}

/// Appends `next` to `previous` if it continues it: first on the following
/// page, no caption of its own, and the same header. Otherwise hands it back.
fn join(previous: &mut Table, next: Table) -> Option<Table> {
    let follows = next.first_page == previous.last_page + 1 && next.index == 1 && !next.captioned;
    let header = previous
        .rows
        .iter()
        .zip(&next.rows)
        .take_while(|(a, b)| similar(a, b))
        .count();
    if !follows || header == 0 || header < next.header_rows.min(next.rows.len()) {
        return Some(next);
    }
    previous.rows.extend(next.rows.into_iter().skip(header));
    previous.last_page = next.last_page;
    None
}

/// Same row, give or take a few OCR mistakes.
fn similar(a: &[String], b: &[String]) -> bool {
    let same = a.iter().zip(b).filter(|(x, y)| x == y).count();
    a.len() == b.len() && same * 10 >= a.len() * 9
}

fn write_csv(table: &Table, directory: &Path) -> Result<PathBuf> {
    let name = format!("output_page{}_table{}.csv", table.first_page, table.index);
    let path = directory.join(name);
    let mut writer = csv::Writer::from_path(&path)
        .with_context(|| format!("Failed to write '{}'", path.display()))?;
    for row in &table.rows {
        writer.write_record(row)?;
    }
    writer.flush()?;
    Ok(path)
}

/// Parses "1,2,5-8" into sorted, distinct page numbers.
pub fn parse_page_ranges(input: &str) -> Result<Vec<u16>> {
    let mut pages = Vec::new();
    for part in input.split([',', ' ']).filter(|p| !p.is_empty()) {
        let (start, end) = part.split_once('-').unwrap_or((part, part));
        let number = |s: &str| s.trim().parse::<u16>().ok().filter(|n| *n > 0);
        match (number(start), number(end)) {
            (Some(start), Some(end)) if start <= end => pages.extend(start..=end),
            _ => anyhow::bail!("Invalid page or range '{part}' (expected e.g. 1,3-5)"),
        }
    }
    anyhow::ensure!(!pages.is_empty(), "No page numbers given");
    pages.sort_unstable();
    pages.dedup();
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(page: u16, index: usize, captioned: bool, rows: &[&[&str]]) -> Table {
        let rows = rows
            .iter()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
            .collect();
        Table {
            first_page: page,
            last_page: page,
            index,
            rows,
            captioned,
            header_rows: 1,
        }
    }

    #[test]
    fn page_ranges() {
        assert_eq!(parse_page_ranges("1,3-5,2").unwrap(), [1, 2, 3, 4, 5]);
        for bad in ["", "5-2", "0", "0-3", "x"] {
            assert!(parse_page_ranges(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn continued_tables_are_joined_without_the_header() {
        let mut first = table(1, 1, true, &[&["D", "K"], &["1", "2"]]);
        assert_eq!(
            join(&mut first, table(2, 1, false, &[&["D", "K"], &["3", "4"]])),
            None
        );
        assert_eq!(first.last_page, 2);
        assert_eq!(first.rows, [["D", "K"], ["1", "2"], ["3", "4"]]);
    }

    #[test]
    fn every_header_row_must_match() {
        let mut first = table(1, 1, true, &[&["D", "D1"], &["D", "17"], &["1", "2"]]);
        let mut next = table(2, 1, false, &[&["D", "D1"], &["D", "273"], &["3", "4"]]);
        next.header_rows = 2;
        assert!(join(&mut first, next).is_some());
    }

    #[test]
    fn different_tables_are_not_joined() {
        let mut first = table(1, 1, true, &[&["D", "K"], &["1", "2"]]);
        let rows: &[&[&str]] = &[&["D", "K"], &["3", "4"]];
        let other_header: &[&[&str]] = &[&["D", "L"], &["3", "4"]];
        for next in [
            table(2, 1, true, rows),
            table(2, 2, false, rows),
            table(3, 1, false, rows),
            table(1, 2, false, rows),
            table(2, 1, false, other_header),
        ] {
            assert!(join(&mut first, next).is_some());
        }
    }
}
