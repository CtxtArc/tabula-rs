//! Everything that talks to pdfium.

use anyhow::{Context, Result};
use pdfium_render::prelude::*;

use crate::geometry::{Rules, Segment};
use crate::raster::Gray;
use crate::text::Glyph;

/// Filled shapes thinner than this are lines.
const MAX_LINE_WIDTH: f32 = 3.0;

pub struct PdfRenderer {
    pdfium: Pdfium,
}

/// What a page contains besides its pixels.
pub struct PageContent {
    pub glyphs: Vec<Glyph>,
    pub rules: Rules,
    /// Fraction of the page covered by images: close to 1 for a scan.
    pub image_coverage: f32,
}

impl PdfRenderer {
    pub fn new() -> Result<Self> {
        Ok(Self {
            pdfium: Pdfium::new(Self::bind_pdfium()?),
        })
    }

    /// Looks for the pdfium library next to the executable, then in the
    /// current directory, then on the system.
    fn bind_pdfium() -> Result<Box<dyn PdfiumLibraryBindings>> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()));
        let directories = exe_dir.into_iter().chain([std::path::PathBuf::from("./")]);

        let mut attempted = Vec::new();
        for directory in directories {
            let candidate = Pdfium::pdfium_platform_library_name_at_path(&directory);
            match Pdfium::bind_to_library(&candidate) {
                Ok(bindings) => return Ok(bindings),
                Err(_) => attempted.push(candidate.display().to_string()),
            }
        }
        Pdfium::bind_to_system_library().with_context(|| {
            format!(
                "Could not find the pdfium library. Tried:\n  - {}\n  - system libraries\n\
                 Download it from https://github.com/bblanchon/pdfium-binaries/releases \
                 and place it next to the executable.",
                attempted.join("\n  - ")
            )
        })
    }

    pub fn load<'a>(&'a self, path: &std::path::Path) -> Result<PdfDocument<'a>> {
        self.pdfium
            .load_pdf_from_file(path, None)
            .with_context(|| format!("Failed to open PDF '{}'", path.display()))
    }
}

/// Fetches a page by its 1-based number.
pub fn page<'a>(document: &PdfDocument<'a>, number: u16) -> Result<PdfPage<'a>> {
    let count = document.pages().len();
    let index = number
        .checked_sub(1)
        .filter(|i| *i < count)
        .with_context(|| format!("no such page (the document has {count})"))?;
    Ok(document.pages().get(index)?)
}

/// Rasterizes a page in greyscale.
pub fn render(page: &PdfPage, dpi: f32) -> Result<Gray> {
    let width = (page.width().value / 72.0 * dpi).round() as i32;
    let config = PdfRenderConfig::new()
        .set_target_width(width)
        .set_format(PdfBitmapFormat::BGRA);
    let bitmap = page.render_with_config(&config)?;
    let data = bitmap
        .as_raw_bytes()
        .chunks_exact(4)
        .map(|p| ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8)
        .collect();
    Ok(Gray {
        width: bitmap.width() as usize,
        height: bitmap.height() as usize,
        data,
    })
}

/// Reads the characters, ruling lines and image coverage of a page.
pub fn read_page(page: &PdfPage) -> Result<PageContent> {
    let view = View::of(page)?;

    let mut glyphs = Vec::new();
    for ch in page.text()?.chars().iter() {
        let Some(value) = ch.unicode_char() else {
            continue;
        };
        let generated = ch.is_generated().unwrap_or(false);
        let size = ch.scaled_font_size().value;
        let (x, y, right) = match (generated, ch.loose_bounds(), ch.origin_y()) {
            (false, Ok(bounds), Ok(baseline)) => {
                let (left, right) = (bounds.left().value, bounds.right().value);
                let (x, y) = view.apply((left + right) / 2.0, baseline.value + size * 0.25);
                (x, y, view.apply(right, baseline.value).0)
            }
            _ => (0.0, 0.0, 0.0),
        };
        glyphs.push(Glyph {
            ch: value,
            x,
            y,
            right,
            size,
            generated,
        });
    }

    let mut drawing = Drawing {
        view,
        rules: Rules::default(),
        image_area: 0.0,
    };
    for object in page.objects().iter() {
        drawing.add(&object, &[]);
    }
    let page_area = page.width().value * page.height().value;
    Ok(PageContent {
        glyphs,
        rules: drawing.rules,
        image_coverage: (drawing.image_area / page_area).min(1.0),
    })
}

