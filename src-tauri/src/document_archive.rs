//! Permanent, deduplicated offline archive of important commercial documents.
//! Only folders explicitly configured with mode=commercial are scanned; no
//! background download happens by default and no real account is used in tests.
use crate::blob_content;
use crate::ocr::sha256_hex;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_FETCH_BATCH: usize = 8;
const MAX_FETCH_BYTES: i64 = 24 * 1024 * 1024;
const RUNNING_LEASE_SECONDS: i64 = 1800;
const LOCAL_SCAN_BATCH: usize = 8;
const REMOTE_SCAN_BATCH: usize = 128;
const VERIFY_BATCH: usize = 128;

pub(super) fn migrate(db: Connection) -> Result<Connection, String> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version >= 23 { return Ok(db); }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        db.execute_batch(include_str!("../migrations/0023_document_archive.sql")).map_err(|e| e.to_string())?;
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(23)", []).map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=23;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => { db.execute_batch("COMMIT;").map_err(|e| e.to_string())?; Ok(db) }
        Err(error) => { let _ = db.execute_batch("ROLLBACK;"); Err(error) }
    }
}

pub(super) fn migrate_identity(db: Connection) -> Result<Connection, String> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if version >= 26 { return Ok(db); }
    db.execute_batch("BEGIN IMMEDIATE;").map_err(|e| e.to_string())?;
    let result = (|| -> Result<(), String> {
        let has_column: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('document_archive_links') WHERE name='source_section')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !has_column {
            db.execute_batch(include_str!("../migrations/0026_archive_identity.sql")).map_err(|e| e.to_string())?;
        }
        db.execute("INSERT OR IGNORE INTO storage_migrations(version) VALUES(26)", []).map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA user_version=26;").map_err(|e| e.to_string())?;
        Ok(())
    })();
    match result {
        Ok(()) => { db.execute_batch("COMMIT;").map_err(|e| e.to_string())?; Ok(db) }
        Err(error) => { let _ = db.execute_batch("ROLLBACK;"); Err(error) }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ArchiveJob {
    pub id: i64,
    pub account: String,
    pub folder: String,
    pub validity: u32,
    pub uid: u32,
    pub section: String,
    pub filename: String,
    pub mime_type: String,
    pub encoding: String,
    pub message_id: String,
    pub encoded_size: i64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ArchiveStats {
    pub archives: i64,
    pub total_bytes: i64,
    pub available: i64,
    pub missing: i64,
    pub links: i64,
    pub pending_jobs: i64,
    pub failed_jobs: i64,
    pub configured_folders: i64,
}

fn commercial_attachment_sql(filename:&str,mime:&str)->String{
    let extensions=[".pdf",".doc",".docx",".xls",".xlsx",".odt",".ods",".rtf",".txt",".csv",".png",".jpg",".jpeg",".tif",".tiff"];
    let prefixes=["application/pdf","application/msword","application/vnd.ms-excel","application/vnd.openxmlformats-officedocument","text/csv","image/"];
    let mut clauses:Vec<String>=extensions.iter().map(|ext|format!("lower({filename}) LIKE '%{ext}'")).collect();
    clauses.extend(prefixes.iter().map(|prefix|format!("lower({mime}) LIKE '{prefix}%'")));
    format!("({})",clauses.join(" OR "))
}

fn configured_folders(db: &Connection) -> Result<Vec<(String, String)>, String> {
    let mut stmt = db
        .prepare("SELECT DISTINCT json_extract(f.value,'$.account'),json_extract(f.value,'$.folder') FROM settings s JOIN json_each(s.payload) f WHERE s.key='document-archive-folders' AND json_extract(f.value,'$.mode')='commercial' AND length(trim(coalesce(json_extract(f.value,'$.account'),'')))>0 AND length(trim(coalesce(json_extract(f.value,'$.folder'),'')))>0")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn store_archive(
    db: &Connection,
    filename: &str,
    mime_type: &str,
    content: &[u8],
    link: &ArchiveLink,
) -> Result<i64, String> {
    if content.len() > MAX_BYTES { return Err("Документ превышает лимит офлайн-архива 16 МиБ".into()); }
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    let hash = blob_content::store_blob(&tx, content)?;
    tx.execute(
        "INSERT OR IGNORE INTO document_archive(sha256,filename,mime_type,size,status,last_verified_at) VALUES(?1,?2,?3,?4,'available',unixepoch())",
        params![hash, filename, mime_type, content.len() as i64],
    ).map_err(|e| e.to_string())?;
    let archive_id: i64 = tx
        .query_row("SELECT id FROM document_archive WHERE sha256=?1", [&hash], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE document_archive SET status='available',last_verified_at=unixepoch() WHERE id=?1",
        [archive_id],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO document_archive_links(archive_id,message_id,attachment_id,document_id,original_filename,source_account,source_folder,source_validity,source_uid,source_section) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![archive_id, link.message_id, link.attachment_id, link.document_id, filename, link.account, link.folder, link.validity, link.uid, link.section],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(archive_id)
}

struct ArchiveLink {
    message_id: String,
    attachment_id: Option<i64>,
    document_id: Option<i64>,
    account: String,
    folder: String,
    validity: Option<u32>,
    uid: Option<u32>,
    section: String,
}

/// Archive already-local commercial attachments and queue remote ones in opted-in folders.
pub(super) fn scan_and_archive_local(db: &Connection, should_yield:impl Fn()->bool) -> Result<usize, String> {
    let folders = configured_folders(db)?;
    if folders.is_empty() { return Ok(0); }
    let mut archived = 0usize;
    for (account, folder) in &folders {
        if should_yield(){return Ok(archived);}
        // Filter metadata before LIMIT. No binary content enters this batch.
        // Preserve the existing processing-folder eligibility and stable links.
        let local:Vec<(i64,i64,String,String,String,u32,u32)>={
            let sql=format!(
                "SELECT a.id,d.id,a.filename,a.mime_type,l.message_id,l.validity,l.uid
                 FROM attachments a JOIN documents d ON d.attachment_id=a.id
                 LEFT JOIN blob_content bc ON bc.sha256=a.blob_sha256
                 JOIN mail_locations l ON l.message_id=a.message_id
                 WHERE l.account=?1 AND l.folder=?2
                   AND EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='processing-folders' AND json_extract(f.value,'$.account')=?1 AND json_extract(f.value,'$.folder')=?2)
                   AND coalesce(length(bc.content),length(a.content))<=?3
                   AND {}
                   AND a.id NOT IN (SELECT al.attachment_id FROM document_archive_links al JOIN document_archive ar ON ar.id=al.archive_id WHERE al.attachment_id IS NOT NULL AND ar.status='available')
                 ORDER BY a.id,l.validity,l.uid LIMIT ?4",commercial_attachment_sql("a.filename","a.mime_type"));
            let mut stmt=db.prepare(&sql).map_err(|e|e.to_string())?;
            let rows=stmt.query_map(params![account,folder,MAX_BYTES as i64,LOCAL_SCAN_BATCH as i64],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).map_err(|e|e.to_string())?;
            rows.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?
        };
        let mut seen=std::collections::HashSet::new();
        for (attachment_id,document_id,filename,mime,message_id,validity,uid) in local{
            if should_yield(){return Ok(archived);}
            if !seen.insert(attachment_id){continue;}
            if !folder_opt_in(db,account,folder)?{break;}
            // Read only one original and recheck its exact location and archive status.
            let content:Option<Vec<u8>>=db.query_row(
                "SELECT coalesce(bc.content,a.content) FROM attachments a LEFT JOIN blob_content bc ON bc.sha256=a.blob_sha256
                 JOIN documents d ON d.attachment_id=a.id JOIN mail_locations l ON l.message_id=a.message_id
                 WHERE a.id=?1 AND d.id=?2 AND l.account=?3 AND l.folder=?4 AND l.validity=?5 AND l.uid=?6
                 AND a.filename=?7 AND a.mime_type=?8 AND l.message_id=?9
                 AND coalesce(length(bc.content),length(a.content))<=?10
                 AND NOT EXISTS(SELECT 1 FROM document_archive_links al JOIN document_archive ar ON ar.id=al.archive_id WHERE al.attachment_id=a.id AND ar.status='available')",
                params![attachment_id,document_id,account,folder,validity,uid,filename,mime,message_id,MAX_BYTES as i64],|r|r.get(0)
            ).optional().map_err(|e|e.to_string())?;
            let Some(content)=content else{continue;};
            store_archive(db,&filename,&mime,&content,&ArchiveLink{
                message_id,attachment_id:Some(attachment_id),document_id:Some(document_id),
                account:account.clone(),folder:folder.clone(),validity:Some(validity),uid:Some(uid),section:String::new(),
            })?;
            archived+=1;
        }
        if should_yield(){return Ok(archived);}
        if !folder_opt_in(db,account,folder)?{continue;}
        // Skip non-documents, existing local parts and all existing jobs
        // before LIMIT; terminal failures are not silently retried.
        let remote:Vec<(u32,u32,String,String,String,String,String)>={
            let sql=format!(
                "SELECT rp.validity,rp.uid,rp.section,coalesce(rp.filename,'attachment-'||rp.section),rp.mime_type,coalesce(rp.transfer_encoding,'base64'),coalesce(l.message_id,json_extract(h.payload,'$.message_id'),'')
                 FROM remote_mime_parts rp
                 LEFT JOIN mail_locations l ON l.account=rp.account AND l.folder=rp.folder AND l.validity=rp.validity AND l.uid=rp.uid
                 LEFT JOIN headers h ON h.account=rp.account AND h.folder=rp.folder AND h.validity=rp.validity AND h.uid=rp.uid
                 WHERE rp.account=?1 AND rp.folder=?2 AND rp.is_attachment=1
                   AND NOT (lower(coalesce(rp.disposition,''))='inline' AND lower(rp.mime_type) LIKE 'image/%')
                   AND coalesce(rp.encoded_size,0)<=?3 AND {}
                   AND NOT EXISTS(SELECT 1 FROM document_archive_links al WHERE al.source_account=rp.account AND al.source_folder=rp.folder AND al.source_validity=rp.validity AND al.source_uid=rp.uid AND al.source_section=rp.section)
                   AND NOT EXISTS(SELECT 1 FROM document_archive_jobs aj WHERE aj.account=rp.account AND aj.folder=rp.folder AND aj.validity=rp.validity AND aj.uid=rp.uid AND aj.section=rp.section)
                   AND NOT EXISTS(SELECT 1 FROM attachments a JOIN mail_locations ml ON ml.message_id=a.message_id WHERE ml.account=rp.account AND ml.folder=rp.folder AND ml.validity=rp.validity AND ml.uid=rp.uid AND a.filename=coalesce(rp.filename,'attachment-'||rp.section))
                 ORDER BY rp.uid,rp.section LIMIT ?4",commercial_attachment_sql("coalesce(rp.filename,'attachment-'||rp.section)","rp.mime_type"));
            let mut stmt=db.prepare(&sql).map_err(|e|e.to_string())?;
            let rows=stmt.query_map(params![account,folder,MAX_BYTES as i64,REMOTE_SCAN_BATCH as i64],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).map_err(|e|e.to_string())?;
            rows.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?
        };
        for (validity,uid,section,filename,mime,encoding,message_id) in remote{
            if should_yield(){return Ok(archived);}
            if !folder_opt_in(db,account,folder)?{break;}
            db.execute("INSERT OR IGNORE INTO document_archive_jobs(account,folder,validity,uid,section,filename,mime_type,encoding,message_id,status,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,'pending',unixepoch())",
                params![account,folder,validity,uid,section,filename,mime,encoding,message_id]).map_err(|e|e.to_string())?;
        }
    }
    // A small periodic verification batch, not a rewrite of the entire archive.
    if !should_yield(){
        db.execute("UPDATE document_archive SET status=CASE WHEN (SELECT length(bc.content) FROM blob_content bc WHERE bc.sha256=document_archive.sha256)=size AND size>0 THEN 'available' ELSE 'missing' END,last_verified_at=unixepoch() WHERE id IN (SELECT id FROM document_archive WHERE last_verified_at<unixepoch()-86400 ORDER BY last_verified_at,id LIMIT ?1)",[VERIFY_BATCH as i64]).map_err(|e|e.to_string())?;
    }
    Ok(archived)
}

pub(super) fn recover_stale_running_jobs(db: &Connection) -> Result<usize, String> {
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0)).unwrap_or(0);
    let stale = now - RUNNING_LEASE_SECONDS;
    let mut recovered = 0usize;
    recovered += db.execute(
        "UPDATE document_archive_jobs SET status='pending',error='Interrupted archive download',next_attempt_at=0,updated_at=unixepoch() WHERE status='running' AND updated_at<=?1 AND attempts<3",
        [stale],
    ).map_err(|e| e.to_string())?;
    recovered += db.execute(
        "UPDATE document_archive_jobs SET status='failed',error='Interrupted archive download: retry limit reached',updated_at=unixepoch() WHERE status='running' AND updated_at<=?1 AND attempts>=3",
        [stale],
    ).map_err(|e| e.to_string())?;
    Ok(recovered)
}

fn folder_opt_in(db: &Connection, account: &str, folder: &str) -> Result<bool, String> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='document-archive-folders' AND json_extract(f.value,'$.account')=?1 AND json_extract(f.value,'$.folder')=?2 AND json_extract(f.value,'$.mode')='commercial')",
        params![account, folder], |r| r.get(0),
    ).map_err(|e| e.to_string())
}

