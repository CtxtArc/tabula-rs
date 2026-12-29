# tabula-rs

Extracts bordered tables from PDFs to CSV, from the command line or a small desktop app.

- **Digital PDFs**: uses the document's own lines and text, so values are exact and a page takes milliseconds.
- **Scans**: straightens the page, finds the lines in the image and reads the cells with Tesseract.
- Handles merged cells, multi-level headers, dotted and partial borders, and tables that continue over several pages.

## Usage

```bash
tabula-rs -f report.pdf                       # every page, CSVs in the current directory
tabula-rs -f report.pdf -p 3 26-41 -o out     # some pages, into ./out
tabula-rs -f scan.pdf -l fra                  # a scan in French
```

| Option | Meaning |
|---|---|
| `-f, --file` | PDF to read |
| `-p, --pages` | Pages, e.g. `1 3-5` or `1,3-5` (default: all) |
| `-o, --output` | Output directory (default: current) |
| `-l, --lang` | Tesseract language, e.g. `eng`, `fra`, `eng+fra` (default: `eng`) |
| `--ocr` | `auto`, `always` or `never` (default: `auto`) |
| `--dpi` | Resolution used for OCR (default: 300) |
| `--no-join` | One file per page, even for tables that span several |

`tabula-rs-gui` is the desktop app: drop a PDF on it, extract, and preview the tables. By default they are saved in a folder next to the PDF.

If a PDF looks fine on screen but gives garbled text, its text layer is broken: use `--ocr always`.

### Output

Files are named `output_page<N>_table<X>.csv` after the page a table starts on.

- A merged cell's value is repeated in every row and column it covers, so rows can be filtered on their own.
- A note or title spanning the full width is written once, in the first column.
- A table continuing on the next page is appended to the same file, without its repeated header. This requires every header row to match and no new caption ("Table 4", "Tableau 4", ...).

## Install

You need the pdfium library next to the executable or in the current directory. This repository includes it for 64-bit Linux; for other systems, get it from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases).

Scans also need Tesseract 5 and its language data:

```bash
sudo pacman -S tesseract tesseract-data-eng clang                                        # Arch
sudo apt install libtesseract-dev libleptonica-dev tesseract-ocr-eng clang pkg-config    # Debian, Ubuntu
```

On Windows, install `tesseract:x64-windows` with vcpkg, and set `TESSDATA_PREFIX` to a folder containing the language data.

```bash
cargo build --release                         # command line
cargo build --release --features gui          # and the desktop app
cargo build --release --no-default-features   # digital PDFs only, without Tesseract
```

On Linux the desktop app also needs `libgtk-3-dev` and `libxkbcommon-dev`.

## Limitations

- Tables need ruling lines. Tables laid out with whitespace or shading alone are not detected.
- OCR makes mistakes, mostly in subscripts, footnote marks and symbols such as `×`. Check scanned results before relying on them.

## Development

```bash
cargo test
```

| File | Role |
|---|---|
| `src/pdf.rs` | Reads characters and lines from the PDF, renders pages |
| `src/raster.rs` | Straightens scans and finds their lines |
| `src/grid.rs` | Turns lines into cells |
| `src/text.rs` | Puts the PDF's characters into cells |
| `src/ocr.rs`, `src/repair.rs` | Reads cells from images, corrects common mistakes |
| `src/pipeline.rs` | Ties it together, joins pages, writes CSV |

## License

[MIT](LICENSE)