/// Maps PDF coordinates (origin at the bottom left, before page rotation) to
/// what the reader sees (origin at the top left).
#[derive(Clone, Copy)]
struct View {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    rotation: PdfPageRenderRotation,
}

impl View {
    fn of(page: &PdfPage) -> Result<Self> {
        let bounds = page.boundaries().bounding()?.bounds;
        Ok(Self {
            left: bounds.left().value,
            top: bounds.top().value,
            width: bounds.width().value,
            height: bounds.height().value,
            rotation: page.rotation().unwrap_or(PdfPageRenderRotation::None),
        })
    }

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x - self.left, self.top - y);
        match self.rotation {
            PdfPageRenderRotation::None => (x, y),
            PdfPageRenderRotation::Degrees90 => (self.height - y, x),
            PdfPageRenderRotation::Degrees180 => (self.width - x, self.height - y),
            PdfPageRenderRotation::Degrees270 => (y, self.width - x),
        }
    }
}

struct Drawing {
    view: View,
    rules: Rules,
    image_area: f32,
}

impl Drawing {
    /// `parents` holds the matrices of the enclosing forms, innermost first.
    fn add(&mut self, object: &PdfPageObject, parents: &[PdfMatrix]) {
        let Ok(matrix) = object.matrix() else { return };
        let mut matrices = vec![matrix];
        matrices.extend_from_slice(parents);

        if let Some(form) = object.as_x_object_form_object() {
            for child in form.iter() {
                self.add(&child, &matrices);
            }
        } else if let Some(path) = object.as_path_object() {
            self.add_path(path, &matrices);
        } else if object.as_image_object().is_some() {
            // An image fills the unit square of its own coordinate system.
            let (x0, y0) = self.place(0.0, 0.0, &matrices);
            let (x1, y1) = self.place(1.0, 1.0, &matrices);
            self.image_area += ((x1 - x0) * (y1 - y0)).abs();
        }
    }

    fn place(&self, x: f32, y: f32, matrices: &[PdfMatrix]) -> (f32, f32) {
        let (x, y) = matrices.iter().fold((x, y), |(x, y), m| {
            (m.a() * x + m.c() * y + m.e(), m.b() * x + m.d() * y + m.f())
        });
        self.view.apply(x, y)
    }

    fn add_path(&mut self, path: &PdfPagePathObject, matrices: &[PdfMatrix]) {
        let visible = |color: Result<PdfColor, PdfiumError>| {
            color.map_or(true, |c| {
                c.alpha() > 0 && c.red().min(c.green()).min(c.blue()) < 245
            })
        };
        let filled = !matches!(path.fill_mode(), Ok(PdfPathFillMode::None) | Err(_))
            && visible(path.fill_color());
        let stroked = path.is_stroked().unwrap_or(false) && visible(path.stroke_color());
        if !filled && !stroked {
            return;
        }

        // One object may draw many shapes, e.g. every dot of a dotted line.
        let mut shape: Vec<(f32, f32)> = Vec::new();
        for segment in path.segments().iter() {
            let (x, y) = segment.point();
            let point = self.place(x.value, y.value, matrices);
            if segment.segment_type() == PdfPathSegmentType::MoveTo {
                self.add_shape(&shape, filled, stroked);
                shape.clear();
            }
            shape.push(point);
            if segment.is_close() {
                shape.push(shape[0]);
            }
        }
        self.add_shape(&shape, filled, stroked);
    }

    fn add_shape(&mut self, points: &[(f32, f32)], filled: bool, stroked: bool) {
        if points.len() < 2 {
            return;
        }
        if stroked {
            for pair in points.windows(2) {
                self.add_line(pair, 0.5);
            }
        } else if filled {
            self.add_line(points, MAX_LINE_WIDTH);
        }
    }

    /// Records the points' bounding box as a line if it is thin enough.
    /// Dots count both ways: they may belong to either kind of dotted line.
    fn add_line(&mut self, points: &[(f32, f32)], max_width: f32) {
        let bounds = |pick: fn(&(f32, f32)) -> f32| {
            points
                .iter()
                .map(pick)
                .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let (x0, x1) = bounds(|p| p.0);
        let (y0, y1) = bounds(|p| p.1);
        if y1 - y0 <= max_width {
            self.rules.horizontal.push(Segment {
                pos: (y0 + y1) / 2.0,
                start: x0,
                end: x1,
            });
        }
        if x1 - x0 <= max_width {
            self.rules.vertical.push(Segment {
                pos: (x0 + x1) / 2.0,
                start: y0,
                end: y1,
            });
        }
    }
}
