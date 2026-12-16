//! First document extractor: spreadsheet values with original sheet/cell coordinates.
use rusqlite::{Connection, params, TransactionBehavior};
use calamine::{Reader, Xls, Xlsx, Data};
use std::io::Cursor;

const VERSION: &str = "1";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_CELLS: usize = 200_000;
type Sheet = (String, Vec<(u32,u32,String)>);

fn read_sheets<R: Reader<Cursor<Vec<u8>>, Error: std::fmt::Display>>(book: &mut R) -> Result<Vec<Sheet>, String> {
    let mut result = Vec::new();
    let mut count = 0usize;
    for name in book.sheet_names().to_vec() {
        let range = book.worksheet_range(&name).map_err(|e| e.to_string())?;
        let (row, col) = range.start().unwrap_or((0,0));
        {
            count = count.checked_add(range.get_size().0.saturating_mul(range.get_size().1)).ok_or("Cell limit")?;
            if count > MAX_CELLS { return Err("Cell limit exceeded".into()); }
        }
        let cells = range.used_cells().filter(|(_,_,v)| !matches!(v, Data::Empty))
            .map(|(r,c,v)| (row+r as u32+1,col+c as u32+1,v.to_string())).collect();
        result.push((name,cells));
    }
    Ok(result)
}

fn extract(filename: &str, bytes: Vec<u8>) -> Result<Vec<Sheet>, String> {
    if bytes.len() > MAX_BYTES { return Err("Document size limit exceeded".into()); }
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".xlsx") {
        let mut book = Xlsx::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        read_sheets(&mut book)
    } else {
        let mut book = Xls::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        read_sheets(&mut book)
    }
}

// One worker, bounded batch. Parse outside the SQLite write transaction.
pub(super) fn process_selected(db: &mut Connection) -> Result<(), String> {
    let ids = {
        let mut stmt = db.prepare(
            "SELECT DISTINCT d.id FROM documents d JOIN attachments a ON a.id=d.attachment_id
             JOIN mail_locations l ON l.message_id=a.message_id
             JOIN settings s ON s.key='processing-folders'
             JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account
               AND json_extract(f.value,'$.folder')=l.folder
             WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process'
               AND (lower(a.filename) LIKE '%.xlsx' OR lower(a.filename) LIKE '%.xls')
               AND NOT EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.extractor='spreadsheet' AND e.version=?1)
             ORDER BY d.id LIMIT 2").map_err(|e| e.to_string())?;
        let rows = stmt.query_map([VERSION], |r| r.get::<_,i64>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?
    };
    for id in ids {
        let (name, bytes): (String, Option<Vec<u8>>) = db.query_row(
            "SELECT a.filename, CASE WHEN length(a.content)<=?2 THEN a.content ELSE NULL END FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE d.id=?1",
            params![id,MAX_BYTES as i64], |r| Ok((r.get(0)?,r.get(1)?))).map_err(|e| e.to_string())?;
        let result = match bytes {
            Some(bytes) => std::panic::catch_unwind(|| extract(&name,bytes)).unwrap_or_else(|_| Err("Spreadsheet parser panicked".into())),
            None => Err("Document size limit exceeded".into()),
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let eligible: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM documents d JOIN attachments a ON a.id=d.attachment_id
             JOIN mail_locations l ON l.message_id=a.message_id JOIN settings s ON s.key='processing-folders'
             JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
             WHERE d.id=?1 AND coalesce(json_extract(f.value,'$.mode'),'process')='process'
             AND NOT EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.extractor='spreadsheet' AND e.version=?2))",
            params![id,VERSION], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !eligible { continue; }
        let (status,error) = match &result { Ok(_) => ("completed",None), Err(e) => ("failed",Some(e.as_str())) };
        tx.execute("INSERT INTO document_extractions(document_id,extractor,version,status,error) VALUES(?1,'spreadsheet',?2,?3,?4)",params![id,VERSION,status,error]).map_err(|e| e.to_string())?;
        let extraction = tx.last_insert_rowid();
        if let Ok(sheets) = result {
            for (index,(name,cells)) in sheets.into_iter().enumerate() {
                let locator = serde_json::json!({"sheet":name,"sheet_index":index}).to_string();
                tx.execute("INSERT INTO document_tables(extraction_id,ordinal,title,locator_json) VALUES(?1,?2,?3,?4)",params![extraction,index as i64,name,locator]).map_err(|e| e.to_string())?;
                let table = tx.last_insert_rowid();
                let mut stmt = tx.prepare("INSERT INTO document_cells(table_id,row_index,column_index,raw_text) VALUES(?1,?2,?3,?4)").map_err(|e| e.to_string())?;
                for (r,c,v) in cells { stmt.execute(params![table,r,c,v]).map_err(|e| e.to_string())?; }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_corrupt_workbooks() {
        for name in ["bad.xls","bad.xlsx"] { assert!(extract(name,b"not a workbook".to_vec()).is_err()); }
    }
}
