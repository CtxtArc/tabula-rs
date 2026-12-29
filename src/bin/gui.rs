// Without this, Windows opens a console next to the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, RichText};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use tabula_rs::pipeline::parse_page_ranges;
use tabula_rs::{run_extraction, ExtractionConfig, OcrMode, ProgressEvent};

const ERROR: Color32 = Color32::from_rgb(214, 76, 76);
/// Preview columns fit their content, within these limits.
const COLUMN_WIDTHS: std::ops::RangeInclusive<f32> = 44.0..=200.0;

/// Opens the window, with a PDF already chosen if one is given as argument.
fn main() -> eframe::Result<()> {
    let pdf = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 660.0])
            .with_min_inner_size([680.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "tabula-rs",
        options,
        Box::new(|cc| {
            cc.egui_ctx.style_mut(|style| {
                style.spacing.item_spacing = egui::vec2(8.0, 8.0);
                style.spacing.button_padding = egui::vec2(10.0, 5.0);
            });
            let mut app = App::new();
            if let Some(pdf) = pdf {
                app.choose_pdf(pdf);
            }
            Ok(Box::new(app))
        }),
    )
}

enum Message {
    Progress(ProgressEvent),
    Done(Result<(), String>),
}

/// An extraction in progress.
struct Job {
    messages: Receiver<Message>,
    pages_done: usize,
    pages_total: usize,
}

struct TableFile {
    path: PathBuf,
    pages: String,
    size: String,
}

struct Preview {
    index: usize,
    rows: Vec<Vec<String>>,
    widths: Vec<f32>,
}

struct App {
    pdf: Option<PathBuf>,
    output_dir: Option<PathBuf>,
    pages: String,
    join_pages: bool,
    ocr: OcrMode,
    lang: String,
    installed_langs: Vec<String>,

    job: Option<Job>,
    tables: Vec<TableFile>,
    preview: Option<Preview>,
    problems: Vec<String>,
    finished: bool,
}

impl App {
    fn new() -> Self {
        let installed_langs = installed_languages();
        let default = installed_langs
            .iter()
            .find(|l| *l == "eng")
            .or(installed_langs.first());
        Self {
            pdf: None,
            output_dir: None,
            pages: String::new(),
            join_pages: true,
            ocr: if cfg!(feature = "ocr") {
                OcrMode::Auto
            } else {
                OcrMode::Never
            },
            lang: default.cloned().unwrap_or_else(|| "eng".into()),
            installed_langs,
            job: None,
            tables: Vec::new(),
            preview: None,
            problems: Vec::new(),
            finished: false,
        }
    }

    /// Selects a PDF, and a folder named after it as the destination.
    fn choose_pdf(&mut self, pdf: PathBuf) {
        self.clear_results();
        let name = pdf.file_stem().unwrap_or_default().to_string_lossy();
        self.output_dir = Some(pdf.with_file_name(format!("{name} tables")));
        self.pdf = Some(pdf);
    }

    fn clear_results(&mut self) {
        self.tables.clear();
        self.problems.clear();
        self.preview = None;
        self.finished = false;
    }

    fn start(&mut self, ctx: &egui::Context) {
        let (Some(pdf), Some(output_dir)) = (self.pdf.clone(), self.output_dir.clone()) else {
            return;
        };
        self.clear_results();
        let pages = if self.pages.trim().is_empty() {
            Vec::new()
        } else {
            match parse_page_ranges(&self.pages) {
                Ok(pages) => pages,
                Err(e) => return self.problems.push(e.to_string()),
            }
        };
        let cfg = ExtractionConfig {
            pages,
            lang: self.lang.trim().to_string(),
            ocr: self.ocr,
            join_pages: self.join_pages,
            ..ExtractionConfig::new(pdf, output_dir)
        };

        let (sender, messages) = channel();
        self.job = Some(Job {
            messages,
            pages_done: 0,
            pages_total: 0,
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Sending only fails once the window is closed.
            let send = |message| {
                let _ = sender.send(message);
                ctx.request_repaint();
            };
            let result = run_extraction(&cfg, |event| send(Message::Progress(event)));
            send(Message::Done(
                result.map(|_| ()).map_err(|e| format!("{e:#}")),
            ));
        });
    }

    /// Takes in what the extraction thread has reported since last time.
    fn receive(&mut self) {
        while let Some(job) = &mut self.job {
            let event = match job.messages.try_recv() {
                Ok(Message::Progress(event)) => event,
                Ok(Message::Done(result)) => {
                    self.problems.extend(result.err());
                    self.finish();
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.problems
                        .push("The extraction stopped unexpectedly.".into());
                    self.finish();
                    return;
                }
            };
            match event {
                ProgressEvent::Started { pages } => job.pages_total = pages,
                ProgressEvent::PageDone { .. } => job.pages_done += 1,
                ProgressEvent::PageFailed { page, error } => {
                    job.pages_done += 1;
                    self.problems.push(format!("Page {page}: {error}"));
                }
                ProgressEvent::TableWritten {
                    path,
                    first_page,
                    last_page,
                    rows,
                    cols,
                } => {
                    let pages = if first_page == last_page {
                        format!("Page {first_page}")
                    } else {
                        format!("Pages {first_page}–{last_page}")
                    };
                    self.tables.push(TableFile {
                        path,
                        pages,
                        size: format!("{rows} × {cols}"),
                    });
                }
            }
        }
    }

