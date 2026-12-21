//! Bounded, deterministic WordprocessingML extraction. Embedded content is never executed.
use std::io::{Cursor, Read};
use quick_xml::{events::Event, Reader};

pub(super) const VERSION: &str = "1";
const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PARAGRAPHS: usize = 100_000;
const MAX_TABLES: usize = 10_000;
const MAX_CELLS: usize = 200_000;
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub(super) struct WordDocument {
    pub paragraphs: Vec<String>,
    pub paragraph_positions: Vec<usize>,
    pub tables: Vec<Vec<Vec<String>>>,
    pub table_positions: Vec<usize>,
}

pub(super) fn extract(bytes: &[u8]) -> Result<WordDocument, String> {
    super::document_extraction::check_zip(bytes)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let entry = archive.by_name("word/document.xml").map_err(|e| e.to_string())?;
    if entry.size() > MAX_XML_BYTES {
        return Err("DOCX XML limit exceeded".into());
    }
    let mut xml = Vec::new();
    entry.take(MAX_XML_BYTES + 1).read_to_end(&mut xml).map_err(|e| e.to_string())?;
    if xml.len() as u64 > MAX_XML_BYTES {
        return Err("DOCX XML limit exceeded".into());
    }

    let mut reader = Reader::from_reader(xml.as_slice());
    let mut result = WordDocument { paragraphs: Vec::new(), paragraph_positions: Vec::new(), tables: Vec::new(), table_positions: Vec::new() };
    let mut table: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut paragraph = String::new();
    let mut depth = 0usize;
    let mut in_text = false;
    let mut in_cell = false;
    let mut paragraph_open = false;
    let mut cell_paragraphs = 0usize;
    let mut paragraphs = 0usize;
    let mut cells = 0usize;
    let mut text_bytes = 0usize;
    let mut body_order = 0usize;

    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => match e.local_name().as_ref() {
                b"tbl" => {
                    if depth == 0 { body_order += 1; result.table_positions.push(body_order); }
                    depth += 1;
                    if depth > 1 { return Err("Nested DOCX tables unsupported".into()); }
                    if result.tables.len() >= MAX_TABLES { return Err("DOCX table limit exceeded".into()); }
                    table.clear();
                }
                b"tr" if depth == 1 => row.clear(),
                b"tc" if depth == 1 => { cell.clear(); cell_paragraphs = 0; in_cell = true; }
                b"p" => {
                    if depth == 0 { body_order += 1; result.paragraph_positions.push(body_order); }
                    paragraph.clear();
                    paragraph_open = true;
                }
                b"t" => in_text = true,
                _ => {}
            },
            Event::Text(e) if in_text => {
                let piece = e.unescape().map_err(|e| e.to_string())?;
                text_bytes = text_bytes.checked_add(piece.len()).ok_or("DOCX text overflow")?;
                if text_bytes > MAX_TEXT_BYTES { return Err("DOCX text limit exceeded".into()); }
                paragraph.push_str(&piece);
            }
            Event::Empty(e) => match e.local_name().as_ref() {
                b"tab" if paragraph_open => paragraph.push('\t'),
                b"br" | b"cr" if paragraph_open => paragraph.push('\n'),
                b"p" => {
                    paragraphs += 1;
                    if paragraphs > MAX_PARAGRAPHS { return Err("DOCX paragraph limit exceeded".into()); }
                    if in_cell {
                        if cell_paragraphs != 0 { cell.push('\n'); }
                        cell_paragraphs += 1;
                    } else if depth == 0 {
                        body_order += 1;
                        result.paragraph_positions.push(body_order);
                        result.paragraphs.push(String::new());
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => {
                    paragraphs += 1;
                    if paragraphs > MAX_PARAGRAPHS { return Err("DOCX paragraph limit exceeded".into()); }
                    if in_cell {
                        if cell_paragraphs != 0 { cell.push('\n'); }
                        cell.push_str(&paragraph);
                        cell_paragraphs += 1;
                    } else if depth == 0 {
                        result.paragraphs.push(std::mem::take(&mut paragraph));
                    }
                    paragraph_open = false;
                }
                b"tc" if depth == 1 => {
                    cells += 1;
                    if cells > MAX_CELLS { return Err("DOCX cell limit exceeded".into()); }
                    row.push(std::mem::take(&mut cell));
                    in_cell = false;
                }
                b"tr" if depth == 1 => table.push(std::mem::take(&mut row)),
                b"tbl" if depth == 1 => {
                    result.tables.push(std::mem::take(&mut table));
                    depth = 0;
                }
                _ => {}
            },
            Event::DocType(_) => return Err("DOCX DTD unsupported".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 || in_cell || paragraph_open {
        return Err("Incomplete DOCX structure".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn package(xml: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(xml.as_bytes()).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn russian_paragraphs_and_tables_retain_order_and_coordinates() {
        let bytes = package(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>Счёт № 12</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Артикул</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>00123</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>Товар</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>Количество</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:t>ИНН 7707083893</w:t></w:r></w:p>
            </w:body></w:document>"#);
        let doc = extract(&bytes).unwrap();
        assert_eq!(doc.paragraphs, vec!["Счёт № 12", "ИНН 7707083893"]);
        assert_eq!(doc.tables[0][0], vec!["Артикул", "00123"]);
        assert_eq!(doc.tables[0][1], vec!["Товар", "Количество"]);
        assert_eq!(doc.paragraph_positions, vec![1,3]);
        assert_eq!(doc.table_positions, vec![2]);
    }

    #[test]
    fn keeps_empty_cell_paragraphs_and_word_line_breaks() {
        let doc = extract(&package(
            r#"<w:document xmlns:w="x"><w:body><w:tbl><w:tr><w:tc>
                <w:p></w:p><w:p><w:r><w:t>Строка</w:t><w:tab/><w:t>2</w:t><w:br/><w:t>Текст</w:t></w:r></w:p>
                </w:tc></w:tr></w:tbl></w:body></w:document>"#
        )).unwrap();
        assert_eq!(doc.tables[0][0][0], "\nСтрока\t2\nТекст");
    }

    #[test]
    fn keeps_self_closing_empty_word_paragraphs() {
        let doc = extract(&package(
            r#"<w:document xmlns:w="x"><w:body><w:p/><w:tbl><w:tr><w:tc>
                <w:p/><w:p><w:r><w:t>Артикул</w:t></w:r></w:p>
                </w:tc></w:tr></w:tbl></w:body></w:document>"#
        )).unwrap();
        assert_eq!(doc.paragraphs, vec![""]);
        assert_eq!(doc.tables[0][0][0], "\nАртикул");
        assert_eq!(doc.paragraph_positions, vec![1]);
        assert_eq!(doc.table_positions, vec![2]);
    }

    #[test]
    fn rejects_corruption_missing_parts_and_dtd() {
        assert!(extract(b"not a zip").is_err());
        assert!(extract(&package("<broken")).is_err());
        assert!(extract(&package("<!DOCTYPE x><w:document/>")).is_err());
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file("other.xml", zip::write::SimpleFileOptions::default()).unwrap();
        assert!(extract(&writer.finish().unwrap().into_inner()).is_err());
    }

    #[test]
    fn rejects_oversized_xml() {
        assert!(extract(&package(&format!("<w:document>{}</w:document>", "x".repeat(MAX_XML_BYTES as usize)))).is_err());
    }
}


/// Word 97–2003: read the main document's logical character stream using its
/// FIB and CLX piece table, rather than scanning arbitrary binary data for text.
/// MS-DOC sections 2.4.1 (retrieving text), 2.9.177 (PlcPcd).
pub(super) const DOC_VERSION: &str = "1";

fn doc_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let v = bytes.get(offset..offset + 2).ok_or("Truncated DOC structure")?;
    Ok(u16::from_le_bytes([v[0], v[1]]))
}
fn doc_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let v = bytes.get(offset..offset + 4).ok_or("Truncated DOC structure")?;
    Ok(u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

pub(super) fn extract_legacy_doc(bytes: &[u8]) -> Result<WordDocument, String> {
    // Some programs save OOXML with the .doc extension.
    if bytes.starts_with(b"PK\x03\x04") { return extract(bytes); }
    const MAX_STREAM: u64 = 16 * 1024 * 1024;
    if bytes.len() as u64 > MAX_STREAM { return Err("DOC size limit exceeded".into()); }
    if !bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        return Err("Unsupported DOC container (expected Word 97–2003)".into());
    }
    let mut file = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut word = Vec::new();
    file.open_stream("/WordDocument").map_err(|e| e.to_string())?
        .take(MAX_STREAM + 1).read_to_end(&mut word).map_err(|e| e.to_string())?;
    if word.len() as u64 > MAX_STREAM { return Err("DOC stream limit exceeded".into()); }
    if doc_u16(&word, 0)? != 0xa5ec || doc_u16(&word, 2)? < 0x00c1 {
        return Err("Unsupported DOC version (Word 97 or later required)".into());
    }
    let flags = doc_u16(&word, 10)?;
    if flags & 0x8100 != 0 { return Err("DOC_PASSWORD_REQUIRED".into()); }
    let table_name = if flags & 0x0200 != 0 { "/1Table" } else { "/0Table" };
    let mut table = Vec::new();
    file.open_stream(table_name).map_err(|e| e.to_string())?
        .take(MAX_STREAM + 1).read_to_end(&mut table).map_err(|e| e.to_string())?;
    if table.len() as u64 > MAX_STREAM { return Err("DOC table stream limit exceeded".into()); }
    decode_doc_pieces(&word, &table)
}

fn decode_doc_pieces(word: &[u8], table: &[u8]) -> Result<WordDocument, String> {
    let csw = doc_u16(word, 32)? as usize;
    let cslw_offset = 34 + csw * 2;
    let cslw = doc_u16(word, cslw_offset)? as usize;
    if cslw < 4 { return Err("Invalid DOC FIB".into()); }
    let lw = cslw_offset + 2;
    let main_chars = doc_u32(word, lw + 12)? as usize;
    if main_chars == 0 { return Err("DOC contains no main text".into()); }
    if main_chars > MAX_TEXT_BYTES { return Err("DOC text limit exceeded".into()); }
    let pair_count_offset = lw + cslw * 4;
    if doc_u16(word, pair_count_offset)? < 34 { return Err("Missing DOC piece table".into()); }
    let clx_pair = pair_count_offset + 2 + 33 * 8;
    let offset = doc_u32(word, clx_pair)? as usize;
    let len = doc_u32(word, clx_pair + 4)? as usize;
    let end = offset.checked_add(len).ok_or("Invalid DOC CLX size")?;
    let clx = table.get(offset..end).ok_or("Truncated DOC CLX")?;
    let mut at = 0usize;
    // Skip formatting-property records, which precede the character piece table.
    while clx.get(at) == Some(&1) {
        let n = doc_u16(clx, at + 1)? as usize;
        at = at.checked_add(3 + n).ok_or("Invalid DOC CLX offset")?;
        if at > clx.len() { return Err("Truncated DOC property record".into()); }
    }
    if clx.get(at) != Some(&2) { return Err("Missing DOC PlcPcd".into()); }
    let plc_len = doc_u32(clx, at + 1)? as usize;
    let start = at + 5;
    let end = start.checked_add(plc_len).ok_or("Invalid DOC PlcPcd size")?;
    let plc = clx.get(start..end).ok_or("Truncated DOC PlcPcd")?;
    if plc_len < 16 || (plc_len - 4) % 12 != 0 { return Err("Invalid DOC PlcPcd length".into()); }
    let pieces = (plc_len - 4) / 12;
    if pieces > 200_000 || doc_u32(plc, 0)? != 0 { return Err("Invalid DOC piece count or initial CP".into()); }
    let pcd_start = (pieces + 1) * 4;
    let mut units = Vec::<u16>::new();
    for i in 0..pieces {
        let cp = doc_u32(plc, i * 4)? as usize;
        let next = doc_u32(plc, (i + 1) * 4)? as usize;
        if next < cp { return Err("Invalid DOC character ordering".into()); }
        if cp >= main_chars { break; }
        let count = next.min(main_chars) - cp;
        let fc = doc_u32(plc, pcd_start + i * 8 + 2)?;
        let compressed = fc & 0x4000_0000 != 0;
        let mut file_offset = (fc & 0x3fff_ffff) as usize;
        if compressed { file_offset /= 2; }
        let byte_count = count.checked_mul(if compressed { 1 } else { 2 }).ok_or("DOC text overflow")?;
        let end = file_offset.checked_add(byte_count).ok_or("Invalid DOC text offset")?;
        let data = word.get(file_offset..end).ok_or("Truncated DOC text piece")?;
        if compressed {
            // MS-DOC compressed pieces use the specified single-byte mapping;
            // Cyrillic and other non-Latin Word 97+ text normally uses UTF-16.
            let (decoded, _, _) = encoding_rs::WINDOWS_1252.decode(data);
            units.extend(decoded.encode_utf16());
        } else {
            units.extend(data.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])));
        }
        if units.len() > main_chars { return Err("Invalid DOC text length".into()); }
    }
    if units.len() != main_chars { return Err("Incomplete DOC main document".into()); }
    let raw = String::from_utf16(&units).map_err(|_| "Invalid DOC UTF-16")?;
    let mut text = String::new();
    // Field instructions are not visible document content. Keep cached field results.
    let mut fields = Vec::new();
    for ch in raw.chars() {
        match ch {
            '\u{13}' => {
                if fields.len() >= 64 { return Err("DOC field nesting limit exceeded".into()); }
                fields.push(false);
            }
            '\u{14}' => { if let Some(result) = fields.last_mut() { *result = true; } }
            '\u{15}' => { fields.pop(); }
            _ if fields.iter().any(|result| !result) => {}
            '\r' | '\n' | '\u{0b}' | '\u{0c}' => text.push('\n'),
            '\t' | '\u{07}' => text.push('\t'),
            ch if !ch.is_control() => text.push(ch),
            _ => {}
        }
        if text.len() > MAX_TEXT_BYTES { return Err("DOC text limit exceeded".into()); }
    }
    if text.trim().is_empty() { return Err("DOC contains no readable text; OCR may be required".into()); }
    // Preserve cell delimiters and paragraph order as a text block. Do not invent
    // table geometry without decoding Word's paragraph-formatting records.
    Ok(WordDocument {
        paragraphs: vec![text.trim().to_owned()], paragraph_positions: vec![0],
        tables: Vec::new(), table_positions: Vec::new(),
    })
}

#[cfg(test)]
pub(super) fn legacy_doc_fixture() -> Vec<u8> {
    use std::io::Write;
    let text: Vec<u16> = "Карточка предприятия\rИНН\u{07}7707083893\u{07}\rКПП 773601001\r".encode_utf16().collect();
    let mut word = vec![0u8; 1024];
    word[0..2].copy_from_slice(&0xa5ecu16.to_le_bytes());
    word[2..4].copy_from_slice(&0x00c1u16.to_le_bytes());
    word[10..12].copy_from_slice(&0x0200u16.to_le_bytes());
    word[32..34].copy_from_slice(&14u16.to_le_bytes());
    word[62..64].copy_from_slice(&22u16.to_le_bytes());
    word[76..80].copy_from_slice(&(text.len() as u32).to_le_bytes());
    word[152..154].copy_from_slice(&93u16.to_le_bytes());
    word[422..426].copy_from_slice(&21u32.to_le_bytes());
    for unit in &text { word.extend(unit.to_le_bytes()); }
    let mut table = vec![2];
    table.extend(16u32.to_le_bytes());
    table.extend(0u32.to_le_bytes());
    table.extend((text.len() as u32).to_le_bytes());
    table.extend(0u16.to_le_bytes());
    table.extend(1024u32.to_le_bytes());
    table.extend(0u16.to_le_bytes());
    let mut cfb = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    cfb.create_stream("/WordDocument").unwrap().write_all(&word).unwrap();
    cfb.create_stream("/1Table").unwrap().write_all(&table).unwrap();
    cfb.flush().unwrap();
    cfb.into_inner().into_inner()
}

#[cfg(test)]
#[test]
fn legacy_doc_reads_cyrillic_and_valid_inn() {
    let bytes = legacy_doc_fixture();
    let extracted = extract_legacy_doc(&bytes).unwrap();
    assert!(extracted.paragraphs[0].contains("Карточка предприятия"));
    assert_eq!(super::inn::find_inns(&extracted.paragraphs[0]), vec!["7707083893".to_string()]);
    assert!(extract_legacy_doc(b"not a DOC").is_err());
}
