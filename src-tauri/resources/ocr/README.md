# OCR runtime resources

Run `scripts/prepare-ocr-resources.sh` on macOS/Linux (or `scripts/prepare-ocr-resources.ps1` on Windows)
before packaging to populate this directory with the bundled local OCR dependencies:

- `bin/tesseract` (or `tesseract.exe`) — Tesseract 5
- `bin/pdftoppm` (or `pdftoppm.exe`) — Poppler renderer for scanned PDFs
- `tessdata/rus.traineddata`, `eng.traineddata`, `osd.traineddata`
- platform runtime libraries required by the binaries

The application resolves these files from Tauri's resource directory (`ocr/bin`) before PATH.
Large binaries and traineddata are intentionally not committed to git.
