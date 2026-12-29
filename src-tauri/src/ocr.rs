//! Local-only OCR pipeline for images and scanned PDF pages.
//! Engines are external local executables (Tesseract 5 for text, Poppler for PDF
//! rasterisation); no network requests are made and all inputs are bounded.
use rusqlite::{Connection, OptionalExtension, params, TransactionBehavior};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(super) const ENGINE: &str = "tesseract";
pub(super) const VERSION: &str = "1";
pub(super) const LANGUAGE: &str = "rus+eng";
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PAGES: usize = 50;
const MAX_OUTPUT: usize = 8 * 1024 * 1024;
const MAX_LINES_PER_PAGE: usize = 500;
const MAX_LINE_CHARS: usize = 1000;
const JOB_TIMEOUT: Duration = Duration::from_secs(45);

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version >= 21 {
        return Ok(db);
    }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        db.execute_batch(include_str!("../migrations/0021_ocr.sql"))
            .map_err(|e| e.to_string())?;
        db.execute(
            "INSERT OR IGNORE INTO storage_migrations(version) VALUES(21)",
            [],
        )
        .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=21;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            db.execute_batch("COMMIT;").map_err(|e| e.to_string())?;
            Ok(db)
        }
        Err(error) => {
            let _ = db.execute_batch("ROLLBACK;");
            Err(error)
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(super) struct OcrLine {
    pub text: String,
    pub confidence: f64,
    pub bbox: [i32; 4],
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(super) struct OcrPageResult {
    pub page: u32,
    pub rotation: i32,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub lines: Vec<OcrLine>,
}

pub(super) trait OcrEngine {
    fn name(&self) -> String;
    fn recognize(&self, filename: &str, bytes: &[u8]) -> Result<Vec<OcrPageResult>, String>;
}

// SHA-256 (FIPS 180-4) for immutable image hashes; avoids new runtime dependencies.
pub(crate) fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut data = input.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).take(16).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(temp1);
            d = c; c = b; b = a; a = temp1.wrapping_add(temp2);
        }
        for (slot, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }
    h.iter().map(|w| format!("{w:08x}")).collect()
}

fn resource_tool(resource_dir: Option<&Path>, name: &str) -> Option<PathBuf> {
    let dir = resource_dir?;
    let names: Vec<String> = if cfg!(target_os = "windows") {
        vec![name.to_string(), format!("{name}.exe")]
    } else {
        vec![name.to_string()]
    };
    // Windows packaging isolates each tool and its DLLs in a separate directory.
    let isolated = if name == "pdftoppm" { "poppler" } else { name };
    for root in ["bin", "ocr/bin", "resources/ocr/bin", "resources/bin"] {
        for file in &names {
            let candidate = dir.join(root).join(isolated).join(file);
            if candidate.is_file() { return Some(candidate); }
        }
    }
    for sub in ["bin", "", "ocr/bin", "ocr", "resources/ocr/bin", "resources/ocr", "resources/bin", "resources"] {
        for file in &names {
            let candidate = if sub.is_empty() { dir.join(file) } else { dir.join(sub).join(file) };
            if candidate.is_file() { return Some(candidate); }
        }
    }
    None
}

fn tool_paths(resource_dir: Option<&Path>, name: &str, env_key: &str, extra: &[&str]) -> Option<PathBuf> {
    if let Some(value) = std::env::var_os(env_key) {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(path) = resource_tool(resource_dir, name) {
        return Some(path);
    }
    for candidate in extra {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let names: Vec<String> = if cfg!(target_os = "windows") {
            vec![name.to_string(), format!("{name}.exe")]
        } else {
            vec![name.to_string()]
        };
        for file in names {
            let direct = dir.join(file);
            if direct.is_file() {
                return Some(direct);
            }
        }
    }
    None
}

fn tesseract_path(resource_dir: Option<&Path>) -> Option<PathBuf> {
    tool_paths(
        resource_dir,
        "tesseract",
        "BARABACHKA_TESSERACT",
        &[
            "/opt/homebrew/bin/tesseract",
            "/usr/local/bin/tesseract",
            "/usr/bin/tesseract",
            "C:\\Program Files\\Tesseract-OCR\\tesseract.exe",
        ],
    )
}

fn pdftoppm_path(resource_dir: Option<&Path>) -> Option<PathBuf> {
    tool_paths(
        resource_dir,
        "pdftoppm",
        "BARABACHKA_PDFTOPPM",
        &[
            "/opt/homebrew/bin/pdftoppm",
            "/usr/local/bin/pdftoppm",
            "/usr/bin/pdftoppm",
            "C:\\Program Files\\poppler\\Library\\bin\\pdftoppm.exe",
        ],
    )
}

fn powershell_path(resource_dir: Option<&Path>) -> Option<PathBuf> {
    tool_paths(
        resource_dir,
        "powershell",
        "BARABACHKA_POWERSHELL",
        &[
            "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
            "C:\\Program Files\\PowerShell\\7\\pwsh.exe",
        ],
    ).or_else(|| tool_paths(resource_dir, "pwsh", "BARABACHKA_PWSH", &["/usr/local/bin/pwsh", "/usr/bin/pwsh"]))
}

fn read_limited<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut result = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let remaining = limit.saturating_sub(result.len());
                result.extend_from_slice(&chunk[..n.min(remaining)]);
                if result.len() >= limit {
                    break;
                }
            }
        }
    }
    result
}