    fn finish(&mut self) {
        self.job = None;
        self.finished = true;
        if self.preview.is_none() && !self.tables.is_empty() {
            self.open_preview(0);
        }
    }

    fn open_preview(&mut self, index: usize) {
        match read_csv(&self.tables[index].path) {
            Ok(rows) => {
                let widths = column_widths(&rows);
                self.preview = Some(Preview {
                    index,
                    rows,
                    widths,
                });
            }
            Err(e) => self.problems.push(format!("Could not open the table: {e}")),
        }
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.strong("PDF");
        if file_button(ui, self.pdf.as_deref(), "Choose a PDF, or drop it here") {
            let picked = rfd::FileDialog::new()
                .add_filter("PDF", &["pdf"])
                .pick_file();
            if let Some(pdf) = picked {
                self.choose_pdf(pdf);
            }
        }

        ui.add_space(6.0);
        ui.strong("Save tables in");
        if file_button(ui, self.output_dir.as_deref(), "Choose a folder") {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                self.output_dir = Some(folder);
            }
        }

        ui.add_space(6.0);
        ui.strong("Pages");
        ui.add(
            egui::TextEdit::singleline(&mut self.pages)
                .hint_text("All, or e.g. 1, 3-5")
                .desired_width(f32::INFINITY),
        );
        ui.checkbox(&mut self.join_pages, "Join tables that span pages");

        if cfg!(feature = "ocr") {
            ui.add_space(6.0);
            egui::CollapsingHeader::new("Scanned documents").show(ui, |ui| self.ocr_settings(ui));
        }
    }

    fn ocr_settings(&mut self, ui: &mut egui::Ui) {
        ui.radio_value(&mut self.ocr, OcrMode::Auto, "Detect scans automatically");
        ui.radio_value(&mut self.ocr, OcrMode::Always, "Treat every page as a scan")
            .on_hover_text("Slower. Use it if the extracted text is garbled.");
        ui.radio_value(&mut self.ocr, OcrMode::Never, "Never read scans");
        ui.add_enabled_ui(self.ocr != OcrMode::Never, |ui| {
            ui.horizontal(|ui| {
                ui.label("Language");
                if self.installed_langs.is_empty() {
                    ui.add(egui::TextEdit::singleline(&mut self.lang).desired_width(80.0))
                        .on_hover_text("Tesseract language code, e.g. eng, fra or eng+fra");
                    return;
                }
                egui::ComboBox::from_id_salt("language")
                    .selected_text(language_name(&self.lang))
                    .show_ui(ui, |ui| {
                        for lang in &self.installed_langs {
                            let name = language_name(lang);
                            ui.selectable_value(&mut self.lang, lang.clone(), name);
                        }
                    });
            });
        });
    }

    fn extract_button(&mut self, ui: &mut egui::Ui) {
        if let Some(job) = &self.job {
            let total = job.pages_total.max(1);
            let progress = job.pages_done as f32 / total as f32;
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_height(36.0)
                    .text(format!("{} of {total} pages", job.pages_done)),
            );
            return;
        }
        let accent = ui.visuals().selection.bg_fill;
        let text = RichText::new("Extract tables")
            .size(16.0)
            .color(Color32::WHITE);
        let button = egui::Button::new(text)
            .fill(accent)
            .min_size(egui::vec2(ui.available_width(), 36.0));
        let clicked = ui
            .vertical_centered_justified(|ui| ui.add_enabled(self.pdf.is_some(), button).clicked())
            .inner;
        if clicked {
            self.start(ui.ctx());
        }
    }

    fn results(&mut self, ui: &mut egui::Ui) {
        for problem in &self.problems {
            ui.colored_label(ERROR, problem);
        }
        if self.tables.is_empty() {
            let (title, detail) = if self.job.is_some() {
                ("Looking for tables…", "")
            } else if self.finished && self.problems.is_empty() {
                (
                    "No tables found",
                    "Only tables with drawn lines can be detected.",
                )
            } else if self.pdf.is_some() {
                ("Ready", "Extracted tables will appear here.")
            } else {
                ("Drop a PDF here", "Its tables are saved as CSV files.")
            };
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(format!("{title}\n{detail}"))
                        .size(16.0)
                        .weak(),
                );
            });
            return;
        }

        ui.horizontal(|ui| {
            let count = self.tables.len();
            ui.heading(format!(
                "{count} table{}",
                if count == 1 { "" } else { "s" }
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Open folder").clicked() {
                    if let Some(folder) = self.tables[0].path.parent() {
                        open(folder);
                    }
                }
                if let Some(preview) = &self.preview {
                    if ui.button("Open this table").clicked() {
                        open(&self.tables[preview.index].path);
                    }
                }
            });
        });
        ui.separator();

        let mut selected = None;
        egui::SidePanel::left("tables")
            .default_width(170.0)
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        for (i, table) in self.tables.iter().enumerate() {
                            let current = self.preview.as_ref().is_some_and(|p| p.index == i);
                            let text = format!("{}\n{}", table.pages, table.size);
                            if ui.selectable_label(current, text).clicked() {
                                selected = Some(i);
                            }
                        }
                    });
            });
        if let Some(index) = selected {
            self.open_preview(index);
        }
        if let Some(preview) = &self.preview {
            egui::CentralPanel::default().show_inside(ui, |ui| show_table(ui, preview));
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive();

        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let (Some(path), None) = (dropped, &self.job) {
            self.choose_pdf(path);
        }

        egui::SidePanel::left("settings")
            .exact_width(270.0)
            .resizable(false)
            .show(ctx, |ui| {
                egui::TopBottomPanel::bottom("extract")
                    .show_separator_line(false)
                    .exact_height(54.0)
                    .show_inside(ui, |ui| self.extract_button(ui));
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(self.job.is_none(), |ui| self.settings(ui));
                });
            });
        egui::CentralPanel::default().show(ctx, |ui| self.results(ui));
    }
}

