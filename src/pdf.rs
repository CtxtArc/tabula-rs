use anyhow::{Context, Result};
use image::DynamicImage;
use pdfium_render::prelude::*;

pub struct PdfRenderer {
    pdfium: Pdfium,
}

impl PdfRenderer {
    pub fn new() -> Result<Self> {
        let bindings = Self::bind_pdfium()?;
        Ok(Self {
            pdfium: Pdfium::new(bindings),
        })
    }

    /// Locates and loads the Pdfium shared library, trying (in order):
    /// 1. Next to the running executable (so a GUI double-clicked from
    ///    anywhere still finds a `libpdfium.so`/`pdfium.dll` shipped alongside it)
    /// 2. The current working directory
    /// 3. The system's standard library search paths (e.g. `/usr/lib`,
    ///    or `PATH` on Windows) — this only works if Pdfium was installed
    ///    system-wide, or `LD_LIBRARY_PATH`/`PATH` was set to include it.
    fn bind_pdfium() -> Result<Box<dyn PdfiumLibraryBindings>> {
        let mut attempted = Vec::new();

        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                let candidate = Pdfium::pdfium_platform_library_name_at_path(exe_dir);
                attempted.push(candidate.display().to_string());
                if let Ok(bindings) = Pdfium::bind_to_library(&candidate) {
                    return Ok(bindings);
                }
            }
        }

        let cwd_candidate = Pdfium::pdfium_platform_library_name_at_path("./");
        attempted.push(cwd_candidate.display().to_string());
        if let Ok(bindings) = Pdfium::bind_to_library(&cwd_candidate) {
            return Ok(bindings);
        }

        attempted.push("system library search path".to_string());
        Pdfium::bind_to_system_library().with_context(|| {
            format!(
                "Could not find a Pdfium library. Tried:\n  - {}\n\
                Download the shared library for your OS from \
                https://github.com/bblanchon/pdfium-binaries/releases \
                and place it next to the executable (or in the current directory).",
                attempted.join("\n  - ")
            )
        })
    }

    /// Loads a PDF document once so that individual pages can be rendered
    /// without re-parsing the whole file for every page.
    pub fn load<'a>(&'a self, pdf_path: &str) -> Result<PdfDocument<'a>> {
        self.pdfium
            .load_pdf_from_file(pdf_path, None)
            .with_context(|| format!("Failed to open PDF at '{}'", pdf_path))
    }

    /// Renders a specific page of an already-loaded document as an
    /// in-memory DynamicImage at the requested DPI.
    ///
    /// The target width is derived from the page's actual dimensions
    /// (in points) rather than assuming US Letter, so A4/A3/landscape
    /// pages are rasterized at the correct proportions.
    pub fn render_page(
        &self,
        document: &PdfDocument,
        page_index: u16,
        dpi: f32,
    ) -> Result<DynamicImage> {
        let page = document
            .pages()
            .get(page_index)
            .with_context(|| format!("Page index {} out of range", page_index))?;

        // Page width is reported in points (1/72 inch).
        let page_width_in = page.width().value / 72.0;
        let target_width = (page_width_in * dpi).round() as i32;

        let render_config = PdfRenderConfig::new().set_target_width(target_width);
        let bitmap = page.render_with_config(&render_config)?;

        // Convert Pdfium's image type to the root `image` crate type
        let img_rgba = bitmap.as_image().into_rgba8();
        Ok(DynamicImage::ImageRgba8(img_rgba))
    }
}
