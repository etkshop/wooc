#!/usr/bin/env bash
# Collect local OCR runtime dependencies into src-tauri/resources/ocr for packaging.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:-$ROOT/src-tauri/resources/ocr}"
TESSERACT="${TESSERACT:-$(command -v tesseract || true)}"
PDFTOPPM="${PDFTOPPM:-$(command -v pdftoppm || true)}"
TESSDATA="${TESSDATA:-}"
if [[ -z "$TESSERACT" || ! -x "$TESSERACT" ]]; then echo "tesseract not found (set TESSERACT)" >&2; exit 1; fi
if [[ -z "$PDFTOPPM" || ! -x "$PDFTOPPM" ]]; then echo "pdftoppm not found (set PDFTOPPM)" >&2; exit 1; fi
if [[ -z "$TESSDATA" ]]; then
  for candidate in "$(dirname "$TESSERACT")/../share/tessdata" /opt/homebrew/share/tessdata /usr/share/tesseract-ocr/5/tessdata /usr/share/tessdata /usr/local/share/tessdata; do
    if [[ -f "$candidate/rus.traineddata" ]]; then TESSDATA="$candidate"; break; fi
  done
fi
mkdir -p "$DEST/bin" "$DEST/tessdata"
cp "$TESSERACT" "$DEST/bin/"
cp "$PDFTOPPM" "$DEST/bin/"
for lang in rus eng osd; do
  if [[ -n "$TESSDATA" && -f "$TESSDATA/$lang.traineddata" ]]; then cp "$TESSDATA/$lang.traineddata" "$DEST/tessdata/"; else echo "warning: $lang.traineddata not found" >&2; fi
done
if [[ "$(uname -s)" == "Darwin" && -x /usr/bin/otool ]]; then
  for tool in tesseract pdftoppm; do
    otool -L "$DEST/bin/$tool" 2>/dev/null | awk 'NR>1 {print $1}' | while read -r lib; do
      case "$lib" in /System/*|/usr/lib/*) continue;; esac
      if [[ -f "$lib" ]]; then cp -n "$lib" "$DEST/bin/" || true; fi
    done
  done
elif command -v ldd >/dev/null 2>&1; then
  for tool in tesseract pdftoppm; do
    ldd "$DEST/bin/$tool" 2>/dev/null | awk '/=> \//{print $3}' | while read -r lib; do
      case "$lib" in /lib/*|/usr/lib/*) continue;; esac
      cp -n "$lib" "$DEST/bin/" || true
    done
  done
fi
echo "OCR resources prepared in $DEST (binaries/tessdata are not tracked in git)."
