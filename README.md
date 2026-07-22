# tabula-rs

A Rust tool for extracting tabular data from PDF documents using visual detection and OCR — available both as a CLI and as a cross-platform desktop GUI (Windows/Linux).

The pipeline rasterizes PDF pages using `pdfium`, detects table bounding boxes via an ONNX model (`ort`), slices the internal grid using a pixel-intensity projection algorithm, and extracts cell data via Tesseract OCR to output CSV files.

## Project layout

```
src/
  lib.rs          # shared library crate (tabula_rs)
  pipeline.rs      # orchestration: detect -> slice -> OCR -> CSV, shared by CLI & GUI
  pdf.rs           # pdfium page rasterization
  inference.rs     # ONNX table detection + NMS
  structure.rs      # grid-line detection (projection profile)
  ocr.rs           # per-cell Tesseract OCR
  geometry.rs      # bounding box / IoU helpers
  bin/
    cli.rs         # command-line binary (tabula-rs)
    gui.rs         # desktop GUI binary (tabula-rs-gui), built with egui/eframe
```

Both binaries share the same `pipeline::run_extraction` function, so any fix or improvement to the detection/OCR logic benefits both.

## System Dependencies

This project relies on C/C++ shared libraries that must be installed on your host system.

### 1. Tesseract

Requires the core Tesseract engine, development headers, and target language data.

* **Arch Linux:**
```bash
sudo pacman -S tesseract tesseract-data-eng tesseract-data-fra
```

* **Ubuntu/Debian:**
```bash
sudo apt install tesseract-ocr libtesseract-dev tesseract-ocr-eng tesseract-ocr-fra
```

* **Windows:**
  Install Tesseract via the [UB-Mannheim installer](https://github.com/UB-Mannheim/tesseract/wiki), which ships prebuilt DLLs and language data. Add the install directory (containing `libtesseract-5.dll` or similar) to your `PATH`, and set the `TESSDATA_PREFIX` environment variable to the `tessdata` folder. You'll also need the Tesseract headers/`.lib` for linking at build time — the `vcpkg` package `tesseract` is the simplest route if you're using MSVC.

### 2. Pdfium

Requires the pre-compiled Google Pdfium shared library.

1. Download the binary for your OS/architecture from [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases).
2. Linux: place `libpdfium.so` in your project root (or `/usr/local/lib/`).
3. Windows: place `pdfium.dll` in your project root, or next to the built `.exe`.

### 3. GUI windowing dependencies (Linux only)

The `tabula-rs-gui` binary uses `eframe`/`egui` for the window and `rfd` for native file/folder pickers. On Linux these need:

```bash
sudo apt install libgtk-3-dev libxkbcommon-dev libssl-dev
```

Windows and macOS don't need anything extra beyond a standard Rust toolchain — `eframe` uses native Win32/Cocoa windowing there.

---

## Model Setup

The pipeline requires an ONNX-formatted table detection model at `models/table_detector.onnx` (already included in this project). To regenerate it from a compatible YOLOv8 model:

```bash
pip install ultralytics huggingface_hub
python models/export.py
```

---

## Build

```bash
cargo build --release
```

This builds both binaries:
- `target/release/tabula-rs` — CLI
- `target/release/tabula-rs-gui` — desktop GUI

## Usage

### GUI

```bash
# Just make sure libpdfium.so (Linux) or pdfium.dll (Windows) is either
# next to the built executable, or in your current directory.
./target/release/tabula-rs-gui        # Linux
.\target\release\tabula-rs-gui.exe    # Windows
```

Pick your PDF, pick an output folder, type the pages you want (e.g. `1,3-5,32`), and hit **Extract Tables**. The log panel shows progress live; a button appears afterwards to open the output folder.

### CLI

```bash
./target/release/tabula-rs [OPTIONS] --file <FILE> --pages <PAGES>...
```

#### Options

* `-f, --file <FILE>`: Path to the target PDF file.
* `-p, --pages <PAGES>...`: Space-separated list of pages to process (1-indexed).
* `-o, --output <OUTPUT>`: Directory extracted CSVs are written to (default: current directory, created if missing).
* `-l, --lang <LANG>`: Tesseract language code (default: `eng`).
* `-m, --model <MODEL>`: Path to the ONNX vision model (default: `models/table_detector.onnx`).

#### Example

Extract tables from pages 32 and 33 of a French document into `./out`:

```bash
./target/release/tabula-rs -f assets/NF_EN_10253-2.pdf -p 32 33 -l fra -o out
```

### Output

Extracted tables are saved as `output_page<N>_table<X>.csv` in the chosen output directory.

---

## Getting Linux + Windows builds without owning both OSes

There's no such thing as a single binary that runs on both Linux and Windows — native code always needs a build per target OS, whatever GUI toolkit you use. `.github/workflows/build.yml` sets up the standard way around that: it builds `tabula-rs` on a real Linux runner and a real Windows runner, both hosted free by GitHub, every time you push.

To use it:

1. Push this project to a GitHub repository (public or private — Actions works on both; private repos get a generous free minutes quota).
2. Go to the repo's **Actions** tab. The workflow runs automatically on push, or click **"Run workflow"** to trigger it manually any time.
3. Once it finishes (a few minutes), open the run and download the `tabula-rs-linux-x64` and `tabula-rs-windows-x64` artifacts from the **Artifacts** section at the bottom of the run summary. Each zip contains both binaries, `libpdfium.so`/`pdfium.dll` already in place, the ONNX model, and this README.

Heads up: the Windows job installs Tesseract via `vcpkg`, which is the fiddliest part of this whole build — it wasn't possible to test-run this workflow before handing it to you, so if the Windows job fails, paste me the log and I'll fix the workflow directly.

---



* **Bordered tables only.** `structure.rs` detects grid cells via ruling-line projection profiles. Tables without visible borders (common in invoices, whitespace-separated reports) won't produce a grid and will be skipped with a "no grid detected" message. Adding a fallback based on OCR word-position clustering would extend coverage to borderless tables.
* **Non-letterboxed resize before detection.** `inference.rs` resizes pages directly to a square before running the ONNX model. If the underlying YOLO model was exported expecting letterboxed (aspect-preserving, padded) input, detection accuracy on very non-square pages may be slightly reduced. Worth validating against your specific exported model.
* **Per-cell Tesseract re-initialization.** `ocr.rs` creates a new `Tesseract` instance for every cell rather than reusing one across a table, which is simpler but slower on large tables.

## Notes for building the GUI

- Windows and Linux are the primary targets; this hasn't been tested on macOS but `eframe` supports it, so it likely only needs `pdfium`/Tesseract set up the macOS way.
- No CI/compiler was available in the environment this was written in, so it hasn't been build-tested — please run `cargo build --release` and report back if anything doesn't compile; the module boundaries are small enough that fixes should be quick.
