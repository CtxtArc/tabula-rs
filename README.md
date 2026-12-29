# tabula-rs

[![CI](https://github.com/CtxtArc/tabula-rs/actions/workflows/rust.yml/badge.svg)](https://github.com/CtxtArc/tabula-rs/actions/workflows/rust.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Extract tables from PDF files to CSV, from the command line or a desktop app. Works on digital PDFs and on scans, entirely on your own machine.

![The desktop app previewing an extracted table](docs/screenshot.png)

## Features

- **Exact values from digital PDFs.** Text and table lines are read from the file itself, not guessed from an image.
- **Scan support.** Tilted pages are straightened, table lines are found in the image, and cells are read with [Tesseract](https://github.com/tesseract-ocr/tesseract).
- **Complex layouts.** Merged cells, multi-level headers, and dotted or partial borders.
- **Tables across pages.** A table that continues on the next page is saved as one file, without repeated headers.
- **Fast and small.** Digital pages take a few milliseconds each, and the command-line program is under 2 MB, plus the pdfium library.

## Installation

There are no packaged releases yet, so build from source with a recent stable [Rust toolchain](https://rustup.rs).

### 1. Install the dependencies

**Arch Linux**

```bash
sudo pacman -S tesseract tesseract-data-eng clang pkgconf
```

**Debian and Ubuntu**

```bash
sudo apt install libtesseract-dev libleptonica-dev tesseract-ocr-eng clang libclang-dev pkg-config
# Desktop app only
sudo apt install libgtk-3-dev libxkbcommon-dev
```

**Windows**

Install LLVM, then Tesseract through [vcpkg](https://vcpkg.io):

```powershell
vcpkg install tesseract:x64-windows leptonica:x64-windows
```

Set `VCPKG_ROOT` to your vcpkg folder and `VCPKGRS_DYNAMIC` to `1` before building. To read scans, download [language data](https://github.com/tesseract-ocr/tessdata_fast) and set `TESSDATA_PREFIX` to the folder containing it.

### 2. Build

```bash
git clone https://github.com/CtxtArc/tabula-rs
cd tabula-rs
cargo build --release --features gui
```

The programs are created in `target/release`.

| Build | Command |
|---|---|
| Command line and desktop app | `cargo build --release --features gui` |
| Command line only | `cargo build --release` |
| Command line, digital PDFs only (no Tesseract) | `cargo build --release --no-default-features` |

### 3. Provide pdfium

The [pdfium](https://pdfium.googlesource.com/pdfium/) library must be next to the program, in the current directory, or installed on the system. The repository includes `libpdfium.so` for 64-bit Linux. For other systems, download it from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases).

## Usage

### Desktop app

Start `tabula-rs-gui`, drop a PDF on the window and select **Extract tables**. Tables are saved in a folder next to the PDF and can be previewed in the app.

### Command line

```bash
# Every page, into the current directory
tabula-rs -f report.pdf

# Selected pages, into ./out
tabula-rs -f report.pdf -p 3 26-41 -o out

# A scanned document in French
tabula-rs -f scan.pdf -l fra
```

| Option | Description | Default |
|---|---|---|
| `-f`, `--file <FILE>` | PDF to read | required |
| `-p`, `--pages <PAGES>` | Pages to process, e.g. `1 3-5` or `1,3-5` | all |
| `-o`, `--output <DIR>` | Where to save the CSV files | current directory |
| `-l`, `--lang <LANG>` | OCR language, e.g. `eng`, `fra` or `eng+fra` | `eng` |
| `--ocr <MODE>` | `auto`, `always` or `never` | `auto` |
| `--dpi <DPI>` | Resolution used for OCR | `300` |
| `--no-join` | Keep tables that span several pages in separate files | off |

The exit code is non-zero if a page could not be read.

> **Garbled text?** Some PDFs look right on screen but contain unusable text. Use `--ocr always` to read the page image instead.

## Output

Each table is saved as `output_page<N>_table<X>.csv`, where `N` is the page it starts on.

```csv
Grade,Size,Limits,Limits,Limits
Grade,Size,Low,High,Mean
Both,10,"1,25","2,5",3
Both,20,4,5,6
A note across the whole table,,,,
```

- The value of a merged cell is repeated in every row and column it covers, so each row can be used on its own.
- Text spanning the full width of a table is written once, in the first column.
- Tables on consecutive pages are joined when all their header rows match and the second has no caption of its own.

## Limitations

- Only tables with drawn lines are detected. Tables laid out with spacing or shading alone are not.
- OCR is not perfect. Subscripts, footnote marks and symbols such as `×` are the most common errors, but digits can be misread too. Check scanned results before relying on them.

## How it works

1. **Find the lines**, from the PDF's vector graphics or, for scans, from the page image.
2. **Build the grid** from connected lines. Missing segments reveal merged cells.
3. **Fill the cells** with the PDF's own text, or with OCR when there is none or it is unreadable.
4. **Join** tables that continue on the next page, and write the CSV files.

| Module | Role |
|---|---|
| `src/pdf.rs` | Reads text and lines from PDFs, renders pages |
| `src/raster.rs` | Straightens scans and finds their lines |
| `src/grid.rs` | Turns lines into tables and cells |
| `src/text.rs` | Assigns PDF text to cells |
| `src/ocr.rs`, `src/repair.rs` | Reads cells with OCR and corrects common mistakes |
| `src/pipeline.rs` | Runs the whole process |
| `src/bin/` | Command line and desktop app |

## Development

```bash
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```

The tests run on synthetic documents in `tests/fixtures` and need Tesseract's English data. Please include a test with bug fixes where possible, and do not attach confidential PDFs to issues.

## License

Released under the [MIT License](LICENSE).

tabula-rs builds on [pdfium](https://pdfium.googlesource.com/pdfium/), [Tesseract](https://github.com/tesseract-ocr/tesseract) and [egui](https://github.com/emilk/egui), which have their own licenses. It is not affiliated with the [Tabula](https://tabula.technology) project.