fn run_bounded(program: &Path, args: &[String], timeout: Duration) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    let mut child = crate::background_process::command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Не удалось запустить {}: {e}", program.display()))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || stdout.map(|r| read_limited(r, MAX_OUTPUT)).unwrap_or_default());
    let err_handle = std::thread::spawn(move || stderr.map(|r| read_limited(r, 64 * 1024)).unwrap_or_default());
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Локальный OCR процесс превысил время ожидания".into());
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(std::process::Output { status, stdout, stderr })
}

/// Parse Tesseract TSV grouped by page. The level-1 row supplies image size;
/// multi-page TIFF files are returned as separate pages with their bbox lines.
pub(super) fn parse_tesseract_pages(tsv: &str) -> Vec<OcrPageResult> {
    use std::collections::BTreeMap;
    let mut pages: BTreeMap<u32, (Option<i32>, Option<i32>, BTreeMap<(u32, u32, u32, u32), (Vec<String>, f64, usize, [i32; 4])>)> = BTreeMap::new();
    for (index, row) in tsv.lines().enumerate() {
        if index == 0 || row.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = row.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let level: u32 = cols[0].parse().unwrap_or(0);
        let page_num: u32 = cols[1].parse().unwrap_or(1).max(1);
        let entry = pages.entry(page_num).or_insert((None, None, BTreeMap::new()));
        if level == 1 {
            entry.0 = cols[8].parse::<i32>().ok().filter(|v| *v > 0);
            entry.1 = cols[9].parse::<i32>().ok().filter(|v| *v > 0);
            continue;
        }
        if level != 5 {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let block: u32 = cols[2].parse().unwrap_or(0);
        let par: u32 = cols[3].parse().unwrap_or(0);
        let line: u32 = cols[4].parse().unwrap_or(0);
        let left: i32 = cols[6].parse().unwrap_or(0);
        let top: i32 = cols[7].parse().unwrap_or(0);
        let width: i32 = cols[8].parse().unwrap_or(0);
        let height: i32 = cols[9].parse().unwrap_or(0);
        let confidence: f64 = cols[10].parse::<f64>().unwrap_or(-1.0).clamp(0.0, 100.0);
        let line_entry = entry.2.entry((block, par, line, 0)).or_insert((Vec::new(), 0.0, 0, [left, top, left + width, top + height]));
        line_entry.0.push(text.chars().take(200).collect());
        line_entry.1 += confidence;
        line_entry.2 += 1;
        line_entry.3[0] = line_entry.3[0].min(left);
        line_entry.3[1] = line_entry.3[1].min(top);
        line_entry.3[2] = line_entry.3[2].max(left + width);
        line_entry.3[3] = line_entry.3[3].max(top + height);
    }
    pages
        .into_iter()
        .map(|(page, (width, height, lines))| OcrPageResult {
            page,
            rotation: 0,
            width,
            height,
            lines: lines
                .into_values()
                .take(MAX_LINES_PER_PAGE)
                .map(|(words, sum, count, bbox)| OcrLine {
                    text: words.join(" ").chars().take(MAX_LINE_CHARS).collect(),
                    confidence: if count == 0 { 0.0 } else { (sum / count as f64 * 10.0).round() / 10.0 },
                    bbox,
                })
                .collect(),
        })
        .collect()
}

#[cfg(test)]
pub(super) fn parse_tesseract_tsv(tsv: &str) -> Vec<OcrLine> {
    parse_tesseract_pages(tsv).into_iter().flat_map(|page| page.lines).collect()
}

fn parse_osd_rotation(stderr: &str) -> Option<i32> {
    for line in stderr.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("Rotate:") {
            if let Ok(degrees) = value.trim().parse::<i32>() {
                let normalized = ((degrees % 360) + 360) % 360;
                if normalized != 0 {
                    return Some(normalized);
                }
            }
        }
    }
    None
}

