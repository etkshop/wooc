//! First document extractor: spreadsheet values with original sheet/cell coordinates.
use rusqlite::{Connection, params, TransactionBehavior};
use calamine::{Reader, Xls, Xlsx, Data};
use std::io::Cursor;

const VERSION: &str = "2";
const PDF_VERSION: &str = "7";
const INVOICE_RETRY_VERSION: &str = "2";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_CELLS: usize = 200_000;
pub(super) type Cell = (u32,u32,String,String,Option<String>);
pub(super) type Sheet = (String, Vec<Cell>);

fn typed_value(v: &Data) -> String {
    use serde_json::json;
    match v {
        Data::Int(n) => json!({"type":"integer","value":n}),
        Data::Float(n) => json!({"type":"number","value":n}),
        Data::Bool(n) => json!({"type":"boolean","value":n}),
        Data::String(n) => json!({"type":"string","value":n}),
        Data::Empty => json!({"type":"empty","value":null}),
        other => json!({"type":"excel","value":other.to_string()}),
    }.to_string()
}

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
        let mut cells = std::collections::BTreeMap::new();
        for (r,c,v) in range.used_cells() {
            if matches!(v, Data::Empty) { continue; }
            cells.insert((row+r as u32+1,col+c as u32+1),(v.to_string(),typed_value(v),None));
        }
        let formulas = book.worksheet_formula(&name).map_err(|e| e.to_string())?;
        let (fr,fc) = formulas.start().unwrap_or((0,0));
        count = count.checked_add(formulas.get_size().0.saturating_mul(formulas.get_size().1)).ok_or("Cell limit")?;
        if count > MAX_CELLS { return Err("Cell limit exceeded".into()); }
        for (r,c,formula) in formulas.used_cells() {
            if formula.is_empty() { continue; }
            cells.entry((fr+r as u32+1,fc+c as u32+1))
                .or_insert_with(|| (String::new(),typed_value(&Data::Empty),None)).2 = Some(formula.clone());
        }
        let cells = cells.into_iter().map(|((r,c),(raw,value,formula))| (r,c,raw,value,formula)).collect();
        result.push((name,cells));
    }
    Ok(result)
}

// Preflight archive metadata before handing the workbook to calamine.
pub(super) fn check_zip(bytes: &[u8]) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if archive.len() > 4096 { return Err("Archive entry limit exceeded".into()); }
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        total = total.checked_add(entry.size()).ok_or("Archive size overflow")?;
        if total > 64 * 1024 * 1024 { return Err("Archive expansion limit exceeded".into()); }
    }
    Ok(())
}

pub(super) fn extract(filename: &str, bytes: Vec<u8>) -> Result<Vec<Sheet>, String> {
    if bytes.len() > MAX_BYTES { return Err("Document size limit exceeded".into()); }
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".xlsx") {
        check_zip(&bytes)?;
        let mut book = Xlsx::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        read_sheets(&mut book)
    } else {
        let mut book = Xls::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        read_sheets(&mut book)
    }
}

enum Extracted {
    Sheets(Vec<Sheet>),
    Pages(Vec<(u32,String)>),
    Word(super::docx_extraction::WordDocument),
}

