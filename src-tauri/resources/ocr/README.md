# OCR runtime resources

Run `scripts/prepare-ocr-resources.sh` on macOS/Linux (or `scripts/prepare-ocr-resources.ps1` on Windows)
before packaging to populate this directory with the bundled local OCR dependencies:

- `bin/tesseract` (or `tesseract.exe`) — Tesseract 5
- `bin/pdftoppm` (or `pdftoppm.exe`) — Poppler renderer for scanned PDFs
- `tessdata/rus.traineddata`, `eng.traineddata`, `osd.traineddata`
- platform runtime libraries required by the binaries

The application resolves these files from Tauri's resource directory (`ocr/bin`) before PATH.
Large binaries and traineddata are intentionally not committed to git.

## Windows x64 packaging

Use trusted complete Tesseract 5 and Poppler distributions. Set `TESSERACT`, `PDFTOPPM` and, when needed, `TESSDATA` to their paths. Run the PowerShell preparation script. It requires all three language files, copies neighboring DLLs into separate runtime directories (`bin/tesseract` and `bin/poppler`) and checks the tools with a minimal PATH. Additional distribution-specific resources and license notices may be necessary. Verify OCR on an actual scanned PDF in a clean Windows installation before distributing. The normal CI test installer does not include these external runtimes unless they are prepared separately.