fn rotate_tool_path(resource_dir: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        if Path::new("/usr/bin/sips").is_file() {
            return Some(PathBuf::from("/usr/bin/sips"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(powershell) = powershell_path(resource_dir) {
            return Some(powershell);
        }
    }
    tool_paths(resource_dir, "magick", "BARABACHKA_MAGICK", &["/opt/homebrew/bin/magick", "/usr/local/bin/magick"])
        .or_else(|| tool_paths(resource_dir, "convert", "BARABACHKA_CONVERT", &["/opt/homebrew/bin/convert", "/usr/local/bin/convert", "/usr/bin/convert"]))
        .or_else(|| powershell_path(resource_dir))
}

fn rotation_args(tool: &Path, input: &Path, degrees: i32, output: &Path) -> Vec<String> {
    let name = tool.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    if name.contains("sips") {
        return vec!["-r".into(), degrees.to_string(), input.to_string_lossy().to_string(), "--out".into(), output.to_string_lossy().to_string()];
    }
    if name.contains("powershell") || name == "pwsh" || name == "pwsh.exe" {
        let escape = |path: &Path| path.to_string_lossy().replace('\'', "''");
        let flip = match degrees {
            90 => "Rotate90FlipNone",
            180 => "Rotate180FlipNone",
            270 => "Rotate270FlipNone",
            _ => "RotateNoneFlipNone",
        };
        let script = format!(
            "Add-Type -AssemblyName System.Drawing; $img=[System.Drawing.Image]::FromFile('{}'); try {{ $img.RotateFlip([System.Drawing.RotateFlipType]::{}); $img.Save('{}'); }} finally {{ $img.Dispose(); }}",
            escape(input), flip, escape(output)
        );
        let mut args=vec!["-NoProfile".into(), "-NonInteractive".into()];
        #[cfg(target_os = "windows")]
        args.extend(["-WindowStyle".into(), "Hidden".into()]);
        args.extend(["-Command".into(), script]);
        return args;
    }
    vec![input.to_string_lossy().to_string(), "-rotate".into(), degrees.to_string(), output.to_string_lossy().to_string()]
}

struct LocalEngine {
    tesseract: PathBuf,
    pdftoppm: Option<PathBuf>,
    tessdata: Option<PathBuf>,
    resource_dir: Option<PathBuf>,
    ambient_ocr_dir: Option<PathBuf>,
}

impl LocalEngine {
    fn discover(resource_dir: Option<&Path>) -> Result<Self, String> {
        let tesseract = tesseract_path(resource_dir).ok_or_else(|| {
            "OCR недоступен: не найден локальный Tesseract 5 (установите зависимость приложения)".to_string()
        })?;
        let ambient = std::env::var_os("BARABACHKA_OCR_DIR").map(PathBuf::from);
        let tessdata = std::env::var_os("BARABACHKA_TESSDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| ambient.as_ref().map(|d| d.join("tessdata")).filter(|p| p.is_dir()))
            .or_else(|| resource_dir.map(|d| d.join("tessdata")).filter(|p| p.is_dir()))
            .or_else(|| resource_dir.map(|d| d.join("ocr").join("tessdata")).filter(|p| p.is_dir()))
            .or_else(|| resource_dir.map(|d| d.join("resources").join("ocr").join("tessdata")).filter(|p| p.is_dir()))
            .or_else(|| resource_dir.map(|d| d.join("resources").join("tessdata")).filter(|p| p.is_dir()));
        Ok(Self { tesseract, pdftoppm: pdftoppm_path(resource_dir), tessdata, resource_dir: resource_dir.map(Path::to_path_buf), ambient_ocr_dir: ambient })
    }

    fn tesseract_pages(&self, path: &Path) -> Result<Vec<OcrPageResult>, String> {
        let mut args = vec![
            path.to_string_lossy().to_string(),
            "stdout".to_string(),
            "-l".to_string(),
            LANGUAGE.to_string(),
            "--psm".to_string(),
            "6".to_string(),
        ];
        if let Some(dir) = &self.tessdata {
            args.push("--tessdata-dir".into());
            args.push(dir.to_string_lossy().to_string());
        }
        args.push("tsv".into());
        let output = run_bounded(&self.tesseract, &args, JOB_TIMEOUT)?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr).trim().chars().take(200).collect::<String>();
            return Err(format!("Ошибка Tesseract: {error}"));
        }
        Ok(parse_tesseract_pages(&String::from_utf8_lossy(&output.stdout)))
    }

    fn detect_rotation(&self, path: &Path) -> Option<i32> {
        let mut args = vec![
            path.to_string_lossy().to_string(),
            "stdout".to_string(),
            "--psm".to_string(),
            "0".to_string(),
            "-l".to_string(),
            "osd".to_string(),
        ];
        if let Some(dir) = &self.tessdata {
            args.push("--tessdata-dir".into());
            args.push(dir.to_string_lossy().to_string());
        }
        let output = run_bounded(&self.tesseract, &args, Duration::from_secs(15)).ok()?;
        parse_osd_rotation(&String::from_utf8_lossy(&output.stderr))
            .or_else(|| parse_osd_rotation(&String::from_utf8_lossy(&output.stdout)))
    }

    fn rotate_image(&self, path: &Path, degrees: i32, dir: &Path) -> Option<PathBuf> {
        let tool = rotate_tool_path(self.ambient_ocr_dir.as_deref().or(self.resource_dir.as_deref()))?;
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("png");
        let output = dir.join(format!("rotated-{degrees}.{extension}"));
        let args = rotation_args(&tool, path, degrees, &output);
        let result = run_bounded(&tool, &args, Duration::from_secs(20)).ok()?;
        (result.status.success() && output.is_file()).then_some(output)
    }

    fn recognize_image_pages(&self, path: &Path, dir: &Path) -> Result<Vec<OcrPageResult>, String> {
        let detected_rotation = self.detect_rotation(path).unwrap_or(0);
        let (source, corrected) = if detected_rotation != 0 {
            match self.rotate_image(path, detected_rotation, dir) {
                Some(rotated) => (rotated, true),
                None => (path.to_path_buf(), false),
            }
        } else {
            (path.to_path_buf(), false)
        };
        let mut pages = self.tesseract_pages(&source)?;
        if pages.is_empty() {
            pages.push(OcrPageResult { page: 1, rotation: 0, width: None, height: None, lines: Vec::new() });
        }
        let _ = corrected;
        for page in &mut pages {
            page.rotation = detected_rotation;
        }
        Ok(pages)
    }
}

impl OcrEngine for LocalEngine {
    fn name(&self) -> String {
        ENGINE.into()
    }

    fn recognize(&self, filename: &str, bytes: &[u8]) -> Result<Vec<OcrPageResult>, String> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err("Размер изображения для OCR превышает лимит".into());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("barabachka-ocr-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let result = (|| -> Result<Vec<OcrPageResult>, String> {
            let lower = filename.to_ascii_lowercase();
            if lower.ends_with(".pdf") {
                let pdftoppm = self.pdftoppm.as_ref().ok_or_else(|| {
                    "Для OCR PDF-сканов требуется локальный Poppler (pdftoppm)".to_string()
                })?;
                let pdf = dir.join("input.pdf");
                std::fs::write(&pdf, bytes).map_err(|e| e.to_string())?;
                let prefix = dir.join("page");
                let args = vec![
                    "-png".into(), "-r".into(), "200".into(), "-l".into(), MAX_PAGES.to_string(),
                    pdf.to_string_lossy().to_string(), prefix.to_string_lossy().to_string(),
                ];
                let output = run_bounded(pdftoppm, &args, JOB_TIMEOUT)?;
                if !output.status.success() {
                    return Err("Не удалось отрисовать страницы PDF для OCR".into());
                }
                let mut files = Vec::new();
                for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
                    let entry = entry.map_err(|e| e.to_string())?;
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("png") {
                        files.push(path);
                    }
                }
                files.sort_by_key(|path| {
                    path.file_stem()
                        .and_then(|s| s.to_str())
                        .and_then(|s| s.rsplit('-').next())
                        .and_then(|n| n.parse::<u32>().ok())
                        .unwrap_or(0)
                });
                files.truncate(MAX_PAGES);
                let mut pages = Vec::new();
                for (index, file) in files.iter().enumerate() {
                    let mut recognized = self.recognize_image_pages(file, &dir)?;
                    if let Some(first) = recognized.first_mut() {
                        first.page = (index + 1) as u32;
                    }
                    pages.extend(recognized.into_iter().take(1));
                }
                Ok(pages)
            } else {
                let extension = lower.rsplit('.').next().filter(|e| ["png", "jpg", "jpeg", "tif", "tiff"].contains(e)).unwrap_or("png");
                let image = dir.join(format!("input.{extension}"));
                std::fs::write(&image, bytes).map_err(|e| e.to_string())?;
                self.recognize_image_pages(&image, &dir)
            }
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }
}