// Optional local Poppler executable: preserves invoice columns, no network or shell.
fn layout_pdf(bytes: &[u8]) -> Option<Vec<(u32,String)>> {
    use std::io::{Read,Write};
    use std::process::Stdio;
    use std::time::{Duration,Instant};
    let executable = ["/opt/homebrew/bin/pdftotext","/usr/local/bin/pdftotext","/usr/bin/pdftotext"]
        .into_iter().find(|p|std::path::Path::new(p).is_file())?;
    let mut child=crate::background_process::command(executable).args(["-layout","-enc","UTF-8","-","-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut input=child.stdin.take()?;
    let output=child.stdout.take()?;
    let data=bytes.to_vec();
    let writer=std::thread::spawn(move || input.write_all(&data));
    let reader=std::thread::spawn(move || {
        let mut data=Vec::new();
        output.take(8*1024*1024+1).read_to_end(&mut data).map(|_|data)
    });
    let start=Instant::now();
    let success=loop {
        match child.try_wait() {
            Ok(Some(status))=>break status.success(),
            Ok(None) if start.elapsed()<Duration::from_secs(30)=>std::thread::sleep(Duration::from_millis(25)),
            _=>{let _=child.kill();let _=child.wait();break false;}
        }
    };
    let written=writer.join().ok()?.is_ok();
    let data=reader.join().ok()?.ok()?;
    if !success || !written || data.len()>8*1024*1024 {return None;}
    let text=String::from_utf8(data).ok()?;
    let pages:Vec<_>=text.split_terminator('\x0c').enumerate().map(|(i,t)|((i+1) as u32,t.to_string())).collect();
    if pages.is_empty() || pages.len()>500 {return None;}
    Some(pages)
}

fn extract_pdf(bytes: &[u8]) -> Result<Extracted,String> {
    let doc = lopdf::Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() { return Err("PDF_PASSWORD_REQUIRED".into()); }
    let pages = doc.get_pages();
    if pages.len() > 500 { return Err("PDF page limit exceeded".into()); }
    if pages.is_empty() { return Err("PDF contains no pages".into()); }
    if let Some(layout)=layout_pdf(bytes) { return Ok(Extracted::Pages(layout)); }
    let mut result = Vec::new();
    let mut total = 0usize;
    for page in pages.keys() {
        let text = doc.extract_text(&[*page]).map_err(|e| format!("PDF page {page}: {e}"))?;
        total = total.checked_add(text.len()).ok_or("PDF text size overflow")?;
        if total > 8 * 1024 * 1024 { return Err("PDF text limit exceeded".into()); }
        result.push((*page,text));
    }
    Ok(Extracted::Pages(result))
}

// Read-only bounded preflight for an unsent attachment. No archive writes.
pub(super) fn draft_invoice(bytes:&[u8])->Result<Option<super::invoice_parser::Invoice>,String>{
    if bytes.len()>4*1024*1024{return Err("PDF слишком большой для предварительной проверки".into());}
    let Extracted::Pages(pages)=extract_pdf(bytes)? else{return Ok(None);};
    let text=pages.into_iter().map(|(_,text)|text).collect::<Vec<_>>().join("\n");
    Ok(super::invoice_parser::parse(&text))
}

// Preserve historical duplicates (including referenced evidence), but prevent new ones.
fn ensure_queue_guards(db: &Connection) -> Result<(), String> {
    let ready:bool=db.query_row("SELECT count(*)=3 FROM sqlite_master WHERE name IN ('document_extractions_no_duplicate','document_extractions_lookup','document_jobs')",[],|r|r.get(0)).map_err(|e|e.to_string())?;
    if ready { return Ok(()); }
    db.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS document_extractions_no_duplicate
         BEFORE INSERT ON document_extractions
         WHEN EXISTS(SELECT 1 FROM document_extractions
           WHERE document_id=NEW.document_id AND extractor=NEW.extractor AND version=NEW.version)
         BEGIN SELECT RAISE(IGNORE); END;
         CREATE INDEX IF NOT EXISTS document_extractions_lookup
         ON document_extractions(document_id,extractor,version);
         CREATE TABLE IF NOT EXISTS document_jobs (
           document_id INTEGER NOT NULL REFERENCES documents(id),
           extractor TEXT NOT NULL, version TEXT NOT NULL,
           status TEXT NOT NULL CHECK(status IN ('pending','running','completed','failed')),
           attempts INTEGER NOT NULL DEFAULT 0,
           updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
           error TEXT,
           PRIMARY KEY(document_id,extractor,version));"
    ).map_err(|e| e.to_string())
}

// Read only envelope headers; do not decode/copy a potentially large EML
// simply to establish whether its invoice was sent from this account.
fn invoice_source_outgoing(db: &Connection, document: i64) -> Result<bool,String> {
    use mailparse::MailHeaderMap;
    let (account,raw):(String,Vec<u8>)=db.query_row(
        "SELECT m.account,substr(m.raw,1,65536) FROM documents d JOIN attachments a ON a.id=d.attachment_id JOIN mail_messages m ON m.id=a.message_id WHERE d.id=?1",
        [document],|r|Ok((r.get(0)?,r.get(1)?))
    ).map_err(|e|e.to_string())?;
    let login=serde_json::from_str::<serde_json::Value>(&account).ok()
        .and_then(|v|v.get(2).and_then(|x|x.as_str()).map(str::to_owned)).unwrap_or(account);
    if login.is_empty() || !(raw.windows(4).any(|w|w==b"\r\n\r\n") || raw.windows(2).any(|w|w==b"\n\n")) {return Ok(false);}
    let Ok((headers,_))=mailparse::parse_headers(&raw) else {return Ok(false);};
    let from=headers.get_all_values("From");
    if from.len()!=1 {return Ok(false);}
    let senders=super::parse_participant_addresses(&from[0]);
    Ok(senders.len()==1 && senders[0].eq_ignore_ascii_case(&login))
}

// Targeted parser-only upgrade. Keep the existing PDF extraction version,
// pages, user edits and all previously persisted invoice sources intact.
// The document job is committed atomically with any recovered invoice.
pub(super) fn recover_cached_invoices(db: &mut Connection) -> Result<usize,String> {
    if super::mail_sync::background_yield(){return Ok(0);}
    ensure_queue_guards(db)?;
    let candidates:Vec<(i64,i64)>={
        let mut stmt=db.prepare(
            "SELECT d.id,e.id
             FROM documents d JOIN attachments a ON a.id=d.attachment_id
             JOIN document_extractions e ON e.id=(SELECT max(x.id) FROM document_extractions x WHERE x.document_id=d.id AND x.extractor='pdf' AND x.status='completed')
             WHERE NOT EXISTS(SELECT 1 FROM invoice_sources i WHERE i.message_id=a.message_id AND i.attachment_id=a.id)
               AND NOT EXISTS(SELECT 1 FROM document_jobs j WHERE j.document_id=d.id AND j.extractor='invoice-parse' AND j.version=?1)
               AND EXISTS(SELECT 1 FROM mail_locations l JOIN settings s ON s.key='processing-folders'
                   JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
                   WHERE l.message_id=a.message_id AND coalesce(json_extract(f.value,'$.mode'),'process')='process')
               AND (EXISTS(SELECT 1 FROM document_blocks b WHERE b.extraction_id=e.id AND b.kind='invoice-result'
                    AND json_valid(b.text) AND json_extract(b.text,'$.status')='validation_failed')
                    OR instr(a.filename,'Счет')>0 OR instr(a.filename,'счет')>0
                    OR instr(a.filename,'Счёт')>0 OR instr(a.filename,'счёт')>0
                    OR instr(a.filename,'СЧЕТ')>0 OR instr(a.filename,'СЧЁТ')>0
                    OR instr(lower(a.filename),'invoice')>0)
             ORDER BY d.id DESC LIMIT 2"
        ).map_err(|e|e.to_string())?;
        let rows=stmt.query_map([INVOICE_RETRY_VERSION],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|e|e.to_string())?;
        rows.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?
    };
    let mut recovered=0;
    for (document,extraction) in candidates {
        if super::mail_sync::background_yield(){break;}
        let text={
            let mut stmt=db.prepare("SELECT text FROM document_blocks WHERE extraction_id=?1 AND kind='page' ORDER BY ordinal").map_err(|e|e.to_string())?;
            let rows=stmt.query_map([extraction],|r|r.get::<_,String>(0)).map_err(|e|e.to_string())?;
            let mut text=String::new();
            for row in rows {
                let page=row.map_err(|e|e.to_string())?;
                if text.len().saturating_add(page.len())>8*1024*1024 {text.clear();break;}
                text.push_str(&page);text.push('\n');
            }
            text
        };
        let invoice=super::invoice_parser::parse(&text);
        let outgoing=invoice.is_some() && invoice_source_outgoing(db,document)?;
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e|e.to_string())?;
        // Recheck the selected extraction, opt-in and absence of an existing
        // source inside the transaction. An already saved source must win.
        let eligible:bool=tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM documents d JOIN attachments a ON a.id=d.attachment_id
             JOIN document_extractions e ON e.id=?2 AND e.document_id=d.id AND e.extractor='pdf' AND e.status='completed'
             WHERE d.id=?1 AND e.id=(SELECT max(x.id) FROM document_extractions x WHERE x.document_id=d.id AND x.extractor='pdf' AND x.status='completed')
             AND NOT EXISTS(SELECT 1 FROM invoice_sources i WHERE i.message_id=a.message_id AND i.attachment_id=a.id)
             AND EXISTS(SELECT 1 FROM mail_locations l JOIN settings s ON s.key='processing-folders'
               JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
               WHERE l.message_id=a.message_id AND coalesce(json_extract(f.value,'$.mode'),'process')='process'))",
            params![document,extraction],|r|r.get(0)
        ).map_err(|e|e.to_string())?;
        if !eligible{continue;}
        let claimed=tx.execute("INSERT OR IGNORE INTO document_jobs(document_id,extractor,version,status,attempts) VALUES(?1,'invoice-parse',?2,'completed',1)",params![document,INVOICE_RETRY_VERSION]).map_err(|e|e.to_string())?;
        if claimed==0{continue;}
        let outcome=match invoice {
            Some(invoice) if outgoing=>{
                super::invoice_parser::save(&tx,extraction,&invoice).map_err(|e|e.to_string())?;
                recovered+=1;
                serde_json::json!({"status":"saved","number":invoice.number,"items":invoice.items.len(),"parserVersion":INVOICE_RETRY_VERSION})
            },
            Some(_)=>serde_json::json!({"status":"incoming_or_unknown_invoice","parserVersion":INVOICE_RETRY_VERSION}),
            None=>serde_json::json!({"status":"validation_failed","parserVersion":INVOICE_RETRY_VERSION}),
        };
        // Keep the original result block as historical evidence; a second
        // tiny diagnostic record describes the parser-only retry.
        tx.execute("INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,-2,'invoice-retry-result',?2,'{}')",params![extraction,outcome.to_string()]).map_err(|e|e.to_string())?;
        tx.execute("UPDATE document_jobs SET error=CASE WHEN ?3='saved' THEN NULL ELSE ?3 END WHERE document_id=?1 AND extractor='invoice-parse' AND version=?2",params![document,INVOICE_RETRY_VERSION,outcome["status"].as_str()]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e|e.to_string())?;
    }
    Ok(recovered)
}

