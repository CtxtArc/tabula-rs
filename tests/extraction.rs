//! End-to-end tests on synthetic documents. They need the pdfium library in
//! the project root and, for scans, Tesseract with its English data.

use std::path::{Path, PathBuf};
use tabula_rs::{run_extraction, ExtractionConfig, OcrMode};

/// Extracts a fixture and returns the CSV files' names and contents.
fn extract(
    test: &str,
    fixture: &str,
    adjust: impl FnOnce(&mut ExtractionConfig),
) -> anyhow::Result<Vec<(String, String)>> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let output = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let mut cfg = ExtractionConfig::new(fixtures.join(fixture), output);
    adjust(&mut cfg);
    let files = run_extraction(&cfg, |_| {})?.files;
    let name = |f: &Path| f.file_name().unwrap().to_string_lossy().into_owned();
    Ok(files
        .iter()
        .map(|f| (name(f), std::fs::read_to_string(f).unwrap()))
        .collect())
}

fn table_1(rows: std::ops::RangeInclusive<u32>) -> String {
    let mut csv = String::from("Grade,Size,Limits,Limits,Limits\nGrade,Size,Low,High,Mean\n");
    for i in rows {
        csv += &format!("M{i},≤ {i}0,\"{i},5\",±{i},—\n");
    }
    csv
}

const TABLE_2: &str = "\
Grade,Size,Limits,Limits,Limits
Grade,Size,Low,High,Mean
Both,10,\"1,25\",\"2,5\",3
Both,20,4,5,6
A note across the whole table,,,,
";

#[test]
fn digital_pdf() {
    let tables = extract("digital", "tables.pdf", |cfg| cfg.ocr = OcrMode::Never).unwrap();
    assert_eq!(
        tables,
        [
            ("output_page1_table1.csv".to_string(), table_1(1..=12)),
            ("output_page3_table1.csv".to_string(), TABLE_2.to_string()),
        ]
    );
}

#[test]
fn pages_can_be_kept_apart() {
    let tables = extract("apart", "tables.pdf", |cfg| {
        cfg.join_pages = false;
        cfg.pages = vec![1, 2];
    })
    .unwrap();
    let contents: Vec<_> = tables.into_iter().map(|(_, csv)| csv).collect();
    assert_eq!(contents, [table_1(1..=8), table_1(9..=12)]);
}

#[test]
fn missing_pages_are_reported() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tables.pdf");
    let output = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("missing");
    let mut cfg = ExtractionConfig::new(fixture, output);
    cfg.pages = vec![4, 99];
    let result = run_extraction(&cfg, |_| {}).unwrap();
    assert_eq!((result.files.len(), result.failed_pages), (0, vec![99]));
}

/// OCR output varies a little between Tesseract versions, so this checks the
/// structure exactly and allows a few misread cells.
#[cfg(feature = "ocr")]
#[test]
fn tilted_scan() {
    let tables = extract("scan", "scan.pdf", |_| {}).unwrap();
    assert_eq!(tables.len(), 1);
    let expected = table_1(1..=8);
    let cells = |csv: &str| -> Vec<Vec<String>> {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .from_reader(csv.as_bytes());
        reader
            .records()
            .map(|r| r.unwrap().iter().map(str::to_string).collect())
            .collect()
    };
    let (expected, actual) = (cells(&expected), cells(&tables[0].1));
    assert_eq!(actual.len(), expected.len());
    let strip = |s: &str| s.replace(' ', "");
    let wrong: Vec<_> = actual
        .iter()
        .flatten()
        .zip(expected.iter().flatten())
        .filter(|(a, b)| strip(a) != strip(b))
        .collect();
    assert!(wrong.len() <= 5, "misread: {wrong:?}");
}

#[cfg(feature = "ocr")]
#[test]
fn unknown_language_is_an_error() {
    let error = extract("language", "scan.pdf", |cfg| cfg.lang = "zzz".into()).unwrap_err();
    assert!(format!("{error:#}").contains("zzz"));
}