fn page_text(lines: &[OcrLine]) -> String {
    lines.iter().map(|line| line.text.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}

fn page_confidence(lines: &[OcrLine]) -> Option<f64> {
    if lines.is_empty() {
        return None;
    }
    let sum: f64 = lines.iter().map(|l| l.confidence).sum();
    Some((sum / lines.len() as f64 * 10.0).round() / 10.0)
}

fn save_pages(
    db: &mut Connection,
    run_id: i64,
    claim_attempt: i64,
    pages: &[OcrPageResult],
) -> Result<bool, String> {
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let owns: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM ocr_runs WHERE id=?1 AND status='running' AND attempts=?2)",
            params![run_id, claim_attempt],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !owns {
        return Ok(false);
    }
    tx.execute("DELETE FROM ocr_pages WHERE run_id=?1", [run_id]).map_err(|e| e.to_string())?;
    for page in pages.iter().take(MAX_PAGES) {
        let text = page_text(&page.lines);
        tx.execute(
            "INSERT INTO ocr_pages(run_id,page_number,rotation,width,height,confidence,status,text) VALUES(?1,?2,?3,?4,?5,?6,'auto',?7)",
            params![run_id, page.page as i64, page.rotation, page.width, page.height, page_confidence(&page.lines), text],
        )
        .map_err(|e| e.to_string())?;
        let page_id = tx.last_insert_rowid();
        let mut stmt = tx
            .prepare("INSERT INTO ocr_blocks(page_id,block_index,text,confidence,bbox_json) VALUES(?1,?2,?3,?4,?5)")
            .map_err(|e| e.to_string())?;
        for (index, line) in page.lines.iter().take(MAX_LINES_PER_PAGE).enumerate() {
            stmt.execute(params![page_id, index as i64, line.text, line.confidence, serde_json::to_string(&line.bbox).unwrap_or_else(|_| "[]".into())])
                .map_err(|e| e.to_string())?;
        }
    }
    tx.execute(
        "UPDATE ocr_runs SET status='completed',attempts=attempts,error=NULL,updated_at=unixepoch() WHERE id=?1",
        [run_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

fn process_candidates(
    db: &mut Connection,
    engine: &dyn OcrEngine,
    limit: usize,
) -> Result<usize, String> {
    // Recover claims abandoned by a crash after a conservative lease.
    db.execute(
        "UPDATE ocr_runs SET status='pending',error='Interrupted OCR' WHERE status='running' AND updated_at<=unixepoch()-1800 AND attempts<3",
        [],
    )
    .map_err(|e| e.to_string())?;
    db.execute(
        "UPDATE ocr_runs SET status='failed',error='Interrupted OCR: retry limit reached' WHERE status='running' AND updated_at<=unixepoch()-1800 AND attempts>=3",
        [],
    )
    .map_err(|e| e.to_string())?;
    let engine_name = engine.name();
    let ids: Vec<i64> = {
        let mut stmt = db
            .prepare(
                "SELECT d.id FROM documents d JOIN attachments a ON a.id=d.attachment_id
                 LEFT JOIN blob_content bc ON bc.sha256=a.blob_sha256
                 JOIN mail_locations l ON l.message_id=a.message_id
                 LEFT JOIN local_mail lm ON lm.account=l.account AND lm.folder=l.folder AND lm.validity=l.validity AND lm.uid=l.uid
                 JOIN settings s ON s.key='processing-folders'
                 JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
                 WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process'
                   AND coalesce(length(bc.content),length(a.content))<=?4
                   AND (lower(a.mime_type) LIKE 'image/%' OR lower(a.filename) LIKE '%.png' OR lower(a.filename) LIKE '%.jpg' OR lower(a.filename) LIKE '%.jpeg' OR lower(a.filename) LIKE '%.tif' OR lower(a.filename) LIKE '%.tiff'
                        OR (lower(a.filename) LIKE '%.pdf' AND EXISTS(SELECT 1 FROM document_extractions e JOIN document_blocks b ON b.extraction_id=e.id WHERE e.document_id=d.id AND e.status='completed' AND b.kind='ocr-required')))
                   AND NOT EXISTS(SELECT 1 FROM ocr_runs r WHERE r.document_id=d.id AND r.engine=?1 AND r.version=?2 AND r.language=?3
                       AND (r.status IN ('completed','running','pending') OR r.attempts>=3))
                 ORDER BY coalesce(lm.date_utc,0) DESC,d.id LIMIT ?5",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![engine_name, VERSION, LANGUAGE, MAX_IMAGE_BYTES as i64, limit as i64], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    let mut processed = 0;
    for document_id in ids {
        if super::mail_sync::background_yield() {
            break;
        }
        let (filename, mime, content): (String, String, Option<Vec<u8>>) = db
            .query_row(
                "SELECT a.filename,a.mime_type,CASE WHEN coalesce(length(bc.content),length(a.content))<=?2 THEN coalesce(bc.content,a.content) ELSE NULL END FROM documents d JOIN attachments a ON a.id=d.attachment_id LEFT JOIN blob_content bc ON bc.sha256=a.blob_sha256 WHERE d.id=?1",
                params![document_id, MAX_IMAGE_BYTES as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        let lower_name = filename.to_ascii_lowercase();
        let is_image = mime.to_ascii_lowercase().starts_with("image/")
            || [".png", ".jpg", ".jpeg", ".tif", ".tiff"].iter().any(|ext| lower_name.ends_with(ext));
        let is_pdf = lower_name.ends_with(".pdf");
        if !is_image && !is_pdf {
            continue;
        }
        let Some(content) = content else { continue; };
        let hash = sha256_hex(&content);
        {
            db.execute(
                "INSERT OR IGNORE INTO ocr_runs(document_id,image_hash,engine,version,language,status,attempts,updated_at) VALUES(?1,?2,?3,?4,?5,'pending',0,unixepoch())",
                params![document_id, hash, engine_name, VERSION, LANGUAGE],
            )
            .map_err(|e| e.to_string())?;
        }
        let (run_id, status, attempts): (i64, String, i64) = db
            .query_row(
                "SELECT id,status,attempts FROM ocr_runs WHERE document_id=?1 AND image_hash=?2 AND engine=?3 AND version=?4 AND language=?5",
                params![document_id, hash, engine_name, VERSION, LANGUAGE],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?;
        if status == "completed" || status == "running" || attempts >= 3 {
            continue;
        }
        let claimed = db
            .execute(
                "UPDATE ocr_runs SET status='running',attempts=attempts+1,error=NULL,updated_at=unixepoch() WHERE id=?1 AND (status='pending' OR (status='failed' AND attempts<3))",
                [run_id],
            )
            .map_err(|e| e.to_string())?;
        if claimed == 0 {
            continue;
        }
        let claim_attempt: i64 = db
            .query_row("SELECT attempts FROM ocr_runs WHERE id=?1", [run_id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.recognize(&filename, &content)))
            .unwrap_or_else(|_| Err("OCR process panicked".into()));
        match result {
            Ok(pages) => {
                if save_pages(db, run_id, claim_attempt, &pages)? {
                    processed += 1;
                }
            }
            Err(error) => {
                let message: String = error.chars().take(500).collect();
                db.execute(
                    "UPDATE ocr_runs SET status='failed',error=?2,updated_at=unixepoch() WHERE id=?1 AND status='running' AND attempts=?3",
                    params![run_id, message, claim_attempt],
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(processed)
}

/// Bounded background OCR queue. Only opt-in processing folders are scanned.
pub(super) fn process_selected(db: &mut Connection) -> Result<(), String> {
    if super::mail_sync::background_yield() {
        return Ok(());
    }
    let resource_dir = db
        .query_row("SELECT payload FROM settings WHERE key='ocr-resource-dir'", [], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .map(PathBuf::from);
    let ambient_dir = std::env::var_os("BARABACHKA_OCR_DIR").map(PathBuf::from);
    let search_dir = ambient_dir.as_deref().or(resource_dir.as_deref());
    let engine = match LocalEngine::discover(search_dir) {
        Ok(engine) => engine,
        Err(error) => {
            // Mark nothing running; user diagnostics can see why OCR is unavailable.
            let _ = db.execute(
                "INSERT OR REPLACE INTO settings(key,payload) VALUES('ocr-engine-status',?1)",
                [serde_json::json!({"available":false,"error":error}).to_string()],
            );
            return Ok(());
        }
    };
    let _ = db.execute(
        "INSERT OR REPLACE INTO settings(key,payload) VALUES('ocr-engine-status',?1)",
        [serde_json::json!({"available":true,"engine":ENGINE,"version":VERSION}).to_string()],
    );
    process_candidates(db, &engine, 1)?;
    Ok(())
}

#[cfg(test)]
pub(super) fn process_selected_with_engine(db: &mut Connection, engine: &dyn OcrEngine, limit: usize) -> Result<usize, String> {
    process_candidates(db, engine, limit)
}

pub(super) fn review_page(
    db: &Connection,
    page_id: i64,
    text: Option<&str>,
    status: &str,
) -> Result<serde_json::Value, String> {
    if !matches!(status, "auto" | "verified" | "rejected") {
        return Err("Некорректный статус проверки OCR".into());
    }
    let original: String = db
        .query_row("SELECT text FROM ocr_pages WHERE id=?1", [page_id], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Страница OCR не найдена".to_string())?;
    let edited = text.map(str::trim).filter(|t| !t.is_empty()).map(|t| t.chars().take(200_000).collect::<String>()).unwrap_or_else(|| original.clone());
    db.execute(
        "UPDATE ocr_pages SET text=?2,status=?3 WHERE id=?1",
        params![page_id, edited, status],
    )
    .map_err(|e| e.to_string())?;
    if edited != original || status != "auto" {
        db.execute(
            "INSERT INTO ocr_edits(page_id,original_text,edited_text,status) VALUES(?1,?2,?3,?4)",
            params![page_id, original, edited, status],
        )
        .map_err(|e| e.to_string())?;
    }
    page_detail(db, page_id)
}

pub(super) fn page_detail(db: &Connection, page_id: i64) -> Result<serde_json::Value, String> {
    let row = db
        .query_row(
            "SELECT p.id,p.run_id,p.page_number,p.rotation,p.width,p.height,p.confidence,p.status,p.text,r.document_id,r.engine,r.version,r.language,r.status FROM ocr_pages p JOIN ocr_runs r ON r.id=p.run_id WHERE p.id=?1",
            [page_id],
            |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_,i64>(0)?,
                    "runId": r.get::<_,i64>(1)?,
                    "pageNumber": r.get::<_,i64>(2)?,
                    "rotation": r.get::<_,i64>(3)?,
                    "width": r.get::<_,Option<i64>>(4)?,
                    "height": r.get::<_,Option<i64>>(5)?,
                    "confidence": r.get::<_,Option<f64>>(6)?,
                    "status": r.get::<_,String>(7)?,
                    "text": r.get::<_,String>(8)?,
                    "documentId": r.get::<_,i64>(9)?,
                    "engine": r.get::<_,String>(10)?,
                    "version": r.get::<_,String>(11)?,
                    "language": r.get::<_,String>(12)?,
                    "runStatus": r.get::<_,String>(13)?,
                }))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Страница OCR не найдена".to_string())?;
    let mut stmt = db
        .prepare("SELECT id,block_index,text,confidence,bbox_json FROM ocr_blocks WHERE page_id=?1 ORDER BY block_index")
        .map_err(|e| e.to_string())?;
    let blocks = stmt
        .query_map([page_id], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_,i64>(0)?,
                "index": r.get::<_,i64>(1)?,
                "text": r.get::<_,String>(2)?,
                "confidence": r.get::<_,Option<f64>>(3)?,
                "bbox": serde_json::from_str::<serde_json::Value>(&r.get::<_,String>(4)?).unwrap_or_else(|_| serde_json::json!([]))
            }))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut detail = row;
    detail["blocks"] = serde_json::Value::Array(blocks);
    Ok(detail)
}

pub(super) fn document_pages(db: &Connection, document_id: i64) -> Result<Vec<serde_json::Value>, String> {
    let ids: Vec<i64> = {
        let mut stmt = db
            .prepare("SELECT p.id FROM ocr_pages p JOIN ocr_runs r ON r.id=p.run_id WHERE r.document_id=?1 ORDER BY r.id DESC,p.page_number")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([document_id], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
    };
    ids.into_iter().map(|id| page_detail(db, id)).collect()
}

pub(super) fn document_runs(db: &Connection, document_id: i64) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = db
        .prepare("SELECT id,image_hash,engine,version,language,status,attempts,coalesce(error,''),created_at,updated_at FROM ocr_runs WHERE document_id=?1 ORDER BY id DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([document_id], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_,i64>(0)?,
                "imageHash": r.get::<_,String>(1)?,
                "engine": r.get::<_,String>(2)?,
                "version": r.get::<_,String>(3)?,
                "language": r.get::<_,String>(4)?,
                "status": r.get::<_,String>(5)?,
                "attempts": r.get::<_,i64>(6)?,
                "error": r.get::<_,String>(7)?,
                "createdAt": r.get::<_,i64>(8)?,
                "updatedAt": r.get::<_,i64>(9)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub(super) fn attachment_state(db: &Connection, attachment_id: i64) -> Result<serde_json::Value, String> {
    let document_id: Option<i64> = db
        .query_row("SELECT id FROM documents WHERE attachment_id=?1", [attachment_id], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(document_id) = document_id else {
        return Ok(serde_json::json!({"attachmentId": attachment_id, "documentId": null, "runs": [], "pages": []}));
    };
    Ok(serde_json::json!({
        "attachmentId": attachment_id,
        "documentId": document_id,
        "runs": document_runs(db, document_id)?,
        "pages": document_pages(db, document_id)?,
    }))
}

#[tauri::command(async)]
pub(super) fn ocr_attachment_state(attachment_id: i64, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    attachment_state(&db, attachment_id)
}

#[tauri::command(async)]
pub(super) fn ocr_document_pages(document_id: i64, app_handle: tauri::AppHandle) -> Result<Vec<serde_json::Value>, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    document_pages(&db, document_id)
}

#[tauri::command(async)]
pub(super) fn ocr_review_page(page_id: i64, text: Option<String>, status: String, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let mut db = super::open_cache(&super::cache_path(&app_handle)?)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let page = review_page(&tx, page_id, text.as_deref(), &status)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixtureEngine {
        calls: std::cell::Cell<usize>,
        fail: bool,
        pages: Vec<OcrPageResult>,
    }
    impl OcrEngine for FixtureEngine {
        fn name(&self) -> String { "fixture".into() }
        fn recognize(&self, filename: &str, bytes: &[u8]) -> Result<Vec<OcrPageResult>, String> {
            assert!(!filename.is_empty() && !bytes.is_empty());
            self.calls.set(self.calls.get() + 1);
            if self.fail {
                return Err("engine unavailable".into());
            }
            Ok(self.pages.clone())
        }
    }

    fn page() -> OcrPageResult {
        OcrPageResult {
            page: 1, rotation: 90, width: Some(800), height: Some(600),
            lines: vec![
                OcrLine { text: "Счёт на оплату № УТ-5521".into(), confidence: 93.2, bbox: [10, 12, 200, 40] },
                OcrLine { text: "ИНН 7707083893".into(), confidence: 88.0, bbox: [10, 50, 180, 70] },
            ],
        }
    }

    fn db_with_image(ext: &str, mime: &str, content: &[u8]) -> Connection {
        let db = super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        // Use a real temp file only when inbox tables/triggers exist; memory DB supports all migrations.
        assert!(db.query_row("SELECT count(*) FROM ocr_runs", [], |r| r.get::<_, i64>(0)).is_ok());
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"process"}]).to_string()]).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1','a',x'00')", []).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES('a','INBOX',1,1,'m1')", []).unwrap();
        db.execute(
            "INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1','1',?1,?2,?3)",
            params![format!("scan.{ext}"), mime, content],
        ).unwrap();
        db
    }

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn tesseract_tsv_groups_words_into_lines_with_confidence_and_bbox() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n5\t1\t1\t1\t1\t1\t10\t10\t30\t12\t90\tСчёт\n5\t1\t1\t1\t1\t2\t50\t9\t40\t14\t80\t5521\n4\t1\t1\t1\t1\t0\t10\t10\t80\t14\t-1\t\n";
        let lines = parse_tesseract_tsv(tsv);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Счёт 5521");
        assert_eq!(lines[0].confidence, 85.0);
        assert_eq!(lines[0].bbox, [10, 9, 90, 23]);
    }

    #[test]
    fn multipage_tiff_tsv_and_osd_rotation_are_preserved() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n1\t1\t0\t0\t0\t0\t0\t0\t800\t600\t-1\t\n1\t2\t0\t0\t0\t0\t0\t0\t600\t800\t-1\t\n5\t1\t1\t1\t1\t1\t10\t10\t30\t12\t90\tПервая\n5\t2\t1\t1\t1\t1\t20\t20\t40\t14\t80\tВторая\n";
        let pages = parse_tesseract_pages(tsv);
        assert_eq!(pages.len(), 2);
        assert_eq!((pages[0].page, pages[0].width, pages[0].height), (1, Some(800), Some(600)));
        assert_eq!((pages[1].page, pages[1].width, pages[1].height), (2, Some(600), Some(800)));
        assert_eq!(pages[0].lines[0].text, "Первая");
        assert_eq!(pages[1].lines[0].text, "Вторая");
        assert_eq!(parse_osd_rotation("Orientation in degrees: 270\nRotate: 90\n"), Some(90));
        assert_eq!(parse_osd_rotation("Rotate: 0\n"), None);
        assert_eq!(parse_osd_rotation("Rotate: 180\n"), Some(180));
    }

    #[test]
    fn bundled_resources_and_platform_rotation_arguments_are_resolved() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("barabachka-ocr-resource-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(dir.join("ocr/bin")).unwrap();
        std::fs::create_dir_all(dir.join("ocr/tessdata")).unwrap();
        let tool_name = if cfg!(target_os = "windows") { "tesseract.exe" } else { "tesseract" };
        let fake = dir.join("ocr/bin").join(tool_name);
        std::fs::write(&fake, b"fake").unwrap();
        let resolved = tesseract_path(Some(&dir)).unwrap();
        assert_eq!(resolved, fake, "bundled resource directory must win over system PATH");
        assert!(resource_tool(Some(&dir), "tesseract").is_some());

        let input = Path::new("/tmp/a.png");
        let output = Path::new("/tmp/b.png");
        let sips = rotation_args(Path::new("/usr/bin/sips"), input, 90, output);
        assert_eq!(sips[0], "-r");
        assert_eq!(sips[1], "90");
        let magick = rotation_args(Path::new("/usr/local/bin/magick"), input, 270, output);
        assert_eq!(magick[1], "-rotate");
        assert_eq!(magick[2], "270");
        let powershell = rotation_args(Path::new("powershell.exe"), input, 180, output);
        assert!(powershell.iter().any(|arg| arg.contains("Rotate180FlipNone")));
        assert!(powershell.iter().any(|arg| arg.contains("System.Drawing")));
        #[cfg(target_os = "windows")]
        assert!(powershell.windows(2).any(|args| args[0]=="-WindowStyle" && args[1]=="Hidden"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn attachment_state_returns_runs_and_pages_for_ui_review() {
        let mut db = db_with_image("png", "image/png", b"PNGDATA");
        let engine = FixtureEngine { calls: std::cell::Cell::new(0), fail: false, pages: vec![page()] };
        process_selected_with_engine(&mut db, &engine, 1).unwrap();
        let attachment: i64 = db.query_row("SELECT id FROM attachments WHERE message_id='m1'", [], |r| r.get(0)).unwrap();
        let state = attachment_state(&db, attachment).unwrap();
        assert_eq!(state["documentId"].as_i64(), Some(1));
        assert_eq!(state["runs"].as_array().unwrap().len(), 1);
        assert_eq!(state["runs"][0]["status"], "completed");
        assert_eq!(state["pages"].as_array().unwrap().len(), 1);
        assert_eq!(state["pages"][0]["status"], "auto");
        assert_eq!(state["pages"][0]["rotation"], 90);
    }

    #[test]
    fn ocr_queue_deduplicates_by_hash_and_retains_provenance() {
        let mut db = db_with_image("png", "image/png", b"PNGDATA");
        let engine = FixtureEngine { calls: std::cell::Cell::new(0), fail: false, pages: vec![page()] };
        assert_eq!(process_selected_with_engine(&mut db, &engine, 2).unwrap(), 1);
        assert_eq!(engine.calls.get(), 1);
        assert_eq!(process_selected_with_engine(&mut db, &engine, 2).unwrap(), 0, "completed hash is not processed again");
        assert_eq!(engine.calls.get(), 1);
        let (hash, status, attempts): (String, String, i64) = db.query_row("SELECT image_hash,status,attempts FROM ocr_runs", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(hash, sha256_hex(b"PNGDATA"));
        assert_eq!((status.as_str(), attempts), ("completed", 1));
        let (rotation, text, confidence, page_status): (i64, String, Option<f64>, String) = db.query_row("SELECT rotation,text,confidence,status FROM ocr_pages", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
        assert_eq!(rotation, 90);
        assert!(text.contains("УТ-5521"));
        assert_eq!(confidence, Some(90.6));
        assert_eq!(page_status, "auto");
        let bbox: String = db.query_row("SELECT bbox_json FROM ocr_blocks WHERE block_index=0", [], |r| r.get(0)).unwrap();
        assert_eq!(bbox, "[10,12,200,40]");
    }

    #[test]
    fn ocr_failure_is_bounded_and_retryable_then_manual_review_is_audited() {
        let mut db = db_with_image("jpg", "image/jpeg", b"JPGDATA");
        let failing = FixtureEngine { calls: std::cell::Cell::new(0), fail: true, pages: vec![] };
        assert_eq!(process_selected_with_engine(&mut db, &failing, 1).unwrap(), 0);
        assert_eq!(failing.calls.get(), 1);
        let (status, attempts, error): (String, i64, String) = db.query_row("SELECT status,attempts,coalesce(error,'') FROM ocr_runs", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((status.as_str(), attempts), ("failed", 1));
        assert!(error.contains("unavailable"));
        // Retry twice more; after three attempts the job is exhausted.
        assert_eq!(process_selected_with_engine(&mut db, &failing, 1).unwrap(), 0);
        assert_eq!(process_selected_with_engine(&mut db, &failing, 1).unwrap(), 0);
        assert_eq!(process_selected_with_engine(&mut db, &failing, 1).unwrap(), 0);
        assert_eq!(failing.calls.get(), 3);
        let page_id = {
            db.execute("UPDATE ocr_runs SET status='completed',error=NULL WHERE id=1", []).unwrap();
            db.execute("INSERT INTO ocr_pages(run_id,page_number,text) VALUES(1,1,'raw OCR text')", []).unwrap();
            db.last_insert_rowid()
        };
        let verified = review_page(&db, page_id, Some("исправленный текст"), "verified").unwrap();
        assert_eq!(verified["text"], "исправленный текст");
        assert_eq!(verified["status"], "verified");
        let edits: i64 = db.query_row("SELECT count(*) FROM ocr_edits WHERE page_id=?1", [page_id], |r| r.get(0)).unwrap();
        assert_eq!(edits, 1);
        review_page(&db, page_id, None, "rejected").unwrap();
        let rejected = page_detail(&db, page_id).unwrap();
        assert_eq!(rejected["status"], "rejected");
        assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}
