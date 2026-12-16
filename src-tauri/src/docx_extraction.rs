//! Read WordprocessingML without executing embedded content.
use std::io::{Cursor, Read};
use quick_xml::{Reader, events::Event};

pub(super) struct WordDocument {
    pub paragraphs: Vec<String>,
    pub tables: Vec<Vec<Vec<String>>>,
}

pub(super) fn extract(bytes: &[u8]) -> Result<WordDocument,String> {
    super::document_extraction::check_zip(bytes)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let entry = archive.by_name("word/document.xml").map_err(|e| e.to_string())?;
    let mut xml = Vec::new();
    entry.take(8 * 1024 * 1024 + 1).read_to_end(&mut xml).map_err(|e| e.to_string())?;
    if xml.len() > 8 * 1024 * 1024 { return Err("DOCX XML limit exceeded".into()); }
    let mut reader = Reader::from_reader(xml.as_slice());
    let mut result = WordDocument { paragraphs: Vec::new(), tables: Vec::new() };
    let mut table = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut paragraph = String::new();
    let mut depth = 0usize;
    let mut in_text = false;
    let mut in_cell = false;
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => match e.local_name().as_ref() {
                b"tbl" => { depth += 1; if depth > 1 { return Err("Nested DOCX tables unsupported".into()); } table.clear(); }
                b"tr" if depth == 1 => row.clear(),
                b"tc" if depth == 1 => { cell.clear(); in_cell = true; }
                b"p" => paragraph.clear(),
                b"t" => in_text = true,
                _ => {}
            },
            Event::Text(e) if in_text => paragraph.push_str(&e.unescape().map_err(|e| e.to_string())?),
            Event::Empty(e) => match e.local_name().as_ref() {
                b"tab" => paragraph.push('\t'),
                b"br" => paragraph.push('\n'),
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => {
                    if in_cell { if !cell.is_empty() { cell.push('\n'); } cell.push_str(&paragraph); }
                    else if depth == 0 { result.paragraphs.push(std::mem::take(&mut paragraph)); }
                }
                b"tc" if depth == 1 => { row.push(std::mem::take(&mut cell)); in_cell = false; }
                b"tr" if depth == 1 => table.push(std::mem::take(&mut row)),
                b"tbl" if depth == 1 => { result.tables.push(std::mem::take(&mut table)); depth = 0; }
                _ => {}
            },
            Event::DocType(_) => return Err("DOCX DTD unsupported".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 || in_cell { return Err("Incomplete DOCX table".into()); }
    Ok(result)
}