/// A full-width button showing the chosen file or folder.
fn file_button(ui: &mut egui::Ui, path: Option<&Path>, prompt: &str) -> bool {
    let name = path
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned());
    let button = egui::Button::new(name.unwrap_or_else(|| prompt.to_string()))
        .truncate()
        .min_size(egui::vec2(ui.available_width(), 30.0));
    let response = ui.add(button);
    match path {
        Some(path) => response.on_hover_text(path.display().to_string()).clicked(),
        None => response.clicked(),
    }
}

/// Draws only the visible rows, so large tables stay smooth.
fn show_table(ui: &mut egui::Ui, preview: &Preview) {
    let height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
    egui::ScrollArea::both()
        // Each table keeps its own scroll position.
        .id_salt(preview.index)
        .auto_shrink(false)
        .show_rows(ui, height, preview.rows.len(), |ui, visible| {
            for i in visible {
                ui.horizontal(|ui| {
                    for (value, width) in preview.rows[i].iter().zip(&preview.widths) {
                        show_cell(ui, value, egui::vec2(*width, height));
                    }
                });
            }
        });
}

/// Estimated from the text lengths, which is close enough for a preview.
fn column_widths(rows: &[Vec<String>]) -> Vec<f32> {
    let columns = rows.first().map_or(0, Vec::len);
    // Notes across the whole table should not stretch the first column.
    let is_note = |row: &[String]| columns > 1 && row[1..].iter().all(String::is_empty);
    let longest = |c: usize| {
        let cells = rows.iter().filter(|row| !is_note(row)).map(|row| &row[c]);
        cells.map(|cell| cell.chars().count()).max().unwrap_or(0)
    };
    (0..columns)
        .map(|c| {
            (longest(c) as f32 * 7.0 + 14.0).clamp(*COLUMN_WIDTHS.start(), *COLUMN_WIDTHS.end())
        })
        .collect()
}

fn show_cell(ui: &mut egui::Ui, value: &str, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter().rect_stroke(rect, 0.0, line);
    let inner = rect.shrink2(egui::vec2(6.0, 3.0));
    let text = egui::WidgetText::from(value).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        inner.width(),
        egui::TextStyle::Body,
    );
    ui.painter()
        .galley(inner.min, text, ui.visuals().text_color());
    if !value.is_empty() {
        response.on_hover_text(value);
    }
}

fn read_csv(path: &Path) -> Result<Vec<Vec<String>>, csv::Error> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_path(path)?;
    let rows = reader
        .records()
        .map(|row| Ok(row?.iter().map(str::to_string).collect()));
    rows.collect()
}

/// Languages Tesseract has data for, from its usual locations.
fn installed_languages() -> Vec<String> {
    let configured = std::env::var_os("TESSDATA_PREFIX").map(PathBuf::from);
    let usual = [
        "/usr/share/tessdata",
        "/usr/share/tesseract-ocr/5/tessdata",
        "/usr/local/share/tessdata",
        "/opt/homebrew/share/tessdata",
    ];
    let folder = configured
        .into_iter()
        .chain(usual.map(PathBuf::from))
        .find(|f| f.is_dir());
    let Some(entries) = folder.and_then(|f| std::fs::read_dir(f).ok()) else {
        return Vec::new();
    };
    let mut languages: Vec<String> = entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".traineddata").map(str::to_string)
        })
        // These two are for page layout and formulas, not languages.
        .filter(|name| name != "osd" && name != "equ")
        .collect();
    languages.sort();
    languages
}

fn language_name(code: &str) -> &str {
    match code {
        "eng" => "English",
        "fra" => "French",
        "deu" => "German",
        "spa" => "Spanish",
        "ita" => "Italian",
        "por" => "Portuguese",
        "nld" => "Dutch",
        _ => code,
    }
}

/// Opens a file or folder with the system's default application.
fn open(path: &Path) {
    let command = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // A convenience only: nothing is lost if it fails.
    let _ = std::process::Command::new(command).arg(path).spawn();
}