// One worker, bounded batch. Parse outside the SQLite write transaction.
pub(super) fn process_selected(db: &mut Connection) -> Result<(), String> {
    if super::mail_sync::background_yield() { return Ok(()); }
    process_for_message(db, None)
}

// A visible message uses the same durable queue and claims, ahead of the archive.
pub(super) fn process_for_message(db: &mut Connection, message_id: Option<&str>) -> Result<(), String> {
    ensure_queue_guards(db)?;
    // Recover abandoned claims after a conservative lease; never reset active claims each pass.
    db.execute("UPDATE document_jobs SET status='pending',error='Interrupted extraction' WHERE status='running' AND updated_at<=unixepoch()-1800 AND attempts<3", []).map_err(|e| e.to_string())?;
    db.execute("UPDATE document_jobs SET status='failed',error='Interrupted extraction: retry limit reached' WHERE status='running' AND updated_at<=unixepoch()-1800 AND attempts>=3", []).map_err(|e| e.to_string())?;
    let ids = {
        let mut stmt = db.prepare(
            "SELECT d.id FROM documents d JOIN attachments a ON a.id=d.attachment_id
             JOIN mail_locations l ON l.message_id=a.message_id
             LEFT JOIN local_mail lm USING(account,folder,validity,uid)
             JOIN settings s ON s.key='processing-folders'
             JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account
               AND json_extract(f.value,'$.folder')=l.folder
             WHERE coalesce(json_extract(f.value,'$.mode'),'process')='process'
               AND (?5 IS NULL OR a.message_id=?5)
               AND (lower(a.filename) LIKE '%.xlsx' OR lower(a.filename) LIKE '%.xls' OR lower(a.filename) LIKE '%.pdf' OR lower(a.filename) LIKE '%.docx' OR lower(a.filename) LIKE '%.doc')
               AND NOT EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.extractor=CASE WHEN lower(a.filename) LIKE '%.pdf' THEN 'pdf' WHEN lower(a.filename) LIKE '%.docx' THEN 'docx' WHEN lower(a.filename) LIKE '%.doc' THEN 'doc' ELSE 'spreadsheet' END AND e.version=CASE WHEN lower(a.filename) LIKE '%.pdf' THEN ?2 WHEN lower(a.filename) LIKE '%.docx' THEN ?3 WHEN lower(a.filename) LIKE '%.doc' THEN ?4 ELSE ?1 END)
               AND NOT EXISTS(SELECT 1 FROM document_jobs j WHERE j.document_id=d.id AND j.extractor=CASE WHEN lower(a.filename) LIKE '%.pdf' THEN 'pdf' WHEN lower(a.filename) LIKE '%.docx' THEN 'docx' WHEN lower(a.filename) LIKE '%.doc' THEN 'doc' ELSE 'spreadsheet' END AND j.version=CASE WHEN lower(a.filename) LIKE '%.pdf' THEN ?2 WHEN lower(a.filename) LIKE '%.docx' THEN ?3 WHEN lower(a.filename) LIKE '%.doc' THEN ?4 ELSE ?1 END AND (j.status<>'pending' OR j.attempts>=3))
             GROUP BY d.id ORDER BY max(coalesce(lm.date_utc,0)) DESC,d.id LIMIT ?6").map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![VERSION,PDF_VERSION,super::docx_extraction::VERSION,super::docx_extraction::DOC_VERSION,message_id,if message_id.is_some(){2}else{1}], |r| r.get::<_,i64>(0)).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>,_>>().map_err(|e| e.to_string())?
    };
    for id in ids {
        if message_id.is_none() && super::mail_sync::background_yield() { break; }
        let (name, bytes): (String, Option<Vec<u8>>) = db.query_row(
            "SELECT a.filename, CASE WHEN coalesce(length(b.content),length(a.content))<=?2 THEN coalesce(b.content,a.content) ELSE NULL END FROM documents d JOIN attachments a ON a.id=d.attachment_id LEFT JOIN blob_content b ON b.sha256=a.blob_sha256 WHERE d.id=?1",
            params![id,MAX_BYTES as i64], |r| Ok((r.get(0)?,r.get(1)?))).map_err(|e| e.to_string())?;
        let pdf = name.to_ascii_lowercase().ends_with(".pdf");
        let docx = name.to_ascii_lowercase().ends_with(".docx");
        let doc = name.to_ascii_lowercase().ends_with(".doc");
        let version = if pdf { PDF_VERSION } else if docx { super::docx_extraction::VERSION } else if doc { super::docx_extraction::DOC_VERSION } else { VERSION };
        let extractor = if pdf { "pdf" } else if docx { "docx" } else if doc { "doc" } else { "spreadsheet" };
        let claimed = db.execute(
            "INSERT INTO document_jobs(document_id,extractor,version,status,attempts)
             VALUES(?1,?2,?3,'running',1)
             ON CONFLICT(document_id,extractor,version) DO UPDATE SET
             status='running',attempts=attempts+1,updated_at=unixepoch(),error=NULL
             WHERE document_jobs.status='pending' AND document_jobs.attempts<3",
            params![id,extractor,version]
        ).map_err(|e| e.to_string())?;
        if claimed == 0 { continue; }
        let claim_attempt:i64 = db.query_row("SELECT attempts FROM document_jobs WHERE document_id=?1 AND extractor=?2 AND version=?3",params![id,extractor,version],|r|r.get(0)).map_err(|e|e.to_string())?;
        let parse_timing=super::performance::time("document_parse");
        let result = match bytes {
            Some(bytes) => std::panic::catch_unwind(|| if pdf { extract_pdf(&bytes) } else if docx { super::docx_extraction::extract(&bytes).map(Extracted::Word) } else if doc { super::docx_extraction::extract_legacy_doc(&bytes).map(Extracted::Word) } else { extract(&name,bytes).map(Extracted::Sheets) }).unwrap_or_else(|_| Err("Document parser panicked".into())),
            None => Err("Document size limit exceeded".into()),
        };
        // Prepare invoice parsing and sender validation outside the writer.
        // The original mail and extracted bytes are immutable; the claim and
        // folder policy are revalidated before committing any extracted data.
        let mut invoice_result = None;
        if let Ok(Extracted::Pages(pages)) = &result {
            let text=pages.iter().map(|(_,text)|text.as_str()).collect::<Vec<_>>().join("\n");
            if super::invoice_parser::has_invoice_heading(&text) {
                let invoice=super::invoice_parser::parse(&text);
                let outgoing=invoice.is_some() && invoice_source_outgoing(db,id)?;
                invoice_result=Some((invoice,outgoing));
            }
        }
        drop(parse_timing);
        let wait=super::performance::time("document_write_wait");
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        drop(wait);
        let _write=super::performance::time("document_write_transaction");
        let owns_claim:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM document_jobs WHERE document_id=?1 AND extractor=?2 AND version=?3 AND status='running' AND attempts=?4)",params![id,extractor,version,claim_attempt],|r|r.get(0)).map_err(|e|e.to_string())?;
        if !owns_claim { continue; }
        let eligible: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM documents d JOIN attachments a ON a.id=d.attachment_id
             JOIN mail_locations l ON l.message_id=a.message_id JOIN settings s ON s.key='processing-folders'
             JOIN json_each(s.payload) f ON json_extract(f.value,'$.account')=l.account AND json_extract(f.value,'$.folder')=l.folder
             WHERE d.id=?1 AND coalesce(json_extract(f.value,'$.mode'),'process')='process'
             AND NOT EXISTS(SELECT 1 FROM document_extractions e WHERE e.document_id=d.id AND e.extractor=?3 AND e.version=?2))",
            params![id,version,extractor], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !eligible {
            tx.execute("UPDATE document_jobs SET status='pending',updated_at=unixepoch() WHERE document_id=?1 AND extractor=?2 AND version=?3",params![id,extractor,version]).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            continue;
        }
        let (status,error) = match &result { Ok(_) => ("completed",None), Err(e) => ("failed",Some(e.as_str())) };
        let inserted = tx.execute("INSERT OR IGNORE INTO document_extractions(document_id,extractor,version,status,error) VALUES(?1,?5,?2,?3,?4)",params![id,version,status,error,extractor]).map_err(|e| e.to_string())?;
        if inserted == 0 { continue; }
        let extraction = tx.last_insert_rowid();
        if let Ok(Extracted::Sheets(sheets)) = &result {
            for (index,(name,cells)) in sheets.iter().enumerate() {
                let locator = serde_json::json!({"sheet":name,"sheet_index":index}).to_string();
                tx.execute("INSERT INTO document_tables(extraction_id,ordinal,title,locator_json) VALUES(?1,?2,?3,?4)",params![extraction,index as i64,name,locator]).map_err(|e| e.to_string())?;
                let table = tx.last_insert_rowid();
                let mut stmt = tx.prepare("INSERT INTO document_cells(table_id,row_index,column_index,raw_text,value_json,formula) VALUES(?1,?2,?3,?4,?5,?6)").map_err(|e| e.to_string())?;
                for (r,c,v,value,formula) in cells { stmt.execute(params![table,r,c,v,value,formula]).map_err(|e| e.to_string())?; }
            }
        }
        if let Ok(Extracted::Pages(pages)) = &result {
            for (page,text) in pages {
                let empty = text.trim().is_empty();
                let locator = serde_json::json!({"page":page,"ocr_required":empty}).to_string();
                tx.execute("INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,?2,?3,?4,?5)",
                    params![extraction,page,if empty {"ocr-required"} else {"page"},text,locator]).map_err(|e| e.to_string())?;
            }
        }
        if let Some((invoice,outgoing))=invoice_result {
            let outcome=match invoice {
                Some(invoice) if outgoing=>{
                    super::invoice_parser::save(&tx,extraction,&invoice).map_err(|e|e.to_string())?;
                    serde_json::json!({"status":"saved","number":invoice.number,"items":invoice.items.len()})
                },
                Some(_)=>serde_json::json!({"status":"incoming_invoice"}),
                None=>serde_json::json!({"status":"validation_failed"}),
            };
            tx.execute("INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,-1,'invoice-result',?2,'{}')",params![extraction,outcome.to_string()]).map_err(|e|e.to_string())?;
            // This document has already used the new invoice parser. The
            // archive retry worker must not attempt the same cached text.
            tx.execute("INSERT OR IGNORE INTO document_jobs(document_id,extractor,version,status,attempts,error) VALUES(?1,'invoice-parse',?2,'completed',1,CASE WHEN ?3='saved' THEN NULL ELSE ?3 END)",params![id,INVOICE_RETRY_VERSION,outcome["status"].as_str()]).map_err(|e|e.to_string())?;
        }
        if let Ok(Extracted::Word(word)) = &result {
            for (index, paragraph) in word.paragraphs.iter().enumerate() {
                let locator = serde_json::json!({"paragraph": index + 1, "body_order": word.paragraph_positions[index]}).to_string();
                tx.execute(
                    "INSERT INTO document_blocks(extraction_id,ordinal,kind,text,locator_json) VALUES(?1,?2,'paragraph',?3,?4)",
                    params![extraction,index as i64,paragraph,locator]
                ).map_err(|e| e.to_string())?;
            }
            for (index, rows) in word.tables.iter().enumerate() {
                let locator = serde_json::json!({"table": index + 1, "body_order": word.table_positions[index]}).to_string();
                tx.execute(
                    "INSERT INTO document_tables(extraction_id,ordinal,title,locator_json) VALUES(?1,?2,NULL,?3)",
                    params![extraction,index as i64,locator]
                ).map_err(|e| e.to_string())?;
                let table_id = tx.last_insert_rowid();
                let mut stmt = tx.prepare(
                    "INSERT INTO document_cells(table_id,row_index,column_index,raw_text,value_json,formula) VALUES(?1,?2,?3,?4,?5,NULL)"
                ).map_err(|e| e.to_string())?;
                for (row_index, row) in rows.iter().enumerate() {
                    for (column_index, value) in row.iter().enumerate() {
                        let json = serde_json::json!({"type":"string","value":value}).to_string();
                        stmt.execute(params![table_id,(row_index+1) as i64,(column_index+1) as i64,value,json])
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        tx.execute("UPDATE document_jobs SET status=?4,error=?5,updated_at=unixepoch()
                    WHERE document_id=?1 AND extractor=?2 AND version=?3",
                   params![id,extractor,version,status,error]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn docx_fixture() -> Vec<u8> {
        use std::io::Write;
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>Заявка на поставку</w:t></w:r></w:p>
            <w:tbl><w:tr>
            <w:tc><w:p><w:r><w:t>Артикул</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>00123</w:t></w:r></w:p></w:tc>
            </w:tr></w:tbl>
            <w:p><w:r><w:t>ИНН 7707083893</w:t></w:r></w:p>
            </w:body></w:document>"#;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        // A minimally conforming OOXML package, including its content-type and root relationship metadata.
        let parts = [
            ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#),
            ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#),
            ("word/document.xml", xml),
        ];
        for (path, body) in parts {
            writer.start_file(path, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn document_db(filename: &str, content: &[u8]) -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE settings(key TEXT PRIMARY KEY, payload TEXT NOT NULL);
             CREATE TABLE raw_messages(account TEXT, folder TEXT, validity INTEGER, uid INTEGER, raw BLOB);
             CREATE TABLE local_mail(account TEXT,folder TEXT,validity INTEGER,uid INTEGER,date_utc INTEGER);"
        ).unwrap();
        db.execute_batch(include_str!("../migrations/0002_mail_identity.sql")).unwrap();
        db.execute_batch(include_str!("../migrations/0003_document_analysis.sql")).unwrap();
        db.execute_batch(
            "CREATE TABLE blob_content(sha256 TEXT PRIMARY KEY NOT NULL, size INTEGER NOT NULL CHECK(size>=0), content BLOB NOT NULL);
             ALTER TABLE attachments ADD COLUMN blob_sha256 TEXT;"
        ).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1','account',x'00')", []).unwrap();
        db.execute(
            "INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES('account','INBOX',1,1,'m1')",
            []
        ).unwrap();
        db.execute(
            "INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",
            [r#"[{"account":"account","folder":"INBOX","mode":"store"}]"#]
        ).unwrap();
        db.execute(
            "INSERT INTO attachments(message_id,part_path,filename,mime_type,content)
             VALUES('m1','1',?1,'application/vnd.openxmlformats-officedocument.wordprocessingml.document',?2)",
            params![filename,content]
        ).unwrap();
        db
    }

    #[test]
    fn cached_invoice_retry_preserves_pdf_extraction_and_is_idempotent() {
        let mut db=super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        let account=serde_json::json!(["imap.example.test",993,"sales@example.test"]).to_string();
        let folders=serde_json::json!([{"account":account,"folder":"Sent","mode":"process"},{"account":account,"folder":"Store","mode":"store"}]).to_string();
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)",[folders]).unwrap();
        let text="Счёт на оплату № Т-42 от 22 декабря 2026 г.\nПоставщик ИНН 7707083893\nПокупатель ИНН 500100732259\nТовары (работы, услуги)\nКоличество\nЦена\nНДС\nСумма НДС\nСумма\n1 УТ00001\nККТ-61А\n1\nшт\n200,00\n22%\n36,07\n200,00\nИтого:\n200,00\nВ т.ч. НДС (22%):\n36,07\nИтого с НДС:\n200,00\nВсего наименований 1, на сумму 200,00 RUB";
        for (uid,id,folder,from) in [(1,"out","Sent","sales@example.test"),(2,"incoming","Sent","buyer@example.test"),(3,"stored","Store","sales@example.test")] {
            let raw=format!("From: {from}\r\nTo: buyer@example.test\r\nSubject: Invoice\r\n\r\nTest").into_bytes();
            db.execute("INSERT INTO mail_messages(id,account,raw) VALUES(?1,?2,?3)",params![id,account,raw]).unwrap();
            db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES(?1,?2,1,?3,?4)",params![account,folder,uid,id]).unwrap();
            db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES(?1,'1','test.pdf','application/pdf',x'00')",[id]).unwrap();
            let document:i64=db.query_row("SELECT d.id FROM documents d JOIN attachments a ON a.id=d.attachment_id WHERE a.message_id=?1",[id],|r|r.get(0)).unwrap();
            db.execute("INSERT INTO document_extractions(document_id,extractor,version,status) VALUES(?1,'pdf','7','completed')",[document]).unwrap();
            let extraction=db.last_insert_rowid();
            db.execute("INSERT INTO document_blocks(extraction_id,ordinal,kind,text) VALUES(?1,1,'page',?2),(?1,-1,'invoice-result','{\"status\":\"validation_failed\"}')",params![extraction,text]).unwrap();
        }
        assert_eq!(recover_cached_invoices(&mut db).unwrap(),1);
        assert_eq!(recover_cached_invoices(&mut db).unwrap(),0);
        let count=|table:&str|db.query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap();
        assert_eq!(count("invoice_sources"),1);
        assert_eq!(count("invoice_revisions"),1);
        assert_eq!(count("document_extractions"),3);
        assert_eq!(count("attachments"),3);
        let item:String=db.query_row("SELECT name FROM invoice_items",[],|r|r.get(0)).unwrap();
        assert_eq!(item,"ККТ-61А");
        let jobs:i64=db.query_row("SELECT count(*) FROM document_jobs WHERE extractor='invoice-parse' AND version=?1",[INVOICE_RETRY_VERSION],|r|r.get(0)).unwrap();
        assert_eq!(jobs,2);
    }

    #[test]
    fn legacy_doc_uses_existing_persistent_document_queue() {
        let bytes = crate::docx_extraction::legacy_doc_fixture();
        let mut db = document_db("Карточка предприятия.DOC", &bytes);
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders','[{\"account\":\"account\",\"folder\":\"INBOX\",\"mode\":\"process\"}]') ON CONFLICT(key) DO NOTHING", []).unwrap();
        // The fixture uses the same folder setup as the DOCX persistence test.
        let (account, folder): (String, String) = db.query_row("SELECT account,folder FROM mail_locations LIMIT 1", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        db.execute("UPDATE settings SET payload=?1 WHERE key='processing-folders'", [serde_json::json!([{"account":account,"folder":folder,"mode":"process"}]).to_string()]).unwrap();
        process_selected(&mut db).unwrap();
        process_selected(&mut db).unwrap();
        let (extractor,status): (String,String) = db.query_row("SELECT extractor,status FROM document_extractions", [], |r| Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!((extractor,status), ("doc".into(),"completed".into()));
        let body: String = db.query_row("SELECT text FROM document_blocks WHERE kind='paragraph'", [], |r| r.get(0)).unwrap();
        assert!(body.contains("7707083893"));
        assert_eq!(db.query_row("SELECT count(*) FROM document_extractions", [], |r| r.get::<_,i64>(0)).unwrap(),1);
    }

    #[test]
    fn docx_persistence_is_opt_in_atomic_and_idempotent() {
        let bytes = docx_fixture();
        let mut db = document_db("заявка.docx", &bytes);
        process_selected(&mut db).unwrap();
        let count = |db: &Connection, table: &str| -> i64 {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
        };
        assert_eq!(count(&db,"document_extractions"),0);
        db.execute(
            "UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]
        ).unwrap();
        process_selected(&mut db).unwrap();
        process_selected(&mut db).unwrap();
        assert_eq!(count(&db,"document_extractions"),1);
        assert_eq!(count(&db,"document_blocks"),2);
        assert_eq!(count(&db,"document_tables"),1);
        assert_eq!(count(&db,"document_cells"),2);
        assert_eq!(db.query_row(
            "SELECT extractor,version,status FROM document_extractions",
            [], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))
        ).unwrap(),("docx".into(),crate::docx_extraction::VERSION.into(),"completed".into()));
        let (row,col,text,kind):(i64,i64,String,String) = db.query_row(
            "SELECT c.row_index,c.column_index,c.raw_text,json_extract(c.value_json,'$.type')
             FROM document_cells c WHERE c.column_index=2",
            [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))
        ).unwrap();
        assert_eq!((row,col,text,kind),(1,2,"00123".into(),"string".into()));
        assert_eq!(db.query_row(
            "SELECT json_extract(locator_json,'$.body_order') FROM document_blocks WHERE ordinal=1",
            [],|r|r.get::<_,i64>(0)
        ).unwrap(),3);
        let mut check = db.prepare("PRAGMA foreign_key_check").unwrap();
        assert!(check.query([]).unwrap().next().unwrap().is_none());
    }

    #[test]
    fn active_claim_is_not_reset_and_exhausted_claim_is_failed() {
        let mut db = document_db("quotation.docx", &docx_fixture());
        ensure_queue_guards(&db).unwrap();
        db.execute("UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]).unwrap();
        db.execute("INSERT INTO document_jobs(document_id,extractor,version,status,attempts)
                    SELECT id,'docx',?1,'running',3 FROM documents",
                    [crate::docx_extraction::VERSION]).unwrap();
        process_selected(&mut db).unwrap();
        let state = |db:&Connection| db.query_row("SELECT status FROM document_jobs",[],|r|r.get::<_,String>(0)).unwrap();
        assert_eq!(state(&db),"running");
        db.execute("UPDATE document_jobs SET updated_at=unixepoch()-1801",[]).unwrap();
        process_selected(&mut db).unwrap();
        assert_eq!(state(&db),"failed");
        assert_eq!(db.query_row("SELECT count(*) FROM document_extractions",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn interrupted_job_resumes_and_finishes_once() {
        let mut db = document_db("quotation.docx", &docx_fixture());
        ensure_queue_guards(&db).unwrap();
        db.execute("UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]).unwrap();
        db.execute("INSERT INTO document_jobs(document_id,extractor,version,status,attempts,updated_at)
                    SELECT id,'docx',?1,'running',1,unixepoch()-1801 FROM documents",
                    [crate::docx_extraction::VERSION]).unwrap();
        process_selected(&mut db).unwrap();
        process_selected(&mut db).unwrap();
        let state:(String,i64)=db.query_row("SELECT status,attempts FROM document_jobs",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
        assert_eq!(state,("completed".into(),2));
        assert_eq!(db.query_row("SELECT count(*) FROM document_extractions",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }

    #[test]
    fn database_guard_prevents_duplicate_versions_without_removing_history() {
        let db = document_db("quotation.docx", &docx_fixture());
        ensure_queue_guards(&db).unwrap();
        let sql = "INSERT INTO document_extractions(document_id,extractor,version,status)
                   SELECT id,'docx','1','pending' FROM documents";
        assert_eq!(db.execute(sql, []).unwrap(), 1);
        assert_eq!(db.execute(sql, []).unwrap(), 0);
        assert_eq!(db.execute(&sql.replace("'1'","'2'"), []).unwrap(), 1);
    }

    #[test]
    fn upgrading_docx_version_preserves_previous_extraction() {
        let bytes = docx_fixture();
        let mut db = document_db("quotation.docx",&bytes);
        db.execute(
            "UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]
        ).unwrap();
        db.execute(
            "INSERT INTO document_extractions(document_id,extractor,version,status,error)
             SELECT id,'docx','0','failed','earlier parser' FROM documents",
            []
        ).unwrap();
        process_selected(&mut db).unwrap();
        process_selected(&mut db).unwrap();
        let count:i64 = db.query_row(
            "SELECT count(*) FROM document_extractions WHERE extractor='docx'",
            [], |r|r.get(0)
        ).unwrap();
        assert_eq!(count,2);
        let old:String = db.query_row(
            "SELECT error FROM document_extractions WHERE version='0'",
            [],|r|r.get(0)
        ).unwrap();
        assert_eq!(old,"earlier parser");
        let new:String = db.query_row(
            "SELECT status FROM document_extractions WHERE version=?1",
            [crate::docx_extraction::VERSION],|r|r.get(0)
        ).unwrap();
        assert_eq!(new,"completed");
    }

    #[test]
    fn oversized_docx_is_recorded_without_parsing_or_content_loss() {
        let bytes = vec![0u8; MAX_BYTES + 1];
        let mut db = document_db("oversized.docx", &bytes);
        db.execute(
            "UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]
        ).unwrap();
        process_selected(&mut db).unwrap();
        let (status,error):(String,String) = db.query_row(
            "SELECT status,error FROM document_extractions",[],|r|Ok((r.get(0)?,r.get(1)?))
        ).unwrap();
        assert_eq!(status,"failed");
        assert!(error.contains("size limit"));
        let original_len:i64 = db.query_row(
            "SELECT length(content) FROM attachments",[],|r|r.get(0)
        ).unwrap();
        assert_eq!(original_len,bytes.len() as i64);
    }

    #[test]
    fn corrupt_docx_records_single_failure_without_partial_rows() {
        let mut db = document_db("broken.docx",b"not a zip");
        db.execute(
            "UPDATE settings SET payload=?1 WHERE key='processing-folders'",
            [r#"[{"account":"account","folder":"INBOX","mode":"process"}]"#]
        ).unwrap();
        process_selected(&mut db).unwrap();
        process_selected(&mut db).unwrap();
        let (status,error):(String,String) = db.query_row(
            "SELECT status,error FROM document_extractions",[],|r|Ok((r.get(0)?,r.get(1)?))
        ).unwrap();
        assert_eq!(status,"failed");
        assert!(!error.is_empty());
        for table in ["document_blocks","document_tables","document_cells"] {
            let count:i64=db.query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get(0)).unwrap();
            assert_eq!(count,0);
        }
        let count:i64=db.query_row("SELECT count(*) FROM document_extractions",[],|r|r.get(0)).unwrap();
        assert_eq!(count,1);
    }

    #[test]
    fn typed_values_preserve_numeric_and_string_distinction() {
        let n: serde_json::Value = serde_json::from_str(&typed_value(&Data::Int(123))).unwrap();
        let s: serde_json::Value = serde_json::from_str(&typed_value(&Data::String("00123".into()))).unwrap();
        assert_eq!(n["value"],123);
        assert_eq!(s["value"],"00123");
    }
    #[test]
    fn reads_real_xlsx_with_offset_and_formula() {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let files = [
            ("[Content_Types].xml", r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Invoice" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
            ("xl/worksheets/sheet1.xml", r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="B3:D3"/><sheetData><row r="3"><c r="B3" t="inlineStr"><is><t>00123</t></is></c><c r="C3"><v>15</v></c><c r="D3"><f>C3*2</f><v>30</v></c></row></sheetData></worksheet>"#),
        ];
        for (name,xml) in files {
            zip.start_file(name,zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let sheets = extract("invoice.xlsx",bytes).unwrap();
        assert_eq!(sheets[0].0,"Invoice");
        let cells = &sheets[0].1;
        assert_eq!((cells[0].0,cells[0].1,cells[0].2.as_str()),(3,2,"00123"));
        assert_eq!((cells[2].0,cells[2].1),(3,4));
        assert_eq!(cells[2].4.as_deref(),Some("C3*2"));
    }
    #[test]
    fn extracts_text_from_pdf_with_page_number() {
        use lopdf::{dictionary, Document, Object, Stream};
        use lopdf::content::{Content, Operation};
        let mut doc = Document::with_version("1.4");
        let pages = doc.new_object_id();
        let font = doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
        let content = Content { operations: vec![
            Operation::new("BT",vec![]),
            Operation::new("Tf",vec!["F1".into(),12.into()]),
            Operation::new("Td",vec![50.into(),700.into()]),
            Operation::new("Tj",vec![Object::string_literal("INN 7707083893")]),
            Operation::new("ET",vec![]),
        ]};
        let stream = doc.add_object(Stream::new(dictionary! {},content.encode().unwrap()));
        let page = doc.add_object(dictionary! {
            "Type"=>"Page","Parent"=>pages,"Contents"=>stream,
            "Resources"=>dictionary! {"Font"=>dictionary! {"F1"=>font}},
            "MediaBox"=>vec![0.into(),0.into(),595.into(),842.into()],
        });
        doc.objects.insert(pages,Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}));
        let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
        doc.trailer.set("Root",root);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        match extract_pdf(&bytes).unwrap() {
            Extracted::Pages(p) => { assert_eq!(p[0].0,1); assert!(p[0].1.contains("7707083893")); }
            _ => panic!("Expected PDF pages"),
        }
    }
    #[test]
    fn rejects_corrupt_pdf() {
        assert!(extract_pdf(b"not a pdf").is_err());
    }
    #[test]
    fn reads_empty_pdf_page_without_inventing_text() {
        use lopdf::{dictionary, Document, Object, Stream};
        let mut doc = Document::with_version("1.4");
        let pages = doc.new_object_id();
        let content = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary! {},
            "MediaBox" => vec![0.into(),0.into(),595.into(),842.into()],
        });
        doc.objects.insert(pages,Object::Dictionary(dictionary! {
            "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
        }));
        let root = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
        doc.trailer.set("Root",root);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        match extract_pdf(&bytes).unwrap() {
            Extracted::Pages(p) => { assert_eq!(p.len(),1); assert!(p[0].1.trim().is_empty()); }
            _ => panic!("Expected PDF pages"),
        }
    }
    #[test]
    fn rejects_corrupt_workbooks() {
        for name in ["bad.xls","bad.xlsx"] { assert!(extract(name,b"not a workbook".to_vec()).is_err()); }
    }
}
