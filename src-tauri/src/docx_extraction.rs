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
