//! Reads cells from a page image.

use anyhow::Result;

use crate::geometry::Rect;
use crate::raster::Gray;

/// Isolates a cell's ink: no borders, no blank margins.
#[derive(Debug, PartialEq)]
enum CellImage {
    Blank,
    Dash(&'static str),
    Text { image: Gray, lines: usize },
}

impl PartialEq for Gray {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width && self.data == other.data
    }
}

fn crop_cell(page: &Gray, rect: &Rect, dpi: f32, threshold: u8) -> CellImage {
    let px = |points: f32| points * dpi / 72.0;
    let inset = px(0.9);
    let x0 = (px(rect.x0) + inset).max(0.0) as usize;
    let y0 = (px(rect.y0) + inset).max(0.0) as usize;
    let x1 = ((px(rect.x1) - inset).max(0.0) as usize).min(page.width);
    let y1 = ((px(rect.y1) - inset).max(0.0) as usize).min(page.height);
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return CellImage::Blank;
    }

    let mut cell = Gray {
        width: x1 - x0,
        height: y1 - y0,
        data: Vec::new(),
    };
    for y in y0..y1 {
        cell.data.extend_from_slice(&page.row(y)[x0..x1]);
    }
    clean(
        &mut cell,
        threshold,
        px(1.8) as usize,
        px(0.45).powi(2) as usize,
    );

    let dark = |x: usize, y: usize| cell.data[y * cell.width + x] < threshold;
    let rows: Vec<bool> = (0..cell.height)
        .map(|y| (0..cell.width).any(|x| dark(x, y)))
        .collect();
    let cols: Vec<bool> = (0..cell.width)
        .map(|x| (0..cell.height).any(|y| dark(x, y)))
        .collect();
    let span = |v: &[bool]| Some((v.iter().position(|b| *b)?, v.iter().rposition(|b| *b)? + 1));
    let (Some((top, bottom)), Some((left, right))) = (span(&rows), span(&cols)) else {
        return CellImage::Blank;
    };
    let (ink_w, ink_h) = (right - left, bottom - top);
    if (ink_w as f32) < px(0.7) && (ink_h as f32) < px(0.7) {
        return CellImage::Blank;
    }
    // Tables are full of dashes, which OCR engines read poorly.
    if (ink_h as f32) < px(1.6) && ink_w > 3 * ink_h {
        return CellImage::Dash(if ink_w as f32 > px(5.0) { "—" } else { "-" });
    }

    let lines = count_lines(&rows, px(4.0) as usize);
    let pad = px(2.5) as usize;
    let (width, height) = (ink_w + 2 * pad, ink_h + 2 * pad);
    let mut data = vec![255; width * height];
    for y in 0..ink_h {
        let to = (y + pad) * width + pad;
        data[to..to + ink_w].copy_from_slice(&cell.row(top + y)[left..right]);
    }
    CellImage::Text {
        image: Gray {
            width,
            height,
            data,
        },
        lines,
    }
}

/// Erases what is not text: specks smaller than `speck` pixels, and remnants
/// of the borders, which lie almost entirely within `margin` of the edges.
fn clean(cell: &mut Gray, threshold: u8, margin: usize, speck: usize) {
    let (w, h) = (cell.width, cell.height);
    let mut seen = vec![false; w * h];
    let mut blob = Vec::new();
    for start in 0..w * h {
        if seen[start] || cell.data[start] >= threshold {
            continue;
        }
        seen[start] = true;
        blob.clear();
        blob.push(start);
        let (mut next, mut near_edge, mut touches_edge) = (0, 0, false);
        while next < blob.len() {
            let (x, y) = (blob[next] % w, blob[next] / w);
            next += 1;
            let distance = x.min(y).min(w - 1 - x).min(h - 1 - y);
            near_edge += usize::from(distance < margin);
            touches_edge |= distance == 0;
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = ny * w + nx;
                    if !seen[i] && cell.data[i] < threshold {
                        seen[i] = true;
                        blob.push(i);
                    }
                }
            }
        }
        if blob.len() < speck || (touches_edge && near_edge * 10 >= blob.len() * 9) {
            for &i in &blob {
                // Include the soft edge around the ink.
                let (x, y) = (i % w, i / w);
                for ny in y.saturating_sub(1)..(y + 2).min(h) {
                    let row = ny * w;
                    cell.data[row + x.saturating_sub(1)..row + (x + 2).min(w)].fill(255);
                }
            }
        }
    }
}

/// Bands of inked rows tall enough to be a line of text.
fn count_lines(rows: &[bool], min_height: usize) -> usize {
    rows.split(|ink| !ink)
        .filter(|band| band.len() >= min_height)
        .count()
        .max(1)
}

pub use engine::OcrPool;

mod engine {
    use super::*;
    use crate::repair::repair;
    use anyhow::{anyhow, Context};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tesseract::{PageSegMode, Tesseract};

    /// Tesseract engines, one per thread, kept for the whole run: loading
    /// one costs far more than reading a cell.
    pub struct OcrPool {
        engines: Vec<Engine>,
    }

    struct Engine(Option<Tesseract>);

