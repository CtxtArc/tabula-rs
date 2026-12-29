use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use std::process::ExitCode;

use tabula_rs::pipeline::parse_page_ranges;
use tabula_rs::{run_extraction, ExtractionConfig, OcrMode, ProgressEvent};

/// Extract bordered tables from a PDF, digital or scanned, to CSV files
#[derive(Parser, Debug)]
#[command(author, version, about)]
struct Cli {
    /// PDF file to read
    #[arg(short, long)]
    file: PathBuf,

    /// Pages to process, e.g. -p 1 3-5 or -p 1,3-5 [default: all]
    #[arg(short, long, num_args = 1..)]
    pages: Vec<String>,

    /// Directory for the CSV files (created if missing)
    #[arg(short, long, default_value = ".")]
    output: PathBuf,

    /// OCR language, e.g. eng, fra or eng+fra
    #[arg(short, long, default_value = "eng")]
    lang: String,

    /// When to use OCR
    #[arg(long, value_enum, default_value = "auto")]
    ocr: OcrMode,

    /// Resolution used for OCR
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u16).range(72..=1200))]
    dpi: u16,

    /// Write one file per page, even for tables that span several
    #[arg(long)]
    no_join: bool,
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let pages = if cli.pages.is_empty() {
        Vec::new()
    } else {
        parse_page_ranges(&cli.pages.join(","))?
    };
    let cfg = ExtractionConfig {
        pages,
        lang: cli.lang,
        ocr: cli.ocr,
        dpi: cli.dpi.into(),
        join_pages: !cli.no_join,
        ..ExtractionConfig::new(cli.file, cli.output)
    };

    let result = run_extraction(&cfg, |event| match event {
        ProgressEvent::Started { .. } | ProgressEvent::PageDone { .. } => {}
        ProgressEvent::PageFailed { page, error } => eprintln!("Page {page}: {error}"),
        ProgressEvent::TableWritten {
            path,
            first_page,
            last_page,
            rows,
            cols,
        } => {
            let pages = if first_page == last_page {
                format!("page {first_page}")
            } else {
                format!("pages {first_page}-{last_page}")
            };
            println!("{} ({pages}, {rows}x{cols})", path.display());
        }
    })?;

    println!("{} table(s) extracted", result.files.len());
    Ok(if result.failed_pages.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
