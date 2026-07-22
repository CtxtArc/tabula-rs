use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;

use tabula_rs::pipeline::{run_extraction, ExtractionConfig, ProgressEvent};

/// Tabula-RS: A bare-metal visual PDF table extraction tool
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Cli {
    /// Path to the target PDF file
    #[arg(short, long)]
    file: String,

    /// Pages to process (1-indexed). Use space separation for multiple: -p 1 32
    #[arg(short, long, num_args = 1..)]
    pages: Vec<u16>,

    /// Directory extracted CSV files are written to (created if missing)
    #[arg(short, long, default_value = ".")]
    output: PathBuf,

    /// OCR Language (e.g., 'eng', 'fra')
    #[arg(short, long, default_value = "eng")]
    lang: String,

    /// Path to the ONNX vision model
    #[arg(short, long, default_value = "models/table_detector.onnx")]
    model: String,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    let cfg = ExtractionConfig {
        pdf_path: cli.file,
        output_dir: cli.output,
        pages: cli.pages,
        lang: cli.lang,
        model_path: cli.model,
        dpi: 300.0,
    };

    let result = run_extraction(&cfg, |event| match event {
        ProgressEvent::Log(msg) => println!("{msg}"),
        ProgressEvent::PageStarted { page, .. } => println!("\n=== Processing Page {page} ==="),
        ProgressEvent::TablesDetected { count, .. } => println!("-> Found {count} table(s)"),
        ProgressEvent::TableFound { .. } => {}
        ProgressEvent::TableExtracted { index, rows, cols, .. } => {
            println!("   [Table {index}] Slicing {rows}x{cols} grid & running OCR...")
        }
        ProgressEvent::NoGridDetected { index, .. } => {
            println!("   [Table {index}] No grid detected.")
        }
        ProgressEvent::FileWritten(path) => println!("✅ Saved -> {}", path.display()),
        ProgressEvent::PageFailed { page, error } => {
            eprintln!("Failed to rasterize page {page}: {error}")
        }
        ProgressEvent::Finished { files_written } => {
            println!("\nDone. {files_written} file(s) written.")
        }
    });

    match result {
        Ok(_) => Ok(()),
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
    }
}