    impl Engine {
        fn new(lang: &str) -> Result<Self> {
            let silent = if cfg!(windows) { "nul" } else { "/dev/null" };
            let tesseract = Tesseract::new(None, Some(lang))
                .with_context(|| format!("Tesseract could not load the language '{lang}'"))?
                .set_variable("debug_file", silent)?;
            Ok(Self(Some(tesseract)))
        }

        fn read(&mut self, image: &Gray, dpi: f32, mode: PageSegMode) -> Result<String> {
            let mut tesseract = self
                .0
                .take()
                .ok_or_else(|| anyhow!("OCR engine is unusable"))?;
            tesseract.set_page_seg_mode(mode);
            let (w, h) = (image.width as i32, image.height as i32);
            let mut tesseract = tesseract
                .set_frame(&image.data, w, h, 1, w)?
                .set_source_resolution(dpi as i32);
            let text = tesseract.get_text()?;
            self.0 = Some(tesseract);
            Ok(text)
        }
    }

    /// Tesseract's own OpenMP threads only slow it down on images as small as
    /// ours, badly so when several engines run at once. OpenMP may not be
    /// there at all, so its function is looked up rather than linked.
    fn disable_inner_threads() {
        #[cfg(target_os = "linux")]
        {
            use std::ffi::{c_char, c_int, c_void};
            extern "C" {
                fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
            }
            // SAFETY: a null handle searches the libraries already loaded,
            // and this is the function's signature in the OpenMP standard.
            unsafe {
                let found = dlsym(std::ptr::null_mut(), c"omp_set_max_active_levels".as_ptr());
                if !found.is_null() {
                    let set: extern "C" fn(c_int) = std::mem::transmute(found);
                    set(0);
                }
            }
        }
    }

    impl OcrPool {
        pub fn new(lang: &str) -> Result<Self> {
            let threads = std::thread::available_parallelism()
                .map_or(1, |n| n.get())
                .min(8);
            let engines = std::thread::scope(|scope| {
                let loading: Vec<_> = (0..threads)
                    .map(|_| scope.spawn(|| Engine::new(lang)))
                    .collect();
                loading
                    .into_iter()
                    .map(|t| t.join().map_err(|_| anyhow!("OCR engine crashed"))?)
                    .collect::<Result<_>>()
            })?;
            Ok(Self { engines })
        }

        /// Reads each area, keeping its line breaks. Results are in order.
        pub fn read_areas(&mut self, page: &Gray, areas: &[Rect], dpi: f32) -> Result<Vec<String>> {
            let threshold = page.ink_threshold();
            let next = AtomicUsize::new(0);
            let work = |engine: &mut Engine| -> Result<Vec<(usize, String)>> {
                disable_inner_threads();
                let mut done = Vec::new();
                while let Some((i, rect)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    areas.get(i).map(|rect| (i, rect))
                } {
                    let text = match crop_cell(page, rect, dpi, threshold) {
                        CellImage::Blank => String::new(),
                        CellImage::Dash(dash) => dash.to_string(),
                        CellImage::Text { image, lines } => {
                            let mode = if lines == 1 {
                                PageSegMode::PsmSingleLine
                            } else {
                                PageSegMode::PsmSingleBlock
                            };
                            let text = engine.read(&image, dpi, mode)?;
                            if lines == 1 {
                                repair(text.trim(), &image, threshold)
                            } else {
                                text
                            }
                        }
                    };
                    done.push((i, text));
                }
                Ok(done)
            };

            let mut out = vec![String::new(); areas.len()];
            std::thread::scope(|scope| {
                let running: Vec<_> = self
                    .engines
                    .iter_mut()
                    .map(|e| scope.spawn(|| work(e)))
                    .collect();
                for thread in running {
                    let texts = thread.join().map_err(|_| anyhow!("OCR engine crashed"))??;
                    for (i, text) in texts {
                        out[i] = text;
                    }
                }
                Ok(out)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECT: Rect = Rect {
        x0: 0.0,
        y0: 0.0,
        x1: 72.0,
        y1: 24.0,
    };

    fn cell_with(ink: impl Fn(usize, usize) -> bool) -> CellImage {
        let (width, height) = (300, 100);
        let data = (0..width * height)
            .map(|i| if ink(i % width, i / width) { 0 } else { 255 })
            .collect();
        crop_cell(
            &Gray {
                width,
                height,
                data,
            },
            &RECT,
            300.0,
            128,
        )
    }

    #[test]
    fn borders_are_not_content() {
        let border = |x: usize, y: usize| x < 6 || y < 6 || x >= 294 || y >= 94;
        assert_eq!(cell_with(border), CellImage::Blank);
    }

    #[test]
    fn dashes_skip_ocr() {
        let dash = |x: usize, y: usize| (130..170).contains(&x) && (50..53).contains(&y);
        assert_eq!(cell_with(dash), CellImage::Dash("—"));
    }

    #[test]
    fn text_lines_are_counted() {
        let two = |x: usize, y: usize| {
            (50..90).contains(&x) && ((20..45).contains(&y) || (55..80).contains(&y))
        };
        assert!(matches!(cell_with(two), CellImage::Text { lines: 2, .. }));
    }
}
