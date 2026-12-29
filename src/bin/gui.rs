use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use tabula_rs::pipeline::parse_page_ranges;
use tabula_rs::{run_extraction, ExtractionConfig, ProgressEvent};

enum Message {
    Progress(ProgressEvent),
    Done(String),
}

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([560.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Tabula-RS",
        native_options,
        Box::new(|_cc| Ok(Box::new(TabulaApp::default()))),
    )
}

struct TabulaApp {
    pdf_path: Option<PathBuf>,
    output_dir: Option<PathBuf>,
    pages_input: String,
    lang: String,

    log: Vec<String>,
    output_files: Vec<PathBuf>,
    running: bool,
    progress_rx: Option<Receiver<Message>>,
}

impl Default for TabulaApp {
    fn default() -> Self {
        Self {
            pdf_path: None,
            output_dir: None,
            pages_input: String::new(),
            lang: "eng".to_string(),
            log: Vec::new(),
            output_files: Vec::new(),
            running: false,
            progress_rx: None,
        }
    }
}

impl TabulaApp {
    fn start_extraction(&mut self, ctx: &egui::Context) {
        self.log.clear();
        self.output_files.clear();

        let Some(pdf_path) = self.pdf_path.clone() else {
            self.log.push("Please choose a PDF file first.".into());
            return;
        };
        let Some(output_dir) = self.output_dir.clone() else {
            self.log
                .push("Please choose an output folder first.".into());
            return;
        };

        let pages = if self.pages_input.trim().is_empty() {
            Vec::new()
        } else {
            match parse_page_ranges(&self.pages_input) {
                Ok(pages) => pages,
                Err(e) => {
                    self.log.push(e.to_string());
                    return;
                }
            }
        };

        let cfg = ExtractionConfig {
            pages,
            lang: self.lang.trim().to_string(),
            ..ExtractionConfig::new(pdf_path, output_dir)
        };

        let (tx, rx): (Sender<Message>, Receiver<Message>) = std::sync::mpsc::channel();
        self.progress_rx = Some(rx);
        self.running = true;

        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Sending only fails once the window is closed.
            let send = |message| {
                let _ = tx.send(message);
                ctx.request_repaint();
            };
            let summary = match run_extraction(&cfg, |event| send(Message::Progress(event))) {
                Ok(result) => format!("Done. {} table(s) extracted.", result.files.len()),
                Err(e) => format!("Error: {e:#}"),
            };
            send(Message::Done(summary));
        });
    }

    fn drain_progress(&mut self) {
        let Some(rx) = &self.progress_rx else { return };
        loop {
            match rx.try_recv() {
                Ok(Message::Progress(event)) => match event {
                    ProgressEvent::PageDone {
                        page,
                        tables,
                        used_ocr,
                    } => {
                        let how = if used_ocr { " (OCR)" } else { "" };
                        self.log
                            .push(format!("Page {page}: {tables} table(s){how}"));
                    }
                    ProgressEvent::PageFailed { page, error } => {
                        self.log.push(format!("Page {page} failed: {error}"));
                    }
                    ProgressEvent::TableWritten {
                        path, rows, cols, ..
                    } => {
                        self.log
                            .push(format!("Saved {} ({rows}x{cols})", path.display()));
                        self.output_files.push(path);
                    }
                },
                Ok(Message::Done(summary)) => {
                    self.log.push(summary);
                    break;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.log
                        .push("Error: the extraction stopped unexpectedly.".into());
                    break;
                }
            }
        }
        self.running = false;
        self.progress_rx = None;
    }
}

impl eframe::App for TabulaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_progress();

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Tabula-RS — PDF Table Extractor");
            ui.add_space(8.0);

            egui::Grid::new("inputs_grid")
                .num_columns(3)
                .spacing([8.0, 8.0])
                .show(ui, |ui| {
                    ui.label("PDF file:");
                    ui.label(
                        self.pdf_path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "(none selected)".to_string()),
                    );
                    if ui.button("Browse…").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("PDF", &["pdf"])
                            .pick_file()
                        {
                            self.pdf_path = Some(path);
                        }
                    }
                    ui.end_row();

                    ui.label("Output folder:");
                    ui.label(
                        self.output_dir
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "(none selected)".to_string()),
                    );
                    if ui.button("Browse…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            self.output_dir = Some(path);
                        }
                    }
                    ui.end_row();

                    ui.label("Pages:");
                    ui.text_edit_singleline(&mut self.pages_input);
                    ui.label("e.g. 1,3-5,32 (empty: all)");
                    ui.end_row();

                    ui.label("OCR language:");
                    ui.text_edit_singleline(&mut self.lang);
                    ui.label("tesseract code, e.g. eng, fra");
                    ui.end_row();
                });

            ui.add_space(12.0);

            ui.add_enabled_ui(!self.running, |ui| {
                if ui.button("Extract Tables").clicked() {
                    self.start_extraction(ctx);
                }
            });

            if self.running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Extracting…");
                });
            }

            ui.add_space(12.0);
            ui.separator();
            ui.label("Log:");

            egui::ScrollArea::vertical()
                .max_height(220.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.log {
                        ui.label(line);
                    }
                });

            if !self.output_files.is_empty() {
                ui.separator();
                ui.label(format!("{} file(s) written:", self.output_files.len()));
                for f in &self.output_files {
                    ui.label(f.display().to_string());
                }
                if let Some(dir) = &self.output_dir {
                    if ui.button("Open output folder").clicked() {
                        open_folder(dir);
                    }
                }
            }
        });
    }
}

/// Opens a folder in the OS file manager. Best-effort; errors are ignored
/// since this is a convenience action, not a critical one.
fn open_folder(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(path).spawn();

    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();

    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
}
