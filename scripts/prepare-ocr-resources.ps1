# Collect local OCR runtimes for Windows x64 packaging. Use trusted complete distributions.
param([string]$Dest = "$PSScriptRoot\..\src-tauri\resources\ocr")
$ErrorActionPreference = "Stop"
$tesseract = $env:TESSERACT
if (-not $tesseract) { $tesseract = (Get-Command tesseract.exe -ErrorAction SilentlyContinue).Source }
$pdftoppm = $env:PDFTOPPM
if (-not $pdftoppm) { $pdftoppm = (Get-Command pdftoppm.exe -ErrorAction SilentlyContinue).Source }
if (-not $tesseract -or -not (Test-Path -LiteralPath $tesseract -PathType Leaf)) { throw "tesseract.exe not found (set TESSERACT)" }
if (-not $pdftoppm -or -not (Test-Path -LiteralPath $pdftoppm -PathType Leaf)) { throw "pdftoppm.exe not found (set PDFTOPPM)" }
$tessdata = $env:TESSDATA
if (-not $tessdata) { $tessdata = Join-Path (Split-Path $tesseract) "tessdata" }
foreach ($lang in "rus","eng","osd") {
  if (-not (Test-Path -LiteralPath (Join-Path $tessdata "$lang.traineddata") -PathType Leaf)) { throw "Missing $lang.traineddata in $tessdata" }
}
# Separate DLL namespaces: Poppler and Tesseract can ship incompatible DLLs with the same filename.
$tessBin = Join-Path $Dest "bin\tesseract"
$pdfBin = Join-Path $Dest "bin\poppler"
$languageDir = Join-Path $Dest "tessdata"
New-Item -ItemType Directory -Force -Path $tessBin,$pdfBin,$languageDir | Out-Null
function Copy-Runtime([string]$Exe,[string]$Target,[string]$Name) {
  $source = Split-Path -Parent (Resolve-Path -LiteralPath $Exe).Path
  Copy-Item -LiteralPath $Exe -Destination (Join-Path $Target $Name) -Force
  Get-ChildItem -LiteralPath $source -File -Filter "*.dll" | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $Target $_.Name) -Force
  }
  # Keep the distribution's license notices when present. Review redistribution terms before release.
  Get-ChildItem -LiteralPath $source -File | Where-Object { $_.Name -match '^(LICENSE|COPYING|NOTICE)' } | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $Target $_.Name) -Force
  }
}
Copy-Runtime $tesseract $tessBin "tesseract.exe"
Copy-Runtime $pdftoppm $pdfBin "pdftoppm.exe"
foreach ($lang in "rus","eng","osd") {
  Copy-Item -LiteralPath (Join-Path $tessdata "$lang.traineddata") -Destination $languageDir -Force
}
# Do not allow tools installed on the developer machine to hide missing bundled DLLs.
$previousPath = $env:PATH
try {
  $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
  & (Join-Path $tessBin "tesseract.exe") --version
  if ($LASTEXITCODE -ne 0) { throw "Bundled Tesseract failed (exit $LASTEXITCODE)" }
  & (Join-Path $tessBin "tesseract.exe") --tessdata-dir $languageDir --list-langs
  if ($LASTEXITCODE -ne 0) { throw "Bundled Tesseract language check failed" }
  & (Join-Path $pdfBin "pdftoppm.exe") -v
  if ($LASTEXITCODE -ne 0) { throw "Bundled Poppler failed (exit $LASTEXITCODE)" }
} finally { $env:PATH = $previousPath }
Write-Host "OCR runtimes prepared in $Dest. Validate actual scan recognition on clean Windows before release."