pub(super) fn pending_remote_jobs(db: &Connection, limit: usize) -> Result<Vec<ArchiveJob>, String> {
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0)).unwrap_or(0);
    let limit = limit.min(MAX_FETCH_BATCH).max(1);
    let mut stmt = db
        .prepare(
            "SELECT j.id,j.account,j.folder,j.validity,j.uid,j.section,j.filename,j.mime_type,j.encoding,j.message_id,
                    CASE WHEN coalesce(rp.encoded_size,0)>0 THEN rp.encoded_size ELSE ?3 END
             FROM document_archive_jobs j
             LEFT JOIN remote_mime_parts rp ON rp.account=j.account AND rp.folder=j.folder AND rp.validity=j.validity AND rp.uid=j.uid AND rp.section=j.section
             WHERE j.status IN ('pending','failed') AND j.attempts<3 AND j.next_attempt_at<=?1
               AND EXISTS(SELECT 1 FROM settings s JOIN json_each(s.payload) f WHERE s.key='document-archive-folders' AND json_extract(f.value,'$.account')=j.account AND json_extract(f.value,'$.folder')=j.folder AND json_extract(f.value,'$.mode')='commercial')
             ORDER BY j.updated_at,j.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![now, limit as i64, MAX_FETCH_BYTES], |r| {
            Ok(ArchiveJob {
                id: r.get(0)?, account: r.get(1)?, folder: r.get(2)?, validity: r.get(3)?, uid: r.get(4)?,
                section: r.get(5)?, filename: r.get(6)?, mime_type: r.get(7)?, encoding: r.get(8)?,
                message_id: r.get(9)?, encoded_size: r.get(10)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut total_bytes = 0i64;
    for row in rows {
        let job = row.map_err(|e| e.to_string())?;
        if !out.is_empty() && total_bytes.saturating_add(job.encoded_size) > MAX_FETCH_BYTES { break; }
        total_bytes = total_bytes.saturating_add(job.encoded_size);
        out.push(job);
        if out.len() >= limit { break; }
    }
    Ok(out)
}

pub(super) fn claim_job(db: &Connection, job_id: i64) -> Result<bool, String> {
    let (account, folder): (String, String) = match db
        .query_row("SELECT account,folder FROM document_archive_jobs WHERE id=?1", [job_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional().map_err(|e| e.to_string())? {
        Some(value) => value,
        None => return Ok(false),
    };
    if !folder_opt_in(db, &account, &folder)? { return Ok(false); }
    let changed = db
        .execute(
            "UPDATE document_archive_jobs SET status='running',attempts=attempts+1,error=NULL,updated_at=unixepoch() WHERE id=?1 AND status IN ('pending','failed') AND attempts<3 AND next_attempt_at<=unixepoch()",
            [job_id],
        )
        .map_err(|e| e.to_string())?;
    Ok(changed > 0)
}

pub(super) fn complete_job(db: &mut Connection, job: &ArchiveJob, content: &[u8]) -> Result<i64, String> {
    if !folder_opt_in(db, &job.account, &job.folder)? {
        fail_job(db, job.id, "Archive opt-in disabled before commit")?;
        return Err("Archive opt-in disabled before commit".into());
    }
    if content.len() > MAX_BYTES {
        fail_job(db, job.id, "Документ превышает лимит офлайн-архива")?;
        return Err("Документ превышает лимит офлайн-архива 16 МиБ".into());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let owns: bool = tx
        .query_row("SELECT EXISTS(SELECT 1 FROM document_archive_jobs WHERE id=?1 AND status='running')", [job.id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !owns { return Ok(0); }
    let hash = blob_content::store_blob(&tx, content)?;
    tx.execute(
        "INSERT OR IGNORE INTO document_archive(sha256,filename,mime_type,size,status,last_verified_at) VALUES(?1,?2,?3,?4,'available',unixepoch())",
        params![hash, job.filename, job.mime_type, content.len() as i64],
    ).map_err(|e| e.to_string())?;
    let (archive_id, stored_hash, stored_size, stored_len): (i64, String, i64, i64) = tx.query_row(
        "SELECT a.id,a.sha256,a.size,length(bc.content) FROM document_archive a LEFT JOIN blob_content bc ON bc.sha256=a.sha256 WHERE a.sha256=?1",
        [&hash], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).map_err(|e| e.to_string())?;
    if stored_hash != hash || stored_size != content.len() as i64 || stored_len != stored_size {
        return Err("Archive hash verification failed".into());
    }
    tx.execute(
        "INSERT OR IGNORE INTO document_archive_links(archive_id,message_id,original_filename,source_account,source_folder,source_validity,source_uid,source_section) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![archive_id, job.message_id, job.filename, job.account, job.folder, job.validity, job.uid, job.section],
    ).map_err(|e| e.to_string())?;
    let link_ok: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM document_archive_links WHERE archive_id=?1 AND source_account=?2 AND source_folder=?3 AND source_validity=?4 AND source_uid=?5 AND source_section=?6)",
        params![archive_id, job.account, job.folder, job.validity, job.uid, job.section], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if !link_ok { return Err("Archive link verification failed".into()); }
    tx.execute("UPDATE document_archive_jobs SET status='completed',error=NULL,updated_at=unixepoch() WHERE id=?1", [job.id]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(archive_id)
}

pub(super) fn fail_job(db: &Connection, job_id: i64, error: &str) -> Result<(), String> {
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0)).unwrap_or(0);
    let attempts: i64 = db.query_row("SELECT attempts FROM document_archive_jobs WHERE id=?1", [job_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?.unwrap_or(3);
    let delay = 60i64.saturating_mul(attempts.max(1)).min(1800);
    db.execute(
        "UPDATE document_archive_jobs SET status=CASE WHEN attempts>=3 THEN 'failed' ELSE 'pending' END,error=?2,next_attempt_at=?3,updated_at=unixepoch() WHERE id=?1",
        params![job_id, error.chars().take(300).collect::<String>(), now + delay],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Process local attachments/queue remote jobs. When `fetcher` is provided, pending
/// jobs are fetched in a bounded batch; `None` keeps them resumable for the background IMAP worker.
#[cfg(test)]
pub(super) fn process_with_fetcher<F>(db: &mut Connection, mut fetcher: F) -> Result<(usize, usize), String>
where
    F: FnMut(&ArchiveJob) -> Result<Vec<u8>, String>,
{
    let _ = recover_stale_running_jobs(db)?;
    let archived = scan_and_archive_local(db,||false)?;
    let jobs = pending_remote_jobs(db, MAX_FETCH_BATCH)?;
    let mut fetched = 0usize;
    let mut fetched_bytes = 0i64;
    for job in jobs {
        if fetched > 0 && fetched_bytes.saturating_add(job.encoded_size) > MAX_FETCH_BYTES { break; }
        if !claim_job(db, job.id)? { continue; }
        let claimed = job.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fetcher(&claimed)))
            .unwrap_or_else(|_| Err("Archive fetcher panicked".into()));
        match result {
            Ok(bytes) => {
                fetched_bytes = fetched_bytes.saturating_add(bytes.len() as i64);
                match complete_job(db, &claimed, &bytes) {
                    Ok(_) => fetched += 1,
                    Err(error) => { fail_job(db, claimed.id, &error)?; }
                }
            }
            Err(error) => fail_job(db, claimed.id, &error)?,
        }
    }
    Ok((archived, fetched))
}

pub(super) fn verify_integrity(db: &Connection) -> Result<serde_json::Value, String> {
    let mut stmt = db.prepare("SELECT a.id,a.sha256,a.size,bc.content FROM document_archive a LEFT JOIN blob_content bc ON bc.sha256=a.sha256").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,i64>(2)?, r.get::<_,Option<Vec<u8>>>(3)?))).map_err(|e| e.to_string())?;
    let mut checked = 0usize;
    let mut bad_hashes = 0usize;
    let mut bad_sizes = 0usize;
    for row in rows {
        let (id, hash, size, content) = row.map_err(|e| e.to_string())?;
        checked += 1;
        let hash_ok = content.as_deref().map(|bytes| sha256_hex(bytes) == hash).unwrap_or(false);
        let size_ok = content.as_deref().map(|bytes| bytes.len() as i64 == size && size > 0).unwrap_or(false);
        if !hash_ok { bad_hashes += 1; }
        if !size_ok { bad_sizes += 1; }
        if !hash_ok || !size_ok {
            db.execute("UPDATE document_archive SET status='missing',last_verified_at=unixepoch() WHERE id=?1", [id]).map_err(|e| e.to_string())?;
        } else {
            db.execute("UPDATE document_archive SET status='available',last_verified_at=unixepoch() WHERE id=?1", [id]).map_err(|e| e.to_string())?;
        }
    }
    let orphan_links: i64 = db.query_row("SELECT count(*) FROM document_archive_links l LEFT JOIN document_archive a ON a.id=l.archive_id WHERE a.id IS NULL", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({"checked": checked, "badHashes": bad_hashes, "badSizes": bad_sizes, "orphanLinks": orphan_links}))
}

pub(super) fn status(db: &Connection) -> Result<ArchiveStats, String> {
    let count = |sql: &str| -> Result<i64, String> {
        db.query_row(sql, [], |r| r.get(0)).map_err(|e| e.to_string())
    };
    Ok(ArchiveStats {
        archives: count("SELECT count(*) FROM document_archive")?,
        total_bytes: count("SELECT coalesce(sum(size),0) FROM document_archive")?,
        available: count("SELECT count(*) FROM document_archive a JOIN blob_content b ON b.sha256=a.sha256 WHERE a.status='available' AND length(b.content)=a.size AND a.size>0")?,
        missing: count("SELECT count(*) FROM document_archive a LEFT JOIN blob_content b ON b.sha256=a.sha256 WHERE a.status='missing' OR b.sha256 IS NULL OR length(b.content)<>a.size OR a.size=0")?,
        links: count("SELECT count(*) FROM document_archive_links")?,
        pending_jobs: count("SELECT count(*) FROM document_archive_jobs WHERE status IN ('pending','running')")?,
        failed_jobs: count("SELECT count(*) FROM document_archive_jobs WHERE status='failed'")?,
        configured_folders: configured_folders(db)?.len() as i64,
    })
}

pub(super) fn archive_content(db: &Connection, archive_id: i64) -> Result<(String, String, Vec<u8>), String> {
    let (filename, mime, size): (String, String, i64) = db
        .query_row("SELECT filename,mime_type,size FROM document_archive WHERE id=?1 AND status='available'", [archive_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Документ не найден в офлайн-архиве".to_string())?;
    let content: Option<Vec<u8>> = db
        .query_row("SELECT b.content FROM document_archive a JOIN blob_content b ON b.sha256=a.sha256 WHERE a.id=?1", [archive_id], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    let hash: String = db.query_row("SELECT sha256 FROM document_archive WHERE id=?1", [archive_id], |r| r.get(0)).map_err(|e| e.to_string())?;
    let Some(content) = content else { return Err("Содержимое офлайн-архива повреждено".into()); };
    if content.len() as i64 != size || content.is_empty() || sha256_hex(&content) != hash {
        return Err("Содержимое офлайн-архива повреждено".into());
    }
    Ok((filename, mime, content))
}

pub(super) fn list_links_for_message(db: &Connection, message_id: &str) -> Result<Vec<serde_json::Value>, String> {
    let mut stmt = db
        .prepare(
            "SELECT a.id,a.filename,a.mime_type,a.size,a.status,a.created_at,l.original_filename,l.source_folder FROM document_archive_links l JOIN document_archive a ON a.id=l.archive_id WHERE l.message_id=?1 ORDER BY l.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([message_id], |r| {
            Ok(serde_json::json!({
                "archiveId": r.get::<_,i64>(0)?, "filename": r.get::<_,String>(1)?, "mimeType": r.get::<_,String>(2)?,
                "size": r.get::<_,i64>(3)?, "status": r.get::<_,String>(4)?, "createdAt": r.get::<_,i64>(5)?,
                "originalFilename": r.get::<_,String>(6)?, "sourceFolder": r.get::<_,String>(7)?,
            }))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub(super) fn document_archive_verify(app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    verify_integrity(&db)
}

#[tauri::command(async)]
pub(super) fn document_archive_status(app_handle: tauri::AppHandle) -> Result<ArchiveStats, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    status(&db)
}

#[tauri::command(async)]
pub(super) fn document_archive_for_message(message_id: String, app_handle: tauri::AppHandle) -> Result<Vec<serde_json::Value>, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    list_links_for_message(&db, &message_id)
}

#[tauri::command(async)]
pub(super) fn document_archive_read(archive_id: i64, app_handle: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let db = super::open_cache(&super::cache_path(&app_handle)?)?;
    let (filename, mime_type, content) = archive_content(&db, archive_id)?;
    Ok(serde_json::json!({"archiveId": archive_id, "filename": filename, "mimeType": mime_type, "size": content.len(), "content": content}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_with_folder(mode: &str) -> Connection {
        let db = super::super::open_cache(std::path::Path::new(":memory:")).unwrap();
        db.execute("INSERT INTO settings(key,payload) VALUES('processing-folders',?1)", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"process"}]).to_string()]).unwrap();
        db.execute("INSERT INTO settings(key,payload) VALUES('document-archive-folders',?1)", [serde_json::json!([{"account":"a","folder":"INBOX","mode":mode}]).to_string()]).unwrap();
        db.execute("INSERT INTO mail_messages(id,account,raw) VALUES('m1','a',x'00')", []).unwrap();
        db.execute("INSERT INTO mail_locations(account,folder,validity,uid,message_id) VALUES('a','INBOX',1,1,'m1')", []).unwrap();
        db
    }

    #[test]
    fn archive_batches_skip_existing_and_unsupported_attachments_before_limit(){
        let db=db_with_folder("commercial");
        for i in 0..(LOCAL_SCAN_BATCH+3){
            db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1',?1,?2,'application/pdf',?3)",params![format!("pdf-{i}"),format!("invoice-{i}.pdf"),format!("pdf-content-{i}").into_bytes()]).unwrap();
        }
        for i in 0..(LOCAL_SCAN_BATCH+3){
            db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1',?1,?2,'application/octet-stream',x'01')",params![format!("zip-{i}"),format!("file-{i}.zip")]).unwrap();
        }
        assert_eq!(scan_and_archive_local(&db,||false).unwrap(),LOCAL_SCAN_BATCH);
        assert_eq!(scan_and_archive_local(&db,||false).unwrap(),3);
        assert_eq!(scan_and_archive_local(&db,||false).unwrap(),0);
        assert_eq!(status(&db).unwrap().links,(LOCAL_SCAN_BATCH+3) as i64);
        assert_eq!(scan_and_archive_local(&db,||true).unwrap(),0);
    }

    #[test]
    fn local_commercial_documents_are_archived_deduped_and_survive_move() {
        let mut db = db_with_folder("commercial");
        for (path, filename, content) in [
            ("1", "invoice.pdf", b"PDF-CONTENT".to_vec()),
            ("2", "invoice-copy.pdf", b"PDF-CONTENT".to_vec()),
            ("3", "notes.txt", b"text".to_vec()),
        ] {
            db.execute("INSERT INTO attachments(message_id,part_path,filename,mime_type,content) VALUES('m1',?1,?2,?3,?4)", params![path, filename, if filename.ends_with(".pdf") { "application/pdf" } else { "text/plain" }, content]).unwrap();
        }
        let (archived, fetched) = process_with_fetcher(&mut db, |_| Ok(Vec::new())).unwrap();
        assert_eq!((archived, fetched), (3, 0));
        let stats = status(&db).unwrap();
        assert_eq!(stats.archives, 2, "identical PDF content must be stored once");
        assert_eq!(stats.links, 3, "each document keeps its own link/provenance");
        assert_eq!(stats.available, 2);
        assert_eq!(stats.missing, 0);
        assert_eq!(stats.total_bytes, (b"PDF-CONTENT".len() + 4) as i64);
        let first_archive: i64 = db.query_row("SELECT archive_id FROM document_archive_links WHERE original_filename='invoice.pdf'", [], |r| r.get(0)).unwrap();
        // A MOVE changes location metadata only; the archive remains available by stable message id.
        db.execute("UPDATE mail_locations SET folder='Archive' WHERE message_id='m1'", []).unwrap();
        db.execute("DELETE FROM documents WHERE attachment_id IN (SELECT id FROM attachments WHERE filename='invoice.pdf')", []).unwrap();
        db.execute("DELETE FROM attachments WHERE filename='invoice.pdf'", []).unwrap();
        let links = list_links_for_message(&db, "m1").unwrap();
        assert_eq!(links.len(), 3);
        let (filename, mime, bytes) = archive_content(&db, first_archive).unwrap();
        assert_eq!((filename.as_str(), mime.as_str(), bytes.as_slice()), ("invoice.pdf", "application/pdf", b"PDF-CONTENT".as_slice()));
        assert_eq!(db.query_row("SELECT filename FROM attachments WHERE filename='notes.txt'", [], |r| r.get::<_, String>(0)).ok().as_deref(), Some("notes.txt"));
    }

    #[test]
    fn default_mode_is_off_and_remote_jobs_resume_after_failure_with_backoff() {
        let mut db = db_with_folder("off");
        // Configure only archive setting off; add remote attachment metadata.
        db.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,transfer_encoding,encoded_size,is_attachment) VALUES('a','INBOX',1,1,'2','application/pdf','scan.pdf','base64',10,1)", []).unwrap();
        assert_eq!(process_with_fetcher(&mut db, |_| panic!("no network in off mode")).unwrap(), (0, 0));
        assert_eq!(status(&db).unwrap().pending_jobs, 0);

        db.execute("UPDATE settings SET payload=?1 WHERE key='document-archive-folders'", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"commercial"}]).to_string()]).unwrap();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,?1,0)", [serde_json::json!({"message_id":"<scan@example.test>"}).to_string()]).unwrap();
        let calls = std::cell::Cell::new(0);
        let (_, fetched) = process_with_fetcher(&mut db, |_| { calls.set(calls.get() + 1); Err("temporary IMAP failure".into()) }).unwrap();
        assert_eq!((calls.get(), fetched), (1, 0));
        let (job_status, attempts, next_attempt): (String, i64, i64) = db.query_row("SELECT status,attempts,next_attempt_at FROM document_archive_jobs", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((job_status.as_str(), attempts), ("pending", 1));
        assert!(next_attempt > 0);
        // Resumable after restart: clear backoff and deliver content once.
        db.execute("UPDATE document_archive_jobs SET next_attempt_at=0", []).unwrap();
        let (_, fetched) = process_with_fetcher(&mut db, |job| { assert_eq!(job.filename, "scan.pdf"); Ok(b"REMOTE-PDF".to_vec()) }).unwrap();
        assert_eq!(fetched, 1);
        assert_eq!(status(&db).unwrap().pending_jobs, 0);
        assert_eq!(status(&db).unwrap().archives, 1);
        let links = list_links_for_message(&db, "m1").unwrap();
        assert_eq!(links[0]["filename"], "scan.pdf");
        assert_eq!(links[0]["status"], "available");
    }

    #[test]
    fn stale_running_jobs_recover_and_respect_opt_in_and_byte_budget() {
        let mut db = db_with_folder("commercial");
        db.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,transfer_encoding,encoded_size,is_attachment) VALUES('a','INBOX',1,1,'2','application/pdf','a.pdf','base64',10485760,1),('a','INBOX',1,1,'3','application/pdf','b.pdf','base64',10485760,1),('a','INBOX',1,1,'4','application/pdf','c.pdf','base64',10485760,1)", []).unwrap();
        scan_and_archive_local(&db,||false).unwrap();
        assert_eq!(status(&db).unwrap().pending_jobs, 3);
        // Three 10 MiB jobs: only the bounded byte batch (24 MiB) is returned.
        let jobs = pending_remote_jobs(&db, 5).unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs.iter().map(|job| job.encoded_size).sum::<i64>(), 20 * 1024 * 1024);
        // Disable opt-in: pending jobs are not returned/claimed and no network occurs.
        db.execute("UPDATE settings SET payload=?1 WHERE key='document-archive-folders'", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"off"}]).to_string()]).unwrap();
        assert!(pending_remote_jobs(&db, 1).unwrap().is_empty());
        assert!(!claim_job(&db, jobs[0].id).unwrap());
        // Re-enable, claim, then disable before commit: content must not be archived.
        db.execute("UPDATE settings SET payload=?1 WHERE key='document-archive-folders'", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"commercial"}]).to_string()]).unwrap();
        assert!(claim_job(&db, jobs[0].id).unwrap());
        db.execute("UPDATE settings SET payload=?1 WHERE key='document-archive-folders'", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"off"}]).to_string()]).unwrap();
        let claimed = jobs[0].clone();
        assert!(complete_job(&mut db, &claimed, b"PDF-DATA").is_err());
        assert_eq!(status(&db).unwrap().archives, 0);
        // Re-enable and simulate stale running claims.
        db.execute("UPDATE settings SET payload=?1 WHERE key='document-archive-folders'", [serde_json::json!([{"account":"a","folder":"INBOX","mode":"commercial"}]).to_string()]).unwrap();
        let third_id: i64 = db.query_row("SELECT id FROM document_archive_jobs ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        db.execute("UPDATE document_archive_jobs SET status='running',attempts=1,updated_at=unixepoch()-3600 WHERE id=?1", [jobs[1].id]).unwrap();
        db.execute("UPDATE document_archive_jobs SET status='running',attempts=3,updated_at=unixepoch()-3600 WHERE id=?1", [third_id]).unwrap();
        assert_eq!(recover_stale_running_jobs(&db).unwrap(), 2);
        let statuses: Vec<String> = { let mut stmt=db.prepare("SELECT status FROM document_archive_jobs ORDER BY id").unwrap(); let rows=stmt.query_map([],|r|r.get(0)).unwrap(); rows.map(|r|r.unwrap()).collect() };
        assert_eq!(statuses, vec!["pending", "pending", "failed"]);
    }

    #[test]
    fn mime_section_identity_integrity_and_move_links_are_verified() {
        let mut db = db_with_folder("commercial");
        db.execute("INSERT INTO remote_mime_parts(account,folder,validity,uid,section,mime_type,filename,transfer_encoding,encoded_size,is_attachment) VALUES('a','INBOX',1,1,'2','application/pdf','same.pdf','base64',7,1),('a','INBOX',1,1,'3','application/pdf','same.pdf','base64',8,1)", []).unwrap();
        db.execute("INSERT INTO headers(account,folder,validity,uid,payload,date_utc) VALUES('a','INBOX',1,1,'{}',0)", []).unwrap();
        scan_and_archive_local(&db,||false).unwrap();
        let jobs = pending_remote_jobs(&db, 5).unwrap();
        assert_eq!(jobs.len(), 2, "two MIME sections with the same filename are distinct jobs");
        assert_eq!(jobs.iter().map(|j| j.section.as_str()).collect::<Vec<_>>(), vec!["2", "3"]);
        assert!(claim_job(&db, jobs[0].id).unwrap());
        let archive_id = complete_job(&mut db, &jobs[0], b"SECTION2").unwrap();
        let section: String = db.query_row("SELECT source_section FROM document_archive_links WHERE archive_id=?1", [archive_id], |r| r.get(0)).unwrap();
        assert_eq!(section, "2");
        // The second section remains queued even though filename and message are identical.
        let remaining = pending_remote_jobs(&db, 5).unwrap();
        assert!(remaining.iter().any(|job| job.section == "3"), "other MIME part is not suppressed by filename");
        // MOVE changes locations; link/message identity and hash stay valid.
        db.execute("UPDATE mail_locations SET folder='Archive',uid=99 WHERE message_id='m1'", []).unwrap();
        let links = list_links_for_message(&db, "m1").unwrap();
        assert_eq!(links.len(), 1);
        let report = verify_integrity(&db).unwrap();
        assert_eq!(report["checked"], 1);
        assert_eq!(report["badHashes"], 0);
        assert_eq!(report["orphanLinks"], 0);
        // Corrupt stored bytes: read and verification fail closed.
        db.execute("UPDATE blob_content SET content=x'00' WHERE sha256=(SELECT sha256 FROM document_archive WHERE id=?1)", [archive_id]).unwrap();
        assert!(verify_integrity(&db).unwrap()["badHashes"].as_u64() >= Some(1));
        assert!(archive_content(&db, archive_id).is_err());
    }
}
