# Collect local OCR runtime dependencies into src-tauri\resources\ocr for Windows packaging.
param([string]$Dest = "$PSScriptRoot\..\src-tauri\resources\ocr")
$ErrorActionPreference = "Stop"
$tesseract = $env:TESSERACT; if (-not $tesseract) { $tesseract = (Get-Command tesseract.exe -ErrorAction SilentlyContinue).Source }
$pdftoppm = $env:PDFTOPPM; if (-not $pdftoppm) { $pdftoppm = (Get-Command pdftoppm.exe -ErrorAction SilentlyContinue).Source }
if (-not $tesseract) { throw "tesseract.exe not found (set TESSERACT)" }
if (-not $pdftoppm) { throw "pdftoppm.exe not found (set PDFTOPPM)" }
New-Item -ItemType Directory -Force -Path "$Dest\bin", "$Dest\tessdata" | Out-Null
Copy-Item $tesseract "$Dest\bin\tesseract.exe" -Force
Copy-Item $pdftoppm "$Dest\bin\pdftoppm.exe" -Force
$tessdata = $env:TESSDATA; if (-not $tessdata) { $tessdata = Join-Path (Split-Path $tesseract) "tessdata" }
foreach ($lang in "rus","eng","osd") {
  $src = Join-Path $tessdata "$lang.traineddata"
  if (Test-Path $src) { Copy-Item $src "$Dest\tessdata\$lang.traineddata" -Force } else { Write-Warning "$lang.traineddata not found" }
}
Write-Host "OCR resources prepared in $Dest (not tracked in git)."
